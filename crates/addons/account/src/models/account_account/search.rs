//! Port of `odoo/addons/account/models/account_account.py`: the search
//! methods of `AccountAccount` — the partner-frequency helper (803-830), the
//! order hook (832-858), the name-search family (860-908) and the `_search`
//! override (1003-1029) (unit account-mdl-account_account).

use odoo::prelude::*;
use odoo_tools::date_utils::RelativeDelta;
use odoo_tools::sql::{SqlArg, SQL};

use odoo_orm::domains::value::CondValue;
use odoo_orm::domains::{Domain, NEGATIVE_CONDITION_OPERATORS};
use odoo_orm::fields_temporal;
use odoo_orm::method::Params;
use odoo_orm::models_search::rpc_limit;
use odoo_orm::prelude::*;
use odoo_orm::query::{FieldSQL, TableSQL};

use super::ret_value;

// ---------------------------------------------------------------------------
// `_get_most_frequent_accounts_for_partner` (account_account.py:803).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_most_frequent_accounts_for_partner(self, company_id, partner_id,
    /// move_type, limit=None)` (account_account.py:804): returns the accounts
    /// ordered from most frequent to least frequent for a given partner and
    /// filtered according to the move type.
    ///
    /// :param company_id: the company id
    /// :param partner_id: the partner id for which we want to retrieve the
    ///     most frequent accounts
    /// :param move_type: the type of the move to know which type of accounts
    ///     to retrieve
    /// :param limit: the maximum number of accounts to retrieve
    /// :returns: List of account ids, ordered by frequency (from most to
    ///     least frequent)
    pub async fn _get_most_frequent_accounts_for_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: i64 = p.get("company_id", 0)?;
        let partner_id: i64 = p.get("partner_id", 0)?;
        let move_type: String = p.get("move_type", String::new())?;
        let limit: Option<i64> = p.opt("limit")?;
        p.done()?;
        Ok(Ret::Value(Value::from_vec(
            get_most_frequent_accounts_for_partner_impl(recs, company_id, partner_id, &move_type, limit)
                .await?
                .into_iter()
                .map(Value::Int),
        )))
    }
}

/// The body of `_get_most_frequent_accounts_for_partner` (account_account.py:804).
pub(crate) async fn get_most_frequent_accounts_for_partner_impl(
    recs: &Records,
    company_id: i64,
    partner_id: i64,
    move_type: &str,
    limit: Option<i64>,
) -> OdooResult<Vec<i64>> {
    let mut account_domain = Domain::leaf(&v!("active"), &v!("="), &v!(true))?;
    // Python: if allowed_account_types := self._get_name_search_account_types(move_type)
    if let Some(allowed_account_types) = get_name_search_account_types_impl(move_type) {
        account_domain = account_domain.and_(Domain::leaf(
            &v!("account_type"),
            &v!("in"),
            &Value::from_vec(allowed_account_types.iter().map(|t| Value::from(*t))),
        )?);
    }
    // Python: if base_account := self.env['res.company'].browse(company_id)
    //     .account_cash_basis_base_account_id
    let base_account = recs
        .model("res.company")
        .browse(vec![Id::Db(company_id)])
        .recs("account_cash_basis_base_account_id")
        .await?;
    if !base_account.is_empty() {
        let base_account_id = base_account.id()?.as_i64().unwrap_or_default();
        account_domain = account_domain.and_(Domain::leaf(&v!("id"), &v!("!="), &v!(base_account_id))?);
    }

    let aml = recs.model("account.move.line");
    // Python: *self.env['account.move.line']._check_company_domain(company_id)
    let check_domain = aml.call("_check_company_domain", &[v!(company_id)], &Object::new()).await?;
    let check_domain = ret_value(check_domain, "_check_company_domain")?;
    let date_to = fields_temporal::date_context_today(recs, None).await?;
    // Python: fields.Date.add(fields.Date.context_today(self), days=-365 * 2)
    let date_from = fields_temporal::add(date_to, RelativeDelta::days(-365 * 2))?;

    // Python:
    // query = self.env['account.move.line'].with_company(company_id)._search([
    //     *check_domain, ('partner_id', '=', partner_id),
    //     ('account_id', 'any', account_domain),
    //     ('date', '>=', ...), ('move_id.state', '=', 'posted')], bypass_access=True)
    // The `('account_id', 'any', domain)` condition carries a Domain value,
    // which the legacy list form cannot hold — the domain is assembled as a
    // Domain value instead of a plain list.
    let mut domain = Domain::new(&check_domain)?;
    domain = domain.and_(Domain::leaf(&v!("partner_id"), &v!("="), &v!(partner_id))?);
    domain = domain.and_(Domain::condition("account_id", "any", CondValue::Domain(Box::new(account_domain))));
    domain = domain.and_(Domain::leaf(&v!("date"), &v!(">="), &Value::from(date_from))?);
    domain = domain.and_(Domain::leaf(&v!("move_id.state"), &v!("="), &v!("posted"))?);

    let company = recs.model("res.company").browse(vec![Id::Db(company_id)]);
    let aml_with_company = aml.with_company(&company).await?;
    let query = aml_with_company._search(&domain, 0, None, None, true, true).await?;

    // Python: query.groupby = query.table.account_id
    let table = query.table();
    let account_id_field = aml.class().get_field("account_id")?.clone();
    let account_id_sql = table.get("account_id")?;
    let account_id_field_sql = FieldSQL::new(table.clone(), &account_id_field, account_id_sql.clone());
    query.set_groupby(Some(account_id_sql.clone()));

    // Python: query.order = SQL("COUNT(*) DESC, MAX(%s)", query.table.account_id.code)
    let account_code = account_id_field_sql.property("code").await?;
    query.set_order(Some(SQL::format("COUNT(*) DESC, MAX(%s)", [SqlArg::Sql(account_code)])?));
    query.set_limit(limit);

    // Python: [id_ for id_, in self.env.execute_query(query.select(query.table.account_id))]
    let select = query.select(&[account_id_sql])?;
    let rows = recs.env().execute_query(&select).await?;
    Ok(rows
        .iter()
        .filter_map(|row| row.first().and_then(Value::as_i64))
        .collect())
}

