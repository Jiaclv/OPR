//! Port of `odoo/addons/account/models/account_account.py`: the compute,
//! inverse and search-of-computed methods of `AccountAccount` (lines 314-933,
//! minus the CRUD/onchange ones of `crud.rs`) (unit
//! account-mdl-account_account).
//!
//! The `_compute_sql_*` methods of the Python file are *field hooks* taking a
//! `TableSQL` (Python: `compute_sql=...`); their bodies live in the free
//! functions `compute_sql_*` next to the ORM's own `compute_sql_related`, the
//! registered methods below take their table back from a token and the
//! fields declare them with `FieldDef::compute_sql` (the `code_path` /
//! `name_path` lambdas call `_compute_sql_field_path` through a closure).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_tools::sql::{SqlArg, SQL};

use odoo_orm::domains::value::CondValue;
use odoo_orm::domains::Domain;
use odoo_orm::fields_temporal;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;
use odoo_orm::query::{Query, TableSQL};

use super::ret_value;
use super::search::get_most_frequent_accounts_for_partner_impl;
use crate::models::account_account::ACCOUNT_CODE_NUMBER_REGEX;

// ---------------------------------------------------------------------------
// `_compute_code` (account_account.py:314) and its inverse / SQL hook.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_code(self)` (account_account.py:316): the code of the record
    /// in the active company, read from the company root's `code_store`.
    pub async fn _compute_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self.with_company(self.env.company.root_id).sudo()
        let company_root = recs.env().company().await?.recs("root_id").await?;
        let roots = recs.with_company(&company_root).await?.sudo(true);
        for (record, record_root) in recs.iter().zip(roots.iter()) {
            // Need to set record.code with `company = self.env.company`, not
            // `self.env.company.root_id`
            let code_store = record_root.get("code_store").await?;
            record.set("code", code_store).await?;
        }
        Ok(Ret::None)
    }
}

/// `_compute_sql_code(self, table)` (account_account.py:321): the SQL of the
/// company-dependent `code_store` of the record's company root.
///
/// Not registered as a method (a `TableSQL` cannot travel through `call`);
/// this is the `compute_sql=` hook of the `code` field.
pub async fn compute_sql_code(recs: &Records, table: &TableSQL) -> OdooResult<SQL> {
    let company_root = recs.env().company().await?.recs("root_id").await?;
    let table = table.with_model(recs.with_company(&company_root).await?.sudo(true));
    // Python: `return table.code_store` — the company-dependent to_sql (the
    // COALESCE over ir.default) is the ORM's gap (fields.py:1378).
    table.get_field_sql("code_store").await
}

