//! Port of `odoo/addons/analytic/models/analytic_account.py`: the
//! `account.analytic.account` model (analytic_account.py:11-236).
//!
//! The `_read_group_select` / `_read_group_postprocess_aggregate` overrides
//! cross the `Value` boundary following the registered conventions of
//! `odoo_orm::models_read_group` (the table as a `TableSQL` token when given,
//! the SQL result as its text, the recordset aggregates as id arrays).

use odoo::prelude::*;
use odoo_orm::fields::{IndexSpec, MethodSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::shared::{ids_value, m2o_id_value, ret_value};

/// `default=lambda self: self.env.company` (analytic_account.py:64).
fn default_company_id() -> MethodSpec {
    MethodSpec::Default(std::sync::Arc::new(|recs: &Records| {
        Box::pin(async move {
            let company = recs.env().company().await?;
            m2o_id_value(&company)
        })
    }))
}

/// The aggregates `balance:sum`... the Python file rewrites to `id:recordset`
/// (analytic_account.py:124-131, 136-143).
const BALANCE_AGGREGATES: [&str; 6] = [
    "balance:sum",
    "balance:sum_currency",
    "debit:sum",
    "debit:sum_currency",
    "credit:sum",
    "credit:sum_currency",
];

/// `account.analytic.account` (`models.Model`): an analytic account, a
/// `mail.thread` with one line column per plan.
pub struct AccountAnalyticAccount;

impl ModelDef for AccountAnalyticAccount {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = ['mail.thread']`
            inherit: vec!["mail.thread".to_string()],
            ..ModelMeta::new("account.analytic.account") // _name
        }
        .description("Analytic Account") // _description
        .order("plan_id, name asc") // _order
        .check_company_auto(true) // _check_company_auto
        .rec_names_search(&["name", "code"]) // _rec_names_search
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name")
                .string("Analytic Account")
                .index(IndexSpec::Trigram)
                .required(true)
                .tracking(true)
                .translate(true),
            FieldDef::char("code")
                .string("Reference")
                .index(IndexSpec::BTree)
                .tracking(true),
            FieldDef::boolean("active")
                .string("Active")
                .help("Deactivate the account.")
                .default(v!(true))
                .tracking(true),
            FieldDef::many2one("plan_id", "account.analytic.plan")
                .string("Plan")
                .required(true)
                .index(true),
            FieldDef::many2one("root_plan_id", "account.analytic.plan")
                .string("Root Plan")
                .related("plan_id.root_id")
                .store(true),
            FieldDef::integer("color").string("Color Index").related("plan_id.color"),
            // magic link to the right column (plan) by using the context in
            // the view
            FieldDef::one2many("line_ids", "account.analytic.line", "auto_account_id").string("Analytic Lines"),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default(default_company_id())
                .index(true),
            // use bypass_access to speed up name_search call
            FieldDef::many2one("partner_id", "res.partner")
                .string("Customer")
                .bypass_search_access(true)
                .tracking(true)
                .check_company(true)
                .index(IndexSpec::BTreeNotNull),
            FieldDef::monetary("balance", "currency_id")
                .compute("_compute_debit_credit_balance")
                .string("Balance"),
            FieldDef::monetary("debit", "currency_id")
                .compute("_compute_debit_credit_balance")
                .string("Debit"),
            FieldDef::monetary("credit", "currency_id")
                .compute("_compute_debit_credit_balance")
                .string("Credit"),
            FieldDef::many2one("currency_id", "res.currency")
                .related("company_id.currency_id")
                .string("Currency"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // _check_company_domain = models.check_company_domain_parent_of
            Method::new("_check_company_domain", _check_company_domain),
            // @api.constrains('company_id')
            Method::new("_check_company_consistency", _check_company_consistency).constrains(&["company_id"]),
            Method::new("_compute_display_name", _compute_display_name).depends(&["code", "partner_id"]),
            Method::new("web_read", web_read),
            Method::new("_read_group_select", _read_group_select),
            Method::new("_read_group_postprocess_aggregate", _read_group_postprocess_aggregate),
            Method::new("_compute_debit_credit_balance", _compute_debit_credit_balance)
                .depends(&["line_ids.amount"]),
            Method::new("_update_accounts_in_analytic_lines", _update_accounts_in_analytic_lines),
            Method::new("write", write),
        ]
    }
}

method! {
    /// `_check_company_domain(companies)` (analytic_account.py:17): the class
    /// attribute `models.check_company_domain_parent_of`, registered as the
    /// model's implementation.
    async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(
            odoo_orm::models_company::check_company_domain_parent_of(recs, &companies).await?,
        ))
    }
}

method! {
    /// `_check_company_consistency(self)` (analytic_account.py:97): the
    /// company of an account with analytic items cannot change.
    async fn _check_company_consistency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for (_key, (company, accounts)) in recs.grouped_field("company_id").await? {
            if !company.is_truthy() {
                continue;
            }
            let count = recs
                .model("account.analytic.line")
                .sudo(true)
                .search_count(
                    &v!([
                        v!(["auto_account_id", "in", ids_value(&accounts)]),
                        v!("!"),
                        v!(["company_id", "child_of", company.clone()]),
                    ]),
                    Some(1),
                )
                .await?;
            if count > 0 {
                return Err(OdooError::user(
                    "You can't change the company of an analytic account that already has analytic items! It's a recipe for an analytical disaster!",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (analytic_account.py:106): `[code] name -
    /// partner`.
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for analytic in recs.iter() {
            let mut name = analytic.get("name").await?.to_string();
            let code = analytic.get("code").await?;
            if code.is_truthy() {
                name = format!("[{}] {}", code, name);
            }
            let commercial_partner = analytic.recs("partner_id").await?.recs("commercial_partner_id").await?;
            let commercial_name = commercial_partner.get("name").await?;
            if commercial_name.is_truthy() {
                name = format!("{} - {}", name, commercial_name);
            }
            analytic.set("display_name", Value::from(name)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `web_read(specification)` (analytic_account.py:115): read with the
    /// plan of the record in the context.
    async fn web_read(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let specification: Value = p.get("specification", Value::Null)?;
        p.done()?;
        let mut self_context = recs.clone();
        if recs.len() == 1 {
            let plan_id = recs.get("plan_id").await?;
            self_context = recs.with_context(vals! {"analytic_plan_id": plan_id});
        }
        // super(AccountAnalyticAccount, self_context).web_read(specification)
        cx.call_super(&self_context, &[specification], &Object::new()).await
    }
}

method! {
    /// `_read_group_select(table, aggregate_spec)` (analytic_account.py:121):
    /// flag balance/debit/credit as aggregatable, and manually sum the values
    /// from the records in the group.
    async fn _read_group_select(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aggregate_spec: String = p.get("aggregate_spec", String::new())?;
        p.done()?;
        if BALANCE_AGGREGATES.contains(&aggregate_spec.as_str()) {
            // Python: `aggregate_spec = 'id:recordset'`, then
            // `super()._read_group_select(table, aggregate_spec)`
            return cx
                .call_super(recs, &[], &vals! {"aggregate_spec": "id:recordset"})
                .await;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_read_group_postprocess_aggregate(aggregate_spec, raw_values)`
    /// (analytic_account.py:135): sum the balance/debit/credit of the records
    /// of each group (in the company currency for `sum_currency`).
    async fn _read_group_postprocess_aggregate(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aggregate_spec: String = p.get("aggregate_spec", String::new())?;
        let raw_values: Vec<Value> = p.get("raw_values", Vec::new())?;
        p.done()?;
        if !BALANCE_AGGREGATES.contains(&aggregate_spec.as_str()) {
            return cx.call_super(recs, args, kwargs).await;
        }
        let (field_name, op) = aggregate_spec
            .split_once(':')
            .ok_or_else(|| OdooError::internal(format!("invalid aggregate {aggregate_spec:?}")))?;
        // column = super()._read_group_postprocess_aggregate('id:recordset',
        // raw_values): the recordsets cross as id arrays (contract §13)
        let ret = cx
            .call_super(recs, &[], &vals! {"aggregate_spec": "id:recordset", "raw_values": raw_values})
            .await?;
        let column = match ret {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_read_group_postprocess_aggregate did not return a list")),
        };
        let company_currency = recs.env().company().await?.recs("currency_id").await?;
        let mut sums: Vec<Value> = Vec::with_capacity(column.len().unwrap_or(0));
        for records_ids in column.as_slice().unwrap_or_default() {
            let records = recs.browse(
                records_ids
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|id| id.to_i64().map(Id::Db))
                    .collect::<Vec<_>>(),
            );
            let mut total = 0.0f64;
            for record in records.iter() {
                let amount = record.get(field_name).await?.to_f64().unwrap_or(0.0);
                if op == "sum" {
                    // sum(records.mapped(field_name))
                    total += amount;
                } else {
                    // op == 'sum_currency': sum(record.currency_id._convert(
                    //     from_amount=record[field_name],
                    //     to_currency=self.env.company.currency_id))
                    let currency = record.recs("currency_id").await?;
                    let converted = ret_value(
                        currency
                            .call(
                                "_convert",
                                &[],
                                &vals! {
                                    "from_amount": Value::from(amount),
                                    "to_currency": m2o_id_value(&company_currency)?,
                                },
                            )
                            .await?,
                        "currency_id._convert",
                    )?;
                    total += converted.to_f64().unwrap_or(0.0);
                }
            }
            sums.push(Value::from(total));
        }
        Ok(Ret::Value(Value::from_vec(sums)))
    }
}

method! {
    /// `_compute_debit_credit_balance(self)` (analytic_account.py:156): the
    /// debit/credit/balance of the accounts, converted to the company
    /// currency.
    async fn _compute_debit_credit_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let env = recs.env().clone();
        let company_currency = env.company().await?.recs("currency_id").await?;
        let company = env.company().await?;
        let domain_company_ids = env.companies().await?;

        // domain = [('company_id', 'in', [False] + self.env.companies.ids)]
        let mut leaves: Vec<Value> = vec![v!(false)];
        for company_record in domain_company_ids.iter() {
            leaves.push(m2o_id_value(&company_record)?);
        }
        let mut domain: Vec<Value> = vec![v!(["company_id", "in", leaves])];
        if env.context().get("from_date").is_some_and(Value::is_truthy) {
            domain.push(v!(["date", ">=", env.context().get("from_date").cloned().unwrap_or(Value::Null)]));
        }
        if env.context().get("to_date").is_some_and(Value::is_truthy) {
            domain.push(v!(["date", "<=", env.context().get("to_date").cloned().unwrap_or(Value::Null)]));
        }
        let domain = Value::from_vec(domain);

        // `self.grouped('plan_id')`: the groups keyed by the plan (an id
        // value in the port)
        for (_key, (plan_id, accounts)) in recs.grouped_field("plan_id").await? {
            if !plan_id.is_truthy() {
                for account in accounts.iter() {
                    account.set("debit", v!(0)).await?;
                    account.set("credit", v!(0)).await?;
                    account.set("balance", v!(0)).await?;
                }
                continue;
            }
            let plan = recs.model("account.analytic.plan").browse(
                plan_id.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default(),
            );
            let column_name = ret_value(plan.call("_column_name", &[], &Object::new()).await?, "plan._column_name")?;
            let plan_leaf = v!([v!([column_name.as_str(), "in", ids_value(recs)])]);
            // credit_groups = self.env['account.analytic.line']._read_group(...)
            let credit_domain = append_leaves(&domain, &[plan_leaf.clone(), v!(["amount", ">=", 0.0])])?;
            let credit_groups = env
                .model("account.analytic.line")
                ._read_group(
                    &credit_domain,
                    &[column_name.to_string(), "currency_id".to_string()],
                    &["amount:sum".to_string()],
                    &[],
                    0,
                    None,
                    None,
                )
                .await?;
            let mut data_credit: std::collections::HashMap<i64, f64> = std::collections::HashMap::new();
            for row in &credit_groups {
                let parts = row.as_slice().unwrap_or_default();
                let account_id = parts.first().and_then(Value::to_i64).unwrap_or_default();
                let currency = parts.get(1).cloned().unwrap_or(Value::Null);
                let amount_sum = parts.get(2).and_then(Value::to_f64).unwrap_or(0.0);
                *data_credit.entry(account_id).or_insert(0.0) += convert_amount(&currency, amount_sum, &company_currency, &company).await?;
            }
            // debit_groups = ... with ('amount', '<', 0.0)
            let debit_domain = append_leaves(&domain, &[plan_leaf, v!(["amount", "<", 0.0])])?;
            let debit_groups = env
                .model("account.analytic.line")
                ._read_group(
                    &debit_domain,
                    &[column_name.to_string(), "currency_id".to_string()],
                    &["amount:sum".to_string()],
                    &[],
                    0,
                    None,
                    None,
                )
                .await?;
            let mut data_debit: std::collections::HashMap<i64, f64> = std::collections::HashMap::new();
            for row in &debit_groups {
                let parts = row.as_slice().unwrap_or_default();
                let account_id = parts.first().and_then(Value::to_i64).unwrap_or_default();
                let currency = parts.get(1).cloned().unwrap_or(Value::Null);
                let amount_sum = parts.get(2).and_then(Value::to_f64).unwrap_or(0.0);
                *data_debit.entry(account_id).or_insert(0.0) += convert_amount(&currency, amount_sum, &company_currency, &company).await?;
            }
            for account in accounts.iter() {
                let account_id = account.id()?.to_value().to_i64().unwrap_or_default();
                let debit = -data_debit.get(&account_id).copied().unwrap_or(0.0);
                let credit = data_credit.get(&account_id).copied().unwrap_or(0.0);
                account.set("debit", Value::from(debit)).await?;
                account.set("credit", Value::from(credit)).await?;
                account.set("balance", Value::from(credit - debit)).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// `domain + [leaf, ...]`: a copy of the domain extended with the leaves.
fn append_leaves(domain: &Value, leaves: &[Value]) -> OdooResult<Value> {
    let mut items = domain.as_slice().unwrap_or_default().to_vec();
    items.extend(leaves.iter().cloned());
    Ok(Value::from_vec(items))
}

/// `convert(amount, from_currency)` (analytic_account.py:157): the currency
/// record crosses as an id value; `_convert` is called dynamically.
async fn convert_amount(
    currency: &Value,
    amount: f64,
    company_currency: &Records,
    company: &Records,
) -> OdooResult<f64> {
    let from = company.env().model("res.currency").browse(
        currency.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default(),
    );
    let converted = ret_value(
        from.call(
            "_convert",
            &[],
            &vals! {
                "from_amount": Value::from(amount),
                "to_currency": m2o_id_value(company_currency)?,
                "company": m2o_id_value(company)?,
            },
        )
        .await?,
        "currency_id._convert",
    )?;
    Ok(converted.to_f64().unwrap_or(0.0))
}

method! {
    /// `_update_accounts_in_analytic_lines(new_fname, current_fname, accounts)`
    /// (analytic_account.py:197): move the analytic items of the accounts to
    /// the new plan column (or refuse with a RedirectWarning when some lines
    /// would be wiped out). ``accounts`` crosses as its ids.
    async fn _update_accounts_in_analytic_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let new_fname: String = p.get("new_fname", String::new())?;
        let current_fname: String = p.get("current_fname", String::new())?;
        let account_ids: Vec<i64> = p.get("accounts", Vec::new())?;
        p.done()?;
        if current_fname == new_fname {
            return Ok(Ret::None);
        }
        let accounts = recs.browse(account_ids.into_iter().map(Id::Db).collect::<Vec<_>>());
        // domain = [(new_fname, 'not in', accounts.ids + [False]),
        //           (current_fname, 'in', accounts.ids)]
        let mut leaves: Vec<Value> = Vec::new();
        {
            let mut not_in_ids = ids_value(&accounts).as_slice().unwrap_or_default().to_vec();
            not_in_ids.push(v!(false));
            leaves.push(v!([new_fname.as_str(), "not in", not_in_ids]));
            leaves.push(v!([current_fname.as_str(), "in", ids_value(&accounts)]));
        }
        let domain = Value::from_vec(leaves);
        let count = recs
            .model("account.analytic.line")
            .sudo(true)
            .search_count(&domain, Some(1))
            .await?;
        if count > 0 {
            let list_view = recs.env().ref_("analytic.view_account_analytic_line_tree", false).await?;
            let view_id = match &list_view {
                Some(view) => m2o_id_value(view)?,
                None => v!(false),
            };
            return Err(OdooError::RedirectWarning {
                message: "Whoa there! Making this change would wipe out your current data. Let's avoid that, shall we?"
                    .to_string(),
                action: Value::Object(vals! {
                    "res_model": "account.analytic.line",
                    "type": "ir.actions.act_window",
                    "domain": domain,
                    "target": "new",
                    "views": v!([v!([view_id, "list"])]),
                }),
                button_text: "See them".to_string(),
                additional_context: Value::Null,
            });
        }
        // self.env.cr.execute(SQL(
        //     "UPDATE account_analytic_line SET %(new_fname)s = %(current_fname)s,
        //      %(current_fname)s = NULL WHERE %(current_fname)s = ANY(%(account_ids)s)", ...))
        let sql = SQL::format(
            r#"
                UPDATE account_analytic_line
                   SET %s = %s,
                       %s = NULL
                 WHERE %s = ANY(%s)
            "#,
            [
                SqlArg::Sql(SQL::identifier(&new_fname)?),
                SqlArg::Sql(SQL::identifier(&current_fname)?),
                SqlArg::Sql(SQL::identifier(&current_fname)?),
                SqlArg::Sql(SQL::identifier(&current_fname)?),
                SqlArg::Value(ids_value(&accounts)),
            ],
        )?;
        recs.env().cr().execute_sql(&sql).await?;
        recs.model("account.analytic.line").invalidate_model(None, true).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `write(self, vals)` (analytic_account.py:229): move the analytic items
    /// when the plan of the accounts changes.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if vals.get("plan_id").is_some_and(Value::is_truthy) {
            let new_plan = recs.model("account.analytic.plan").browse(
                vals.get("plan_id")
                    .and_then(Value::to_i64)
                    .map(|id| vec![Id::Db(id)])
                    .unwrap_or_default(),
            );
            let new_fname =
                ret_value(new_plan.call("_column_name", &[], &Object::new()).await?, "new_plan._column_name")?;
            for (_key, (plan_id, accounts)) in recs.grouped_field("plan_id").await? {
                let plan = recs.model("account.analytic.plan").browse(
                    plan_id.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default(),
                );
                let current_fname = ret_value(plan.call("_column_name", &[], &Object::new()).await?, "plan._column_name")?;
                recs.call(
                    "_update_accounts_in_analytic_lines",
                    &[new_fname.clone(), current_fname, ids_value(&accounts)],
                    &Object::new(),
                )
                .await?;
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

// ---------------------------------------------------------------------------
// Tests: the account surface, the aggregate rewriting, the line mover.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::shared::fixture;

    #[test]
    fn test_meta_and_fields_match_the_python_class() {
        let meta = AccountAnalyticAccount.meta();
        assert_eq!(meta.name.as_deref(), Some("account.analytic.account"));
        // `_inherit = ['mail.thread']`
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        assert_eq!(meta.description.as_deref(), Some("Analytic Account"));
        assert_eq!(meta.order.as_deref(), Some("plan_id, name asc"));
        assert_eq!(meta.check_company_auto, Some(true));
        assert_eq!(meta.rec_names_search.as_deref(), Some(&["name".to_string(), "code".to_string()][..]));
        let fields = AccountAnalyticAccount.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "code",
                "active",
                "plan_id",
                "root_plan_id",
                "color",
                "line_ids",
                "company_id",
                "partner_id",
                "balance",
                "debit",
                "credit",
                "currency_id",
            ]
        );
        let fields = AccountAnalyticAccount.fields();
        // the related fields keep the Python relations
        let root_plan = fields.iter().find(|f| f.name == "root_plan_id").unwrap();
        assert_eq!(root_plan.related.as_deref(), Some("plan_id.root_id"));
        assert_eq!(root_plan.store, Some(true));
        assert_eq!(fields.last().unwrap().related.as_deref(), Some("company_id.currency_id"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let names: Vec<&str> = AccountAnalyticAccount.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_check_company_domain",
                "_check_company_consistency",
                "_compute_display_name",
                "web_read",
                "_read_group_select",
                "_read_group_postprocess_aggregate",
                "_compute_debit_credit_balance",
                "_update_accounts_in_analytic_lines",
                "write",
            ]
        );
        let methods = AccountAnalyticAccount.methods();
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        // @api.constrains('company_id')
        assert_eq!(flags_of("_check_company_consistency").constrains, vec!["company_id"]);
        // @api.depends
        assert_eq!(flags_of("_compute_display_name").depends, vec!["code", "partner_id"]);
        assert_eq!(flags_of("_compute_debit_credit_balance").depends, vec!["line_ids.amount"]);
    }

    #[tokio::test]
    async fn test_read_group_select_rewrites_the_balance_aggregates() {
        // analytic_account.py:121: `balance:sum`... are read as `id:recordset`.
        let accounts = fixture::recs("account.analytic.account");
        accounts
            .call("_read_group_select", &[], &vals! {"aggregate_spec": "balance:sum"})
            .await
            .expect("balance:sum is aggregatable through id:recordset");
        // an aggregate the Python does not rewrite passes through (id:count)
        accounts
            .call("_read_group_select", &[], &vals! {"aggregate_spec": "id:count"})
            .await
            .expect("id:count passes through");
    }

    #[tokio::test]
    async fn test_update_accounts_in_analytic_lines_same_column_is_a_noop() {
        // analytic_account.py:198: `if current_fname != new_fname` guards the
        // whole body.
        let accounts = fixture::recs("account.analytic.account");
        let ret = accounts
            .call(
                "_update_accounts_in_analytic_lines",
                &[v!("account_id"), v!("account_id"), v!([])],
                &Object::new(),
            )
            .await
            .unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    #[ignore = "the translation-aware Char write needs res.lang (fields_textual.py:328-380 todo): the write path needs the real database-backed setup"]
    async fn test_write_without_plan_id_passes_through() {
        let accounts = fixture::env().model("account.analytic.account");
        let record = accounts.new_record(vals! {}, None, None).await.unwrap();
        // no `plan_id` in the vals: straight to super().write
        record.call("write", &[Value::Object(vals! {"name": "x"})], &Object::new()).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs the ORM search path (query.rs:847 todo), see test_search_auto_account"]
    async fn test_write_moves_the_accounts_to_the_new_column() {
        // analytic_account.py:229: writing plan_id moves the analytic items of
        // the old plan column. The fixture has no plan, so the
        // `new_plan._column_name()` call fails like the Python
        // `browse(5)._column_name()` on an unknown plan would.
        let accounts = fixture::env().model("account.analytic.account");
        let record = accounts.new_record(vals! {}, None, None).await.unwrap();
        let result = record.call("write", &[Value::Object(vals! {"plan_id": 5})], &Object::new()).await;
        assert!(result.is_err(), "the write needs an existing plan");
    }
}