// ---------------------------------------------------------------------------
// `_order_to_sql` (account_account.py:832).
// ---------------------------------------------------------------------------

/// `_order_to_sql(self, table, order, reverse=False)` (account_account.py:832):
/// the base order SQL, with the preferred account type / ids / non-trade
/// reorderings requested through the context.
///
/// Not registered as a method (a `TableSQL` cannot travel through `call`);
/// like the `compute_sql=` hooks, Python calls it from the ORM's `_search`,
/// which uses the inherent implementation — the integrator wires this
/// function in when the dispatch goes through the method chain.
#[allow(dead_code)] // the _search dispatch does not go through the chain yet; the integrator calls it
pub async fn order_to_sql_impl(recs: &Records, table: &TableSQL, order: &str, reverse: bool) -> OdooResult<SQL> {
    let mut sql_order = recs._order_to_sql(table, order, reverse).await?;
    let context = recs.env().context();

    if order == recs.class().order() {
        // Python: if (preferred_account_type := self.env.context.get('preferred_account_type'))
        if let Some(preferred_account_type) = context.get("preferred_account_type").filter(|v| v.is_truthy()) {
            sql_order = SQL::format(
                // Python (named arguments):
                // "%(field_sql)s = %(preferred_account_type)s %(direction)s, %(base_order)s"
                "%s = %s %s, %s",
                [
                    SqlArg::Sql(table.get("account_type")?),
                    SqlArg::Value(preferred_account_type.clone()),
                    SqlArg::Sql(SQL::new(if reverse { "ASC" } else { "DESC" })?),
                    SqlArg::Sql(sql_order),
                ],
            )?;
        }
        // Python: if (preferred_account_ids := self.env.context.get('preferred_account_ids'))
        if let Some(preferred_account_ids) = context.get("preferred_account_ids").filter(|v| v.is_truthy()) {
            let ids = Value::Tuple(
                preferred_account_ids
                    .to_ids()
                    .unwrap_or_default()
                    .into_iter()
                    .map(Value::Int)
                    .collect::<Vec<_>>(),
            );
            sql_order = SQL::format(
                // Python: "%(id)s in %(preferred_account_ids)s %(direction)s, %(base_order)s"
                "%s in %s %s, %s",
                [
                    SqlArg::Sql(table.id()?),
                    SqlArg::Value(ids),
                    SqlArg::Sql(SQL::new(if reverse { "ASC" } else { "DESC" })?),
                    SqlArg::Sql(sql_order),
                ],
            )?;
        }
        // Python: if self.env.context.get('sort_by_non_trade')
        if context.get("sort_by_non_trade").is_some_and(Value::is_truthy) {
            sql_order = SQL::format(
                // Python: "%(field_sql)s %(direction)s, %(base_order)s"
                "%s %s, %s",
                [
                    SqlArg::Sql(table.get("non_trade")?),
                    SqlArg::Sql(SQL::new(if reverse { "ASC" } else { "DESC" })?),
                    SqlArg::Sql(sql_order),
                ],
            )?;
        }
    }
    Ok(sql_order)
}

// ---------------------------------------------------------------------------
// `_get_name_search_account_types` (account_account.py:860).
// ---------------------------------------------------------------------------