odoo_orm::method! {
    /// `_inverse_code(self)` (account_account.py:325): write the code into the
    /// company root's `code_store`, invalidate `code` and recompute it.
    pub async fn _inverse_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company_root = recs.env().company().await?.recs("root_id").await?;
        let roots = recs.with_company(&company_root).await?.sudo(true);
        for (record, record_root) in recs.iter().zip(roots.iter()) {
            // Need to set record.code with `company = self.env.company`, not
            // `self.env.company.root_id`
            let code = record.get("code").await?;
            record_root.set("code_store", code).await?;
        }

        // Changing the code for one company should also change it for all the
        // companies which share the same root_id. The simplest way of
        // achieving this is invalidating it for all companies here. We
        // re-compute it right away for the active company, as it is used by
        // constraints while `code` is still protected.
        recs.invalidate_recordset(Some(&["code"]), false).await?;
        recs.call("_compute_code", &[], &Object::new()).await?;
        recs.call("_onchange_code", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_compute_placeholder_code` (account_account.py:337) and its SQL/search
// hooks.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_placeholder_code(self)` (account_account.py:339): the code of
    /// the account in the first company the user has access to, when the
    /// account has no code in the active company.
    pub async fn _compute_placeholder_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.set("placeholder_code", false).await?;
        for record in recs.iter() {
            let code = record.get("code").await?;
            if code.is_truthy() {
                record.set("placeholder_code", code).await?;
            } else {
                // authorized_companies := (record.company_ids & self.env['res.company']
                //     .browse(self.env.user._get_company_ids())).sorted('id')
                let company_ids = record.recs("company_ids").await?;
                let ret = recs.env().user().call("_get_company_ids", &[], &Object::new()).await?;
                let user_company_ids = ret_value(ret, "_get_company_ids")?;
                let authorized = company_ids
                    .intersect(&recs.model("res.company").browse(
                        user_company_ids.to_ids().unwrap_or_default().into_iter().map(Id::Db).collect::<Vec<_>>(),
                    ))?
                    .sorted(Some("id"), false)
                    .await?;
                if !authorized.is_empty() {
                    let company = authorized.at(0)?;
                    let code = record.with_company(&company).await?.get("code").await?;
                    if code.is_truthy() {
                        let company_name = company.get("name").await?;
                        record
                            .set("placeholder_code", format!("{code} ({company_name})"))
                            .await?;
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

/// `_compute_sql_placeholder_code(self, table)` (account_account.py:349): the
/// SQL of the placeholder code — the `code_store` of the active company root,
/// falling back on the first authorized company of the account.
///
/// The body of the `compute_sql=` hook of the `placeholder_code` field; the
/// registered method `_compute_sql_placeholder_code` below calls it with the
/// table it takes back from its token.
pub async fn compute_sql_placeholder_code(recs: &Records, table: &TableSQL) -> OdooResult<SQL> {
    let query = table.query().clone();
    // Python: `if 'account_first_company' not in query._joins` — the alias is
    // already joined when the placeholder code is used for several accounts.
    if !query.has_join("account_first_company") {
        // When multiple accounts are selected, ``placeholder_code`` is used
        // for all of them as it is in the default ``_order`` (e.g., for
        // ``account_asset_id`` and ``account_depreciation_id`` in
        // ``account_assets``).
        //
        // As ``placeholder_code`` represents the account's code in the first
        // active company to which the account belongs in the hierarchy, we
        // must ensure that we do not introduce a second ``JOIN`` to the
        // account-company relation to avoid redundancy in joins.
        let ret = recs.env().user().call("_get_company_ids", &[], &Object::new()).await?;
        let user_company_ids = ret_value(ret, "_get_company_ids")?;
        let authorized_company_ids = user_company_ids.to_ids().unwrap_or_default();
        query.add_join(
            "LEFT JOIN",
            "account_first_company",
            Some(
                SQL::format(
                    r#"(
                        SELECT DISTINCT ON (rel.account_account_id)
                            rel.account_account_id AS account_id,
                            rel.res_company_id AS company_id,
                            SPLIT_PART(res_company.parent_path, '/', 1) AS root_company_id,
                            res_company.name AS company_name
                        FROM account_account_res_company_rel rel
                        JOIN res_company
                            ON res_company.id = rel.res_company_id
                        WHERE rel.res_company_id IN %s
                    ORDER BY rel.account_account_id, company_id
                    )"#,
                    // Python passes `to_flush=self._fields['company_ids']`; the
                    // port's SQL carries no to_flush metadata.
                    [SqlArg::Value(Value::from_vec(
                        authorized_company_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>(),
                    ))],
                )?
                .into(),
            ),
            SQL::format(
                "account_first_company.account_id = %s",
                [SqlArg::Sql(table.id()?)],
            )?,
        )?;
    }
    let account_first_company = TableSQL::new("account_first_company".to_string(), None, query);

    // Python builds the COALESCE with named arguments; the port splices them
    // positionally, in the same order.
    let active_company_root = recs.env().company().await?.recs("root_id").await?;
    // Python: str(self.env.company.root_id.id) — a company without root gives
    // a key no `code_store` JSON holds; the port uses 0 for it
    let active_company_root_id = if active_company_root.is_empty() {
        0
    } else {
        active_company_root.id()?.as_i64().unwrap_or_default()
    };
    SQL::format(
        r#"
            COALESCE(
                %s->>%s,
                %s->>%s || ' (' || %s || ')'
            )
        "#,
        [
            // code_store=SQL.identifier(table._alias, 'code_store') — get the
            // raw field (because it is company dependent)
            SqlArg::Sql(SQL::identifier_sub(table.alias(), "code_store")?),
            SqlArg::Value(Value::from(active_company_root_id.to_string())),
            SqlArg::Sql(SQL::identifier_sub(table.alias(), "code_store")?),
            SqlArg::Sql(account_first_company.get("root_company_id")?),
            SqlArg::Sql(account_first_company.get("company_name")?),
        ],
    )
}

// `_search_placeholder_code(self, operator, value)` (account_account.py:395).
//
// The placeholder code resolves through its `compute_sql` hook
// (`TableSQL::get_field_sql`); the `[('id', 'in', query)]` result carries the
// query as a token (`Query::to_token`), which the domain machinery reads back.
odoo_orm::method! {
    /// `_search_placeholder_code(self, operator, value)` (account_account.py:395).
    pub async fn _search_placeholder_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "=ilike" && operator != "in" {
            return Ok(Ret::None); // Python: NotImplemented
        }
        let query = Query::new(Some(recs), None, None)?;
        // Python: self.env['account.account']._field_to_sql('account_account', 'placeholder_code', query)
        let table = query.table();
        let placeholder_code_sql = table.get_field_sql("placeholder_code").await?;
        if operator == "in" {
            // Python: tuple(value)
            let value = match value {
                Value::Array(items) => Value::Tuple(items),
                other => other,
            };
            query.add_where(SQL::format(
                "%s IN %s",
                [SqlArg::Sql(placeholder_code_sql), SqlArg::Value(value)],
            )?)?;
        } else {
            query.add_where(SQL::format(
                "%s ILIKE %s",
                [SqlArg::Sql(placeholder_code_sql), SqlArg::Value(value)],
            )?)?;
        }
        // Python: [('id', 'in', query)]
        let triple = Value::from_vec([v!("id"), v!("in"), query.to_token()]);
        Ok(Ret::Value(Value::from_vec([triple])))
    }
}

// ---------------------------------------------------------------------------
// `_compute_parent_ids` (account_account.py:406), the field paths
// (`_compute_field_path` :411, `_compute_sql_field_path` :419) and the root
// (`_compute_account_root` :445).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_parent_ids(self)` (account_account.py:407): the ancestors
    /// listed in `parent_path`.
    pub async fn _compute_parent_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for account in recs.iter() {
            let parent_path = account.get("parent_path").await?;
            let ids: Vec<Id> = parent_path
                .as_str()
                .unwrap_or_default()
                .split('/')
                .filter(|label| !label.is_empty())
                .filter_map(|label| label.parse::<i64>().ok())
                .map(Id::Db)
                .collect();
            account.set("parent_ids", Value::from_vec(ids.iter().map(Id::to_value))).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_field_path(self, fname)` (account_account.py:411): the
    /// `{fname}_path` of the record, the parent values joined with `' / '`.
    pub async fn _compute_field_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        p.done()?;
        let path_field = format!("{fname}_path");
        for record in recs.iter() {
            let parents = record.recs("parent_ids").await?;
            let parents_field_values = parents.mapped(&fname).await?;
            if parents_field_values.iter().all(Value::is_truthy) {
                let joined = parents_field_values
                    .iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join(" / ");
                record.set(&path_field, joined).await?;
            } else {
                record.set(&path_field, false).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// `_compute_sql_field_path(self, table, fname)` (account_account.py:419): the
/// SQL of `code_path` / `name_path`, an aggregation of the ancestors' codes
/// and names joined through a lateral path table. The body of the
/// `compute_sql` hook of the two fields (their lambdas call it).
pub async fn compute_sql_field_path(recs: &Records, table: &TableSQL, fname: &str) -> OdooResult<SQL> {
    let path_table = table.make_alias("path_table");
    let company_root = recs.env().company().await?.recs("root_id").await?;
    let ancestor_model = recs.with_company(&company_root).await?.sudo(true);
    let ancestor_table = TableSQL::new("ancestor".to_string(), Some(ancestor_model), path_table.query().clone());
    // Python: `ancestors_ids=ancestor_table.id, ancestors_codes=ancestor_table.code,
    //         ancestors_names=ancestor_table.name` — the code resolves through its own
    // `compute_sql` hook (`_compute_sql_code`)
    let ancestors_ids = ancestor_table.id()?;
    let ancestors_codes = ancestor_table.get_field_sql("code").await?;
    let ancestors_names = ancestor_table.get_field_sql("name").await?;
    table.query().add_join(
        "LEFT JOIN",
        path_table.clone(),
        Some(
            SQL::format(
                r#"(
                    SELECT child.id AS id,
                           CASE
                           WHEN COUNT(%s) = COUNT(%s)
                           THEN STRING_AGG(%s, ' / ' ORDER BY ord)
                            END AS code_path,
                           STRING_AGG(%s, ' / ' ORDER BY ord) AS name_path
                      FROM account_account child
        CROSS JOIN LATERAL UNNEST(STRING_TO_ARRAY(RTRIM(child.parent_path, '/'), '/')) WITH ORDINALITY AS t(id, ord)
                      JOIN account_account ancestor ON ancestor.id = t.id::int
                  GROUP BY child.id
                )"#,
                [
                    SqlArg::Sql(ancestors_codes.clone()),
                    SqlArg::Sql(ancestors_ids),
                    SqlArg::Sql(ancestors_codes),
                    SqlArg::Sql(ancestors_names),
                ],
            )?
            .into(),
        ),
        SQL::format("%s = %s", [SqlArg::Sql(path_table.id()?), SqlArg::Sql(table.id()?)])?,
    )?;
    // Python: `return path_table[f'{fname}_path']`
    path_table.get(&format!("{fname}_path"))
}

odoo_orm::method! {
    /// `_compute_account_root(self)` (account_account.py:447): the account
    /// root matched by the placeholder code.
    pub async fn _compute_account_root(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let placeholder_code = record.get("placeholder_code").await?;
            // Python: record.root_id = self.env['account.root']._from_account_code(...)
            let ret = recs
                .model("account.root")
                .call("_from_account_code", &[placeholder_code], &Object::new())
                .await?;
            let root_value = match ret {
                Ret::Records(root) => match root.ids() {
                    [id] => id.to_value(),
                    _ => Value::Bool(false),
                },
                Ret::Value(value) => value,
                Ret::None => Value::Bool(false),
            };
            record.set("root_id", root_value).await?;
        }
        Ok(Ret::None)
    }
}

/// `_compute_sql_account_root(self, table)` (account_account.py:451): the SQL
/// of `root_id` — the first two characters of the placeholder code, which
/// resolves through its own `compute_sql` hook.
pub async fn compute_sql_account_root(_recs: &Records, table: &TableSQL) -> OdooResult<SQL> {
    let placeholder_code = table.get_field_sql("placeholder_code").await?;
    SQL::format("SUBSTRING(%s, 1, 2)", [SqlArg::Sql(placeholder_code)])
}

// `_search_account_root(self, operator, value)` (account_account.py:457): a
// domain matching the accounts of the given account roots.
//
// Python returns `NotImplemented` for the operators it does not support; the
// port returns `None`, which the domain machinery turns into the same
// "Unsupported operator" error after the fallbacks (see `domains/condition.rs`).
odoo_orm::method! {
    /// `_search_account_root(self, operator, value)` (account_account.py:457).
    pub async fn _search_account_root(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if !matches!(operator.as_str(), "in" | "child_of" | "any") {
            return Ok(Ret::None); // Python: NotImplemented
        }
        let mut extra_domain = Domain::false_();
        let root_ids: Vec<Id>;
        if operator == "any" {
            // Python: isinstance(value, Domain) and value.field_expr == 'display_name'
            //     and value.operator == 'in' â†’ self.env['account.root'].browse(value.value)
            // The port receives the legacy list form of the domain (the search
            // values travel through `call`).
            let domain = Domain::new_internal(&value)?;
            let ids = std::cell::RefCell::new(Vec::new());
            let is_match = domain.is_condition("display_name", &["in"], Some(&|cond: &CondValue| {
                ids.borrow_mut()
                    .extend(cond.as_value_list().iter().filter_map(Value::as_i64));
                true
            }));
            if !is_match {
                return Ok(Ret::None); // Python: NotImplemented
            }
            root_ids = ids.into_inner().into_iter().map(Id::Db).collect();
        } else {
            // Python: if value and isinstance(value, Iterable) and not all(value)
            let items = value.as_slice().map(<[Value]>::to_vec);
            let mut ids_value = value.clone();
            if value.is_truthy() && items.is_some() && !items.as_ref().unwrap().iter().all(Value::is_truthy) {
                extra_domain = Domain::leaf(&v!("root_id"), &v!("="), &v!(false))?;
                ids_value = Value::from_vec(items.unwrap().into_iter().filter(Value::is_truthy));
            }
            root_ids = match &ids_value {
                Value::Array(ids) | Value::Tuple(ids) => {
                    ids.iter().filter_map(Value::as_i64).map(Id::Db).collect()
                }
                other => other.as_i64().map(Id::Db).into_iter().collect(),
            };
        }
        let roots = recs.model("account.root").browse(root_ids);
        // Domain.OR(Domain('placeholder_code', '=ilike',
        //     root.name + ('' if operator in ['in', 'any'] and not root.parent_id else '%'))
        //     for root in roots) | extra_domain
        let mut domains = Vec::with_capacity(roots.len());
        for root in roots.iter() {
            let name = root.get("name").await?;
            let parent_id = root.recs("parent_id").await?;
            let suffix =
                if matches!(operator.as_str(), "in" | "any") && parent_id.is_empty() { "" } else { "%" };
            let pattern = Value::from(format!("{}{suffix}", name.to_string()));
            domains.push(Domain::leaf(&v!("placeholder_code"), &v!("=ilike"), &pattern)?);
        }
        let domain = Domain::or_all(domains).or_(extra_domain);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

// ---------------------------------------------------------------------------
// `_search_panel_domain_image` (account_account.py:476).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_search_panel_domain_image(self, field_name, domain, set_count=False,
    /// limit=None)` (account_account.py:476): the account-root image of the
    /// search panel. The Python body needs the SQL of the computed `code`
    /// field (explicit `compute_sql=` not carried by `FieldDef`), and the
    /// BaseModel fallback is not ported in the ORM either.
    pub async fn _search_panel_domain_image(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let _domain: Value = p.get("domain", Value::Null)?;
        let _set_count: bool = p.get("set_count", false)?;
        let _limit: Option<Value> = p.opt("limit")?;
        p.done()?;
        if field_name != "root_id" {
            todo!(
                "TODO(port): account/models/account_account.py:478 uses \
                 super()._search_panel_domain_image (BaseModel method, unit orm-search)"
            )
        }
        todo!(
            "TODO(port): account/models/account_account.py:485 the body needs \
             _field_to_sql('account_account', 'code', ...) — the computed 'code' carries an \
             explicit compute_sql= the port's FieldDef does not represent (ORM contract gap)"
        )
    }
}

// ---------------------------------------------------------------------------
// `_compute_used` (account_account.py:493).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_used(self)` (account_account.py:493): whether the account has
    /// journal items (of any company).
    pub async fn _compute_used(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: Domain('id', 'in', self.ids) & Domain('used', '=', True)
        let domain = Domain::leaf(
            &v!("id"),
            &v!("in"),
            &Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
        )?
        .and_(Domain::leaf(&v!("used"), &v!("="), &v!(true))?);
        // Python: set(self.sudo().with_context(active_test=False)._search(domain))
        let query = recs
            .sudo(true)
            .with_context(vals! {"active_test": false})
            ._search(&domain, 0, None, None, true, false)
            .await?;
        let used_ids: std::collections::HashSet<i64> = query.get_result_ids().await?.into_iter().collect();
        for record in recs.iter() {
            let id = record.id()?.as_i64().unwrap_or_default();
            record.set("used", used_ids.contains(&id)).await?;
        }
        Ok(Ret::None)
    }
}

/// `_compute_sql_used(self, table)` (account_account.py:499): the SQL of
/// `used` — the existence of journal items on the account.
///
/// Not registered as a method (a `TableSQL` cannot travel through `call`);
/// this is the `compute_sql=` hook of the `used` field.
pub async fn compute_sql_used(table: &TableSQL) -> OdooResult<SQL> {
    let model = table
        .model()
        .ok_or_else(|| OdooError::internal("compute_sql_used() needs a table with a model"))?
        .clone();
    let aml_model = model.sudo(true).model("account.move.line");
    let query = Query::new(Some(&aml_model), None, None)?;
    // Python: query.table.account_id — a stored many2one column
    let account_id = query.table().get("account_id")?;
    query.add_where(SQL::format("%s = %s", [SqlArg::Sql(account_id), SqlArg::Sql(table.id()?)])?)?;
    SQL::format("EXISTS %s", [SqlArg::Sql(query.subselect(&[SQL::new("")?])?)])
}

// ---------------------------------------------------------------------------
// `_search_new_account_code` (account_account.py:504).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_search_new_account_code(self, start_code, cache=None)`
    /// (account_account.py:505): get an account code that is available for
    /// creating a new account in the active company by starting from an
    /// existing code and incrementing it.
    ///
    /// Examples (account_account.py:511):
    ///
    /// ```text
    /// +--------------+-----------------------------------------------------------+
    /// |  start_code  | codes checked for availability                            |
    /// +==============+===========================================================+
    /// |    102100    | 102101, 102102, 102103, 102104, ...                       |
    /// +--------------+-----------------------------------------------------------+
    /// |     1598     | 1599, 1600, 1601, 1602, ...                               |
    /// +--------------+-----------------------------------------------------------+
    /// |   10.01.08   | 10.01.09, 10.01.10, 10.01.11, 10.01.12, ...               |
    /// +--------------+-----------------------------------------------------------+
    /// |   10.01.97   | 10.01.98, 10.01.99, 10.01.97.copy2, 10.01.97.copy3, ...   |
    /// +--------------+-----------------------------------------------------------+
    /// |    1021A     | 1021A, 1022A, 1023A, 1024A, ...                           |
    /// +--------------+-----------------------------------------------------------+
    /// |    hello     | hello.copy, hello.copy2, hello.copy3, hello.copy4, ...    |
    /// +--------------+-----------------------------------------------------------+
    /// |     9998     | 9999, 9998.copy, 9998.copy2, 9998.copy3, ...              |
    /// +--------------+-----------------------------------------------------------+
    /// ```
    ///
    /// :param str start_code: the code to increment until an available one is
    ///     found
    /// :param set[str] cache: a set of codes which you know are already used
    ///     (optional, to speed up the method). If none is given, the method
    ///     will use cache = ``{start_code}``, i.e. the method will return the
    ///     first available code *strictly* greater than start_code. If you
    ///     want the method to start at start_code, you should explicitly pass
    ///     cache={}.
    ///
    /// :return: an available new account code for the active company. It will
    ///     normally have length ``len(start_code)``. If incrementing the last
    ///     digits starting from ``start_code`` does not work, the method will
    ///     try as a fallback ``'{start_code}.copy'``, ``'{start_code}.copy2'``,
    ///     ... ``'{start_code}.copy99'``.
    pub async fn _search_new_account_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let start_code: String = p.get("start_code", String::new())?;
        let cache: Option<Vec<String>> = p.opt("cache")?;
        p.done()?;
        let cache = match cache {
            Some(codes) => codes.into_iter().collect::<std::collections::HashSet<_>>(),
            None => std::collections::HashSet::from([start_code.clone()]),
        };
        Ok(Ret::Value(v!(search_new_account_code_impl(recs, &start_code, &cache).await?)))
    }
}

/// The body of `_search_new_account_code`, callable with a real cache
/// (`defaultdict(set)` semantics live with the callers).
pub(crate) async fn search_new_account_code_impl(
    recs: &Records,
    start_code: &str,
    cache: &std::collections::HashSet<String>,
) -> OdooResult<String> {
    if start_code.is_empty() {
        return Ok(start_code.to_string());
    }

    // `code_is_available(new_code)`: determine whether `new_code` is
    // available in the active company. A code is available for creating a
    // new account in a company if no account with the same code belongs to
    // a parent or a child company. We use the same definition of
    // availability in `_ensure_code_is_unique` and both methods need to be
    // kept in sync.
    let code_is_available = |new_code: &str, cache: &std::collections::HashSet<String>| {
        let recs = recs.clone();
        let new_code = new_code.to_string();
        let cache = cache.clone();
        async move {
            if cache.contains(&new_code) {
                return Ok::<bool, OdooError>(false);
            }
            let company = recs.env().company().await?;
            let company_id = company.id()?.as_i64().unwrap_or_default();
            let domain = v!([
                v!(["code", "=", new_code]),
                v!("|"),
                v!(["company_ids", "parent_of", company_id]),
                v!(["company_ids", "child_of", company_id]),
            ]);
            let count = recs
                .sudo(true)
                .with_context(vals! {"active_test": false})
                .search_count(&domain, Some(1))
                .await?;
            Ok(count == 0)
        }
    };

    if code_is_available(start_code, cache).await? {
        return Ok(start_code.to_string());
    }

    // Python: start_str, digits_str, end_str = ACCOUNT_CODE_NUMBER_REGEX.match(start_code).groups()
    let caps = ACCOUNT_CODE_NUMBER_REGEX.captures(start_code)
        .ok_or_else(|| OdooError::internal(format!("ACCOUNT_CODE_NUMBER_REGEX does not match {start_code:?}")))?;
    let start_str = caps.get(1).map(|m| m.as_str()).unwrap_or_default();
    let digits_str = caps.get(2).map(|m| m.as_str()).unwrap_or_default();
    let end_str = caps.get(3).map(|m| m.as_str()).unwrap_or_default();

    if !digits_str.is_empty() {
        let d = digits_str.len();
        let n: i64 = digits_str.parse().unwrap_or_default();
        // Python: range(n+1, 10**d) — bound the power like Python's big ints
        // would (an i64 overflow cannot happen for a code of sane length).
        let limit = 10i64.checked_pow(d as u32).unwrap_or(i64::MAX);
        for num in n + 1..limit {
            let new_code = format!("{start_str}{num:0d$}{end_str}");
            if code_is_available(&new_code, cache).await? {
                return Ok(new_code);
            }
        }
    }

    for num in 0..99i64 {
        // Python: f'{start_code}.copy{num and num + 1 or ""}'
        let new_code = if num == 0 {
            format!("{start_code}.copy")
        } else {
            format!("{start_code}.copy{}", num + 1)
        };
        if code_is_available(&new_code, cache).await? {
            return Ok(new_code);
        }
    }

    Err(OdooError::user("Cannot generate an unused account code."))
}