/// The body of `_get_name_search_account_types` (account_account.py:860).
pub(crate) fn get_name_search_account_types_impl(move_type: &str) -> Option<Vec<&'static str>> {
    let move_type_accounts: &[(&str, &[&str])] =
        &[("out", &["income"]), ("in", &["expense", "asset_fixed", "expense_direct_cost"])];
    let prefix = move_type.split('_').next().unwrap_or_default();
    move_type_accounts
        .iter()
        .find(|(key, _)| *key == prefix)
        .map(|(_, types)| types.to_vec())
}

odoo_orm::method! {
    /// `_get_name_search_account_types(self, move_type)` (account_account.py:860).
    pub async fn _get_name_search_account_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_type: String = p.get("move_type", String::new())?;
        p.done()?;
        let _ = recs;
        match get_name_search_account_types_impl(&move_type) {
            Some(types) => Ok(Ret::Value(Value::from_vec(types.iter().map(|t| Value::from(*t))))),
            None => Ok(Ret::None),
        }
    }
}

// ---------------------------------------------------------------------------
// `name_search` (account_account.py:867).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `name_search(self, name='', domain=None, operator='ilike', limit=100)`
    /// (account_account.py:869): with a `move_type` in the context, suggest
    /// the most frequent accounts of the partner first.
    pub async fn name_search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let domain: Option<Value> = p.opt("domain")?;
        let _operator: String = p.get("operator", "ilike".to_string())?;
        let limit: i64 = p.get("limit", 100)?;
        p.done()?;
        let move_type = recs.env().context().get("move_type").cloned().unwrap_or(Value::Bool(false));
        if !move_type.is_truthy() {
            // Python: return super().name_search(name, domain, operator, limit)
            return cx.call_super(recs, args, kwargs).await;
        }

        let partner = recs.env().context().get("partner_id").cloned().unwrap_or(Value::Bool(false));
        let company = recs.env().company().await?;
        let company_id = company.id()?.as_i64().unwrap_or_default();
        let suggested_accounts = if partner.is_truthy() {
            get_most_frequent_accounts_for_partner_impl(
                recs,
                company_id,
                partner.as_i64().unwrap_or_default(),
                &move_type.to_string(),
                None,
            )
            .await?
        } else {
            Vec::new()
        };

        // Python: if not name and suggested_accounts:
        //     return [(record.id, record.display_name)
        //             for record in self.sudo().browse(suggested_accounts[:limit or 100])]
        if name.is_empty() && !suggested_accounts.is_empty() {
            let slice_limit = if limit > 0 { limit as usize } else { 100 }; // Python: limit or 100
            let ids = suggested_accounts
                .iter()
                .take(slice_limit)
                .map(|id| Id::Db(*id))
                .collect::<Vec<_>>();
            let records = recs.sudo(true).browse(ids);
            let mut pairs = Vec::with_capacity(records.len());
            for record in records.iter() {
                let id = record.id()?.to_value();
                let display_name = record.get("display_name").await?;
                pairs.push(Value::from_vec([id, display_name]));
            }
            return Ok(Ret::Value(Value::from_vec(pairs)));
        }

        let digit_in_search_term = name.chars().any(|c| c.is_ascii_digit());
        // Python: search_domain = Domain('display_name', 'ilike', name) if name else []
        let search_domain = if !name.is_empty() {
            Domain::leaf(&v!("display_name"), &v!("ilike"), &v!(name))?
        } else {
            Domain::true_()
        };

        // Python passes ``domain`` (which may be None) to Domain.AND(); the
        // port raises the same way on None.
        let domain_value = domain.ok_or_else(|| OdooError::internal("Domain() invalid argument type for domain: None"))?;
        let domain = if digit_in_search_term {
            // Python: domain = Domain.AND([search_domain, domain])
            Domain::and_all([search_domain, Domain::new(&domain_value)?])
        } else if let Some(allowed_account_types) = get_name_search_account_types_impl(&move_type.to_string()) {
            // Python: type_domain = [('account_type', 'in', allowed_account_types)]
            //     domain = Domain.AND([search_domain, type_domain, domain])
            let type_domain = Domain::leaf(
                &v!("account_type"),
                &v!("in"),
                &Value::from_vec(allowed_account_types.iter().map(|t| Value::from(*t))),
            )?;
            Domain::and_all([search_domain, type_domain, Domain::new(&domain_value)?])
        } else {
            // Python: domain = Domain.AND([search_domain, [], domain])
            Domain::and_all([search_domain, Domain::new(&domain_value)?])
        };

        // Python: records = self.with_context(preferred_account_ids=suggested_accounts)
        //     .search_fetch(domain, ['display_name'], limit=limit)
        let records = recs
            .with_context(vals! {"preferred_account_ids": Value::from_vec(
                suggested_accounts.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>(),
            )})
            .search_fetch(&Value::from_vec(domain.iter_legacy()), Some(&["display_name"]), 0, Some(limit), None)
            .await?;
        let mut pairs = Vec::with_capacity(records.len());
        for record in records.iter() {
            let id = record.id()?.to_value();
            let display_name = record.get("display_name").await?;
            pairs.push(Value::from_vec([id, display_name]));
        }
        Ok(Ret::Value(Value::from_vec(pairs)))
    }
}

// ---------------------------------------------------------------------------
// `_search_display_name` (account_account.py:893).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_search_display_name(self, operator, value)` (account_account.py:894):
    /// the accounts matching a display name: the code prefix, the name (or the
    /// name path for a pattern) and the description.
    pub async fn _search_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", "ilike".to_string())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let _ = recs;
        // Python: if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Ok(Ret::None); // Python: NotImplemented
        }
        if operator == "in" {
            // Python: ('code', 'in', [(name or '').split(' ')[0] for name in value])
            let codes: Vec<Value> = value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|name| {
                    let name = name.as_str().unwrap_or_default();
                    Value::from(name.split(' ').next().unwrap_or_default())
                })
                .collect();
            return Ok(Ret::Value(v!([
                v!("|"),
                v!(["code", "in", Value::from_vec(codes)]),
                v!(["name", "in", value]),
            ])));
        }
        if let Some(name) = value.as_str() {
            // Python: field_name = 'name_path' if operator == 'ilike' else 'name'
            let field_name = if operator == "ilike" { "name_path" } else { "name" };
            let code_pattern = Value::from(format!("{}%", name.split(' ').next().unwrap_or_default()));
            return Ok(Ret::Value(v!([
                v!("|"),
                v!("|"),
                v!(["code", "=like", code_pattern]),
                v!([field_name, operator, name]),
                v!(["description", "ilike", name]),
            ])));
        }
        Ok(Ret::None) // Python: NotImplemented
    }
}

// ---------------------------------------------------------------------------
// `_search` (account_account.py:1003).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_search(self, domain, offset=0, limit=None, order=None, *,
    /// active_test=True, bypass_access=False)` (account_account.py:1004):
    /// this includes inactive accounts that have active children at any depth
    /// if active accounts are being queried.
    ///
    /// The built `Query` cannot travel through `Ret`; like the base
    /// implementation, the registered form returns the SQL code of its select.
    /// Note: the ORM's `search`/`search_fetch` call the inherent `_search`,
    /// which does not dispatch through the method chain — the integrator has
    /// to wire this override in (see the status file).
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        let active_test: bool = p.get("active_test", true)?;
        let bypass_access: bool = p.get("bypass_access", false)?;
        p.done()?;
        let context = recs.env().context();

        // Python:
        // include_inactive_account_parents = (
        //     self.env.context.get('include_inactive_account_parents', False)
        //     and active_test
        //     and self.env.context.get('active_test', True)
        //     and not any(leaf.field_expr == self._active_name for leaf in Domain(domain).iter_conditions())
        // )
        // The condition field expressions are read through the legacy list
        // form (`DomainCondition.field_expr` is crate-private).
        let active_name = recs.class().active_name().unwrap_or_default().to_string();
        let any_active_condition = Domain::new(&domain)?
            .iter_legacy()
            .into_iter()
            .any(|item| {
                item.as_slice()
                    .map(|parts| parts.len() == 3 && parts[0].as_str() == Some(active_name.as_str()))
                    .unwrap_or(false)
            });
        let include_inactive_account_parents = context
            .get("include_inactive_account_parents")
            .map_or(false, Value::is_truthy)
            && active_test
            && context.get("active_test").map_or(true, Value::is_truthy)
            && !any_active_condition;

        // Python: query = super()._search(domain, offset, limit, order,
        //     active_test=active_test and not include_inactive_account_parents,
        //     bypass_access=bypass_access)
        let query = recs._search(
            &Domain::new(&domain)?,
            offset,
            rpc_limit(limit.as_ref()),
            order.as_deref(),
            active_test && !include_inactive_account_parents,
            bypass_access,
        )
        .await?;
        if include_inactive_account_parents {
            query.add_where(SQL::format(
                r#"(
                    %s = TRUE
                    OR EXISTS (
                        SELECT 1
                          FROM account_account AS child
                         WHERE child.parent_path LIKE (%s || '%%')
                           AND child.active = TRUE
                    )
                )"#,
                [
                    SqlArg::Sql(query.table().get("active")?),
                    SqlArg::Sql(query.table().get("parent_path")?),
                ],
            )?)?;
        }
        // The registered base form returns the SQL code of the select (the
        // Query itself cannot travel through Ret).
        Ok(Ret::Value(Value::from(query.select(&[])?.sql_tuple().0)))
    }
}