// ---------------------------------------------------------------------------
// The balance computes (account_account.py:588-670).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_current_balance(self)` (account_account.py:589): the balance
    /// across all the selected companies, converted into the main company's
    /// currency.
    pub async fn _compute_current_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let date_to = fields_temporal::date_context_today(recs, None).await?;
        let aml = recs.model("account.move.line").with_context(vals! {
            "currency_translation": "cta",
            "date_to": date_to,
        });
        let company_ids = Value::from_vec(recs.env().companies().await?.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let domain = v!([
            v!(["account_id", "in", Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())]),
            v!(["parent_state", "=", "posted"]),
            v!(["company_id", "in", company_ids]),
        ]);
        let rows = aml
            ._read_group(&domain, &["account_id".to_string()], &["consolidation_balance:sum".to_string()], &[], 0, None, None)
            .await?;
        let balances: HashMap<i64, Value> = rows
            .iter()
            .filter_map(|row| {
                let items = row.as_slice()?;
                let account_id = items.first()?.as_i64()?;
                let balance = items.get(1)?.clone();
                Some((account_id, balance))
            })
            .collect();
        for record in recs.iter() {
            let id = record.id()?.as_i64().unwrap_or_default();
            record.set("current_balance", balances.get(&id).cloned().unwrap_or(v!(0))).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_related_taxes_amount(self)` (account_account.py:606): the
    /// number of active taxes using the account on a repartition line.
    pub async fn _compute_related_taxes_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company = recs.env().company().await?;
        let tax_model = recs.model("account.tax");
        // Python: *self.env['account.tax']._check_company_domain(self.env.company)
        // — the company recordset travels as its ids (contract Â§13).
        let check_domain = tax_model
            .call(
                "_check_company_domain",
                &[Value::from_vec(company.ids().iter().map(Id::to_value).collect::<Vec<_>>())],
                &Object::new(),
            )
            .await?;
        let check_domain = ret_value(check_domain, "_check_company_domain")?;
        let mut domain_items = check_domain.as_slice().unwrap_or_default().to_vec();
        for record in recs.iter() {
            domain_items.push(v!(["repartition_line_ids.account_id", "in", record.id()?.to_value()]));
            let domain = Value::from_vec(domain_items.clone());
            let count = tax_model.search_count(&domain, None).await?;
            record.set("related_taxes_amount", count).await?;
            domain_items.pop();
        }
        Ok(Ret::None)
    }
}

/// `_compute_sql_related_taxes_amount(self, table)` (account_account.py:613):
/// the SQL of `related_taxes_amount` — a lateral count of the taxes whose
/// repartition lines use the account.
///
/// Not registered as a method (a `TableSQL` cannot travel through `call`);
/// this is the `compute_sql=` hook of the `related_taxes_amount` field.
pub async fn compute_sql_related_taxes_amount(table: &TableSQL) -> OdooResult<SQL> {
    let query = table.query().clone();
    let count_tax_alias = Query::make_alias(table.alias(), "count");

    query.add_join(
        "LEFT JOIN LATERAL",
        count_tax_alias.clone(),
        Some(
            SQL::format(
                r#"(
                    SELECT COUNT(DISTINCT tax.id) AS tax_count
                      FROM account_tax_repartition_line repartition_line
                      JOIN account_tax tax
                        ON tax.id = repartition_line.tax_id
                     WHERE repartition_line.account_id = %s
                       AND tax.active
                )"#,
                [SqlArg::Sql(SQL::identifier_sub(table.alias(), "id")?)],
            )?
            .into(),
        ),
        SQL::new("TRUE")?,
    )?;
    SQL::identifier_sub(&count_tax_alias, "tax_count")
}

// ---------------------------------------------------------------------------
// The company computes (account_account.py:635-644).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_company_currency_id(self)` (account_account.py:636).
    pub async fn _compute_company_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: self.company_currency_id = self.env.company.currency_id
        let currency = recs.env().company().await?.recs("currency_id").await?;
        let value = match currency.ids() {
            [id] => id.to_value(),
            _ => Value::Bool(false),
        };
        recs.set("company_currency_id", value).await?;
        Ok(Ret::None)
    }
}

/// `_compute_sql_company_currency_id(self, table)` (account_account.py:639):
/// the SQL of `company_currency_id` — the currency of the current company.
///
/// Not registered as a method (a `TableSQL` cannot travel through `call`);
/// this is the `compute_sql=` hook of the `company_currency_id` field.
pub async fn compute_sql_company_currency_id(recs: &Records, _table: &TableSQL) -> OdooResult<SQL> {
    // Python: return SQL("%s", self.env.company.currency_id.id)
    let currency = recs.env().company().await?.recs("currency_id").await?;
    let currency_id = match currency.ids() {
        [id] => id.as_i64().unwrap_or_default(),
        _ => 0,
    };
    SQL::format("%s", [SqlArg::Value(Value::Int(currency_id))])
}

odoo_orm::method! {
    /// `_compute_company_fiscal_country_code(self)` (account_account.py:643).
    pub async fn _compute_company_fiscal_country_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: self.company_fiscal_country_code = self.env.company.account_fiscal_country_id.code
        let country = recs.env().company().await?.recs("account_fiscal_country_id").await?;
        let code = country.get("code").await?;
        recs.set("company_fiscal_country_code", code).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_compute_opening_debit_credit` (account_account.py:646).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_opening_debit_credit(self)` (account_account.py:647): the
    /// opening debit/credit/balance of the accounts, read from the company's
    /// opening move.
    pub async fn _compute_opening_debit_credit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company = recs.env().company().await?;
        let opening_move = company.recs("account_opening_move_id").await?;
        if recs.ids().is_empty() || opening_move.is_empty() {
            return Ok(Ret::None);
        }
        let opening_move_id = opening_move.id()?.as_i64().unwrap_or_default();
        let sql = SQL::format_named(
            r#"
            SELECT line.account_id,
                   SUM(line.balance) AS balance,
                   SUM(line.debit) AS debit,
                   SUM(line.credit) AS credit
              FROM account_move_line line
             WHERE line.move_id = %(opening_move_id)s
               AND line.account_id IN %(account_ids)s
             GROUP BY line.account_id
            "#,
            &vals! {
                "account_ids": Value::Tuple(recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
                "opening_move_id": opening_move_id,
            },
        )?;
        let (query, params) = sql.into_parts();
        let cr = recs.env().cr();
        cr.execute(&query, &params).await?;
        let rows = cr.dictfetchall().await?;
        let result: HashMap<i64, &Object> = rows
            .iter()
            .filter_map(|row| {
                let account_id = row.get("account_id")?.as_i64()?;
                Some((account_id, row))
            })
            .collect();
        for record in recs.iter() {
            let id = record.id()?.as_i64().unwrap_or_default();
            let empty = vals! {"debit": 0, "credit": 0, "balance": 0};
            let res: &Object = result.get(&id).copied().unwrap_or(&empty);
            // Python: record.opening_debit = record.opening_debit or res['debit']
            for (fname, key) in [("opening_debit", "debit"), ("opening_credit", "credit"), ("opening_balance", "balance")] {
                let current = record.get(fname).await?;
                if !current.is_truthy() {
                    record.set(fname, res.get(key).cloned().unwrap_or(v!(0))).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The type/tags/group computes (account_account.py:672-747).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_account_type(self)` (account_account.py:672): take the type
    /// of the closest parent account, by code.
    pub async fn _compute_account_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let accounts_to_process = recs
            .filtered(|account| {
                Box::pin(async move {
                    let code = account.get("code").await?;
                    let account_type = account.get("account_type").await?;
                    Ok(code.is_truthy() && !account_type.is_truthy())
                })
            })
            .await?;
        get_closest_parent_account_impl(recs, &accounts_to_process, "account_type", &v!("asset_current")).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_account_tags(self)` (account_account.py:677): take the tags
    /// of the closest parent account, by code.
    pub async fn _compute_account_tags(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let accounts_to_process = recs
            .filtered(|account| {
                Box::pin(async move {
                    let code = account.get("code").await?;
                    let tags = account.recs("tag_ids").await?;
                    Ok(code.is_truthy() && tags.is_empty())
                })
            })
            .await?;
        get_closest_parent_account_impl(recs, &accounts_to_process, "tag_ids", &v!([])).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_closest_parent_account(self, accounts_to_process, field_name,
    /// default_value)` (account_account.py:681): retrieve the closest parent
    /// account based on account codes for the given accounts to process and
    /// assign the value of the parent to the specified field.
    ///
    /// The recordset and default value parameters travel as ids through the
    /// call convention (contract Â§13); the compute methods above use the
    /// `impl` form directly.
    pub async fn _get_closest_parent_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let accounts_to_process: Value = p.get("accounts_to_process", Value::Null)?;
        let field_name: String = p.get("field_name", String::new())?;
        let default_value: Value = p.get("default_value", Value::Null)?;
        p.done()?;
        let accounts = recs.browse(accounts_to_process.to_ids().unwrap_or_default().into_iter().map(Id::Db).collect::<Vec<_>>());
        get_closest_parent_account_impl(recs, &accounts, &field_name, &default_value).await?;
        Ok(Ret::None)
    }
}

/// The body of `_get_closest_parent_account` (account_account.py:681).
///
/// :param accounts_to_process: Records of accounts to be processed.
/// :param field_name: Name of the field to be updated with the closest parent
///     account value.
/// :param default_value: Default value to be assigned if no parent account is
///     found.
pub(crate) async fn get_closest_parent_account_impl(
    recs: &Records,
    accounts_to_process: &Records,
    field_name: &str,
    default_value: &Value,
) -> OdooResult<()> {
    // Python: assert field_name in self._fields
    if recs.class().field(field_name).is_none() {
        return Err(OdooError::internal(format!(
            "model {:?} has no field {:?}",
            recs.model_name(),
            field_name,
        )));
    }

    let company = recs.env().company().await?;
    // Python: *self._check_company_domain(self.env.company)
    let check_domain = recs
        .call("_check_company_domain", &[Value::from_vec(company.ids().iter().map(Id::to_value).collect::<Vec<_>>())], &Object::new())
        .await?;
    let check_domain = ret_value(check_domain, "_check_company_domain")?;
    let mut domain_items = vec![v!(["code", "!=", false])];
    domain_items.extend(check_domain.as_slice().unwrap_or_default().iter().cloned());
    let all_accounts = recs
        .search_read(
            Some(&Value::from_vec(domain_items)),
            Some(vec!["code".to_string(), field_name.to_string()]),
            0,
            None,
            Some("code"),
            Object::new(),
        )
        .await?;
    // Python: accounts_with_codes = {account['code']: account[field_name] for
    // account in all_accounts} — ordered by code (the search_read order).
    let mut accounts_with_codes: Vec<(String, Value)> = Vec::new();
    if let Some(rows) = all_accounts.as_slice() {
        for row in rows {
            let code = row.get("code").map(Value::to_string).unwrap_or_default();
            let value = row.get(field_name).cloned().unwrap_or(Value::Bool(false));
            accounts_with_codes.push((code, value));
        }
    }
    let codes_list: Vec<&str> = accounts_with_codes.iter().map(|(code, _)| code.as_str()).collect();
    for account in accounts_to_process.iter() {
        let code = account.get("code").await?;
        let code = code.as_str().unwrap_or_default();
        // Python: closest_index = bisect_left(codes_list, account.code) - 1
        let insertion = codes_list.partition_point(|candidate| *candidate < code);
        let closest_index = insertion as i64 - 1;
        let value = if closest_index != -1 {
            accounts_with_codes
                .get(closest_index as usize)
                .map(|(_, value)| value.clone())
                .unwrap_or_else(|| default_value.clone())
        } else {
            default_value.clone()
        };
        account.set(field_name, value).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `include_initial_balance` / `internal_group` / `reconcile`
// (account_account.py:706-747).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_include_initial_balance(self)` (account_account.py:707).
    pub async fn _compute_include_initial_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for account in recs.iter() {
            let internal_group = account.get("internal_group").await?;
            let account_type = account.get("account_type").await?;
            let include = internal_group != v!("income")
                && internal_group != v!("expense")
                && account_type != v!("equity_unaffected");
            account.set("include_initial_balance", include).await?;
        }
        Ok(Ret::None)
    }
}

// `_search_include_initial_balance(self, operator, value)`
// (account_account.py:711): only the `in` operator is supported.
odoo_orm::method! {
    /// `_search_include_initial_balance(self, operator, value)` (account_account.py:711).
    pub async fn _search_include_initial_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" {
            return Ok(Ret::None); // Python: NotImplemented
        }
        Ok(Ret::Value(v!([
            v!(["internal_group", "not in", v!(["income", "expense"])]),
            v!(["account_type", "!=", "equity_unaffected"]),
        ])))
    }
}

odoo_orm::method! {
    /// `_get_internal_group(self, account_type)` (account_account.py:716): the
    /// first part of the account type, before the underscore.
    pub async fn _get_internal_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let account_type: String = p.get("account_type", String::new())?;
        p.done()?;
        let _ = recs;
        // Python: account_type.split('_', maxsplit=1)[0]
        let group = account_type.splitn(2, '_').next().unwrap_or_default();
        Ok(Ret::Value(v!(group)))
    }
}

odoo_orm::method! {
    /// `_compute_internal_group(self)` (account_account.py:720).
    pub async fn _compute_internal_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for account in recs.iter() {
            let account_type = account.get("account_type").await?;
            let group = if account_type.is_truthy() {
                Value::from(account_type.as_str().unwrap_or_default().splitn(2, '_').next().unwrap_or_default())
            } else {
                Value::Bool(false)
            };
            account.set("internal_group", group).await?;
        }
        Ok(Ret::None)
    }
}

// `_search_internal_group(self, operator, value)` (account_account.py:724):
// the `in` operator becomes `=like` conditions on the account types; the
// `not in` operator is not supported (Python `NotImplemented`), the other
// ones fall back on the field's own condition.
odoo_orm::method! {
    /// `_search_internal_group(self, operator, value)` (account_account.py:724).
    pub async fn _search_internal_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" {
            if operator == "not in" {
                return Ok(Ret::None); // Python: NotImplemented
            }
            // use compute_sql
            let domain = Domain::leaf(&v!("internal_group"), &Value::from(operator.as_str()), &value)?;
            return Ok(Ret::Value(Value::from_vec(domain.iter_legacy())));
        }
        // Domain.OR(Domain('account_type', '=like', self._get_internal_group(v) + '%') for v in value)
        let mut domains = Vec::new();
        for item in value.as_slice().unwrap_or_default() {
            let group = item.as_str().unwrap_or_default().splitn(2, '_').next().unwrap_or_default();
            let pattern = Value::from(format!("{group}%"));
            domains.push(Domain::leaf(&v!("account_type"), &v!("=like"), &pattern)?);
        }
        let domain = Domain::or_all(domains);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

/// `_compute_sql_internal_group(self, table)` (account_account.py:735): the
/// SQL of `internal_group` — the first underscore-separated part of
/// `account_type`.
///
/// Not registered as a method (a `TableSQL` cannot travel through `call`);
/// this is the `compute_sql=` hook of the `internal_group` field.
pub async fn compute_sql_internal_group(table: &TableSQL) -> OdooResult<SQL> {
    // Python: return SQL("split_part(%s, '_', 1)", table.account_type)
    SQL::format("split_part(%s, '_', 1)", [SqlArg::Sql(table.get("account_type")?)])
}

// ---------------------------------------------------------------------------
// The registered forms of the `compute_sql` hooks (account_account.py:321,
// 349, 419, 451, 499, 613, 639, 735): the field machinery hands the table out
// as a token (`TableSQL::to_token`), taken back here.
// ---------------------------------------------------------------------------

/// The table argument of a `compute_sql` method (`(self, table)`), taken
/// back from its token.
fn table_of(args: &[Value], kwargs: &Object) -> OdooResult<TableSQL> {
    let mut p = Params::new(args, kwargs);
    let table_value: Value = p.get("table", Value::Null)?;
    p.done()?;
    TableSQL::from_token(&table_value)
}

/// The SQL of a `compute_sql` hook packed as the `[sql, params]` pair the
/// field machinery expects.
fn sql_ret(sql: SQL) -> Ret {
    let (sql, params) = sql.sql_tuple();
    Ret::Value(v!([sql, v!(params)]))
}

odoo_orm::method! {
    /// `_compute_sql_code(self, table)` (account_account.py:321): the
    /// company-dependent `code_store` of the record's company root.
    pub async fn _compute_sql_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(compute_sql_code(recs, &table).await?))
    }
}

odoo_orm::method! {
    /// `_compute_sql_placeholder_code(self, table)` (account_account.py:349).
    pub async fn _compute_sql_placeholder_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(compute_sql_placeholder_code(recs, &table).await?))
    }
}

odoo_orm::method! {
    /// `_compute_sql_field_path(self, table, fname)` (account_account.py:419).
    pub async fn _compute_sql_field_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table_value: Value = p.get("table", Value::Null)?;
        let fname: String = p.get("fname", String::new())?;
        p.done()?;
        let table = TableSQL::from_token(&table_value)?;
        Ok(sql_ret(compute_sql_field_path(recs, &table, &fname).await?))
    }
}

odoo_orm::method! {
    /// `_compute_sql_account_root(self, table)` (account_account.py:451).
    pub async fn _compute_sql_account_root(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(compute_sql_account_root(recs, &table).await?))
    }
}

odoo_orm::method! {
    /// `_compute_sql_used(self, table)` (account_account.py:499).
    pub async fn _compute_sql_used(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(compute_sql_used(&table).await?))
    }
}

odoo_orm::method! {
    /// `_compute_sql_related_taxes_amount(self, table)` (account_account.py:613).
    pub async fn _compute_sql_related_taxes_amount(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(compute_sql_related_taxes_amount(&table).await?))
    }
}

odoo_orm::method! {
    /// `_compute_sql_company_currency_id(self, table)` (account_account.py:639).
    pub async fn _compute_sql_company_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(compute_sql_company_currency_id(recs, &table).await?))
    }
}

odoo_orm::method! {
    /// `_compute_sql_internal_group(self, table)` (account_account.py:735).
    pub async fn _compute_sql_internal_group(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        Ok(sql_ret(compute_sql_internal_group(&table).await?))
    }
}

odoo_orm::method! {
    /// `_compute_reconcile(self)` (account_account.py:739): the reconciliation
    /// default of the account type. For other asset/liability accounts, no
    /// change is done to account.reconcile.
    pub async fn _compute_reconcile(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for account in recs.iter() {
            let internal_group = account.get("internal_group").await?;
            let account_type = account.get("account_type").await?;
            if internal_group == v!("income") || internal_group == v!("expense") || internal_group == v!("equity") {
                account.set("reconcile", false).await?;
            } else if account_type == v!("asset_receivable") || account_type == v!("liability_payable") {
                account.set("reconcile", true).await?;
            } else if account_type == v!("asset_cash")
                || account_type == v!("liability_credit_card")
                || account_type == v!("off_balance")
            {
                account.set("reconcile", false).await?;
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_compute_display_name` (account_account.py:941) and the asset tag hook.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_should_display_asset_tag(self)` (account_account.py:927): hook method
    /// to determine whether the 'Asset' tag should be displayed in the
    /// account display name. To be overridden in account_asset module.
    pub async fn _should_display_asset_tag(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!(false)))
    }
}

odoo_orm::method! {
    /// `_compute_display_name(self)` (account_account.py:943): the code and
    /// the name path of the account, with the suggested/asset tags of the
    /// formatted form.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let context = recs.env().context();
        let formatted_display_name = context.get("formatted_display_name").cloned().unwrap_or(Value::Bool(false));
        let new_line = '\n';
        let mut preferred_account_ids: Vec<i64> = context
            .get("preferred_account_ids")
            .and_then(Value::to_ids)
            .unwrap_or_default();
        let move_type = context.get("move_type").cloned().unwrap_or(Value::Bool(false));
        let partner = context.get("partner_id").cloned().unwrap_or(Value::Bool(false));
        if move_type.is_truthy() && partner.is_truthy() && preferred_account_ids.is_empty() {
            let company = recs.env().company().await?;
            let company_id = company.id()?.as_i64().unwrap_or_default();
            let partner_id = partner.as_i64().unwrap_or_default();
            preferred_account_ids = get_most_frequent_accounts_for_partner_impl(recs, company_id, partner_id, &move_type.to_string(), None).await?;
        }
        let has_group = match recs
            .env()
            .user()
            .call("has_group", &[v!("account.group_account_readonly")], &Object::new())
            .await?
        {
            Ret::Value(value) => value.is_truthy(),
            _ => return Err(OdooError::internal("has_group did not return a value")),
        };
        for account in recs.iter() {
            if formatted_display_name.is_truthy() {
                // Python:
                // f"""{(self.env.user.has_group('account.group_account_readonly') and account.code) or ''} {account.name_path}"""
                // f"""{f' `{_("Suggested")}`' if account.id in preferred_account_ids else ''}"""
                // f"""{f' `{_("Asset")}`' if account._should_display_asset_tag() else ''}"""
                // f"""{f'{new_line}--{account.description}--' if account.description else ''}"""
                let code = account.get("code").await?;
                let name_path = account.get("name_path").await?;
                let code_part = if has_group && code.is_truthy() { code.to_string() } else { String::new() };
                let mut display_name = format!("{code_part} {}", name_path.to_string());
                let account_id = account.id()?.as_i64().unwrap_or_default();
                if preferred_account_ids.contains(&account_id) {
                    display_name.push_str(" `Suggested`");
                }
                let ret = account.call("_should_display_asset_tag", &[], &Object::new()).await?;
                if ret_value(ret, "_should_display_asset_tag")?.is_truthy() {
                    display_name.push_str(" `Asset`");
                }
                let description = account.get("description").await?;
                if description.is_truthy() {
                    display_name.push_str(&format!("{new_line}--{}--", description.to_string()));
                }
                account.set("display_name", display_name).await?;
            } else {
                let code = account.get("code").await?;
                let name = account.get("name").await?;
                let display_name = if code.is_truthy() && has_group {
                    format!("{} {}", code.to_string(), name.to_string())
                } else {
                    name.to_string()
                };
                account.set("display_name", display_name).await?;
            }
        }
        Ok(Ret::None)
    }
}


