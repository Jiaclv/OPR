//! The "Helpers" section of `odoo/addons/base/wizard/base_partner_merge.py`
//! (lines 524-614): the grouping query construction and the helpers the
//! actions use -- `_generate_query`, `_compute_selected_groupby`,
//! `_partner_use_in`, `_get_ordered_partner` and `_compute_models`.

use chrono::NaiveDate;
use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SQL, SqlArg};

method! {
    /// `_generate_query(self, fields, maximum_group=100)`
    /// (base_partner_merge.py:529): build the SQL query on res_partner table
    /// to group them according to given criteria.
    ///
    /// :param fields : list of column names to group by the partners
    /// :param maximum_group : limit of the query
    ///
    /// Python returns the `SQL` object; a `Value` cannot hold one, so the
    /// registered form returns the rendered SQL text (`_process_query` takes
    /// it back -- see the status file).
    pub async fn _generate_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?
            .ok_or_else(|| OdooError::internal("_generate_query() missing 1 required positional argument: 'fields'"))?;
        let maximum_group: i64 = p.get("maximum_group", 100)?;
        p.done()?;
        let sql = generate_query(&fields, maximum_group)?;
        let (code, params) = sql.sql_tuple();
        Ok(Ret::Value(v!(odoo::sql_db::mogrify(&code, &params)?)))
    }
}

/// The body of `_generate_query` (base_partner_merge.py:529), as a pure
/// function of the criteria.
///
/// Python compares `SQL.identifier(field)` against the plain strings
/// `'email'` / `'name'` / `'vat'` with `in`; `SQL.__eq__` returns `False` for
/// non-SQL values, so those branches never trigger there (no `lower()`, no
/// space removal -- see [`super::sql_eq_str`]). The port reproduces the
/// behaviour of the Python source.
pub(crate) fn generate_query(fields: &[String], maximum_group: i64) -> OdooResult<SQL> {
    // make the list of column to group by in sql query
    let mut sql_fields: Vec<SqlArg> = Vec::new();
    for field in fields {
        let field_sql = SQL::identifier(field)?;
        if super::sql_eq_str(&field_sql, "email") || super::sql_eq_str(&field_sql, "name") {
            sql_fields.push(SQL::format("lower(%s)", [SqlArg::Sql(field_sql)])?.into());
        } else if super::sql_eq_str(&field_sql, "vat") {
            sql_fields.push(SQL::format("replace(%s, ' ', '')", [SqlArg::Sql(field_sql)])?.into());
        } else {
            sql_fields.push(field_sql.into());
        }
    }
    let group_fields = SQL::new(", ")?.join(sql_fields)?;

    // where clause : for given group by columns, only keep the 'not null' record
    // (Python: `SQL("%s IS NOT NULL", SQL.identifier(field)) for field in fields
    // if field in ['email', 'name', 'vat']` -- `field` is the plain string here)
    let criteria_fields = fields
        .iter()
        .filter(|field| matches!(field.as_str(), "email" | "name" | "vat"))
        .map(|field| Ok::<SqlArg, OdooError>(SqlArg::Sql(SQL::format("%s IS NOT NULL", [SqlArg::Sql(SQL::identifier(field)?)])?)))
        .collect::<Result<Vec<SqlArg>, OdooError>>()?;
    let criteria = SQL::new(" AND ")?.join(criteria_fields)?;

    // build the query
    // Python: `SQL("LIMIT %s", maximum_group) if maximum_group else SQL()`
    let limit = if maximum_group != 0 {
        SQL::format("LIMIT %s", [SqlArg::Value(v!(maximum_group))])?
    } else {
        SQL::new("")?
    };
    SQL::format(
        r#"SELECT min(id), array_agg(id)
            FROM res_partner
            WHERE %s
            GROUP BY %s
            HAVING COUNT(*) >= 2
            ORDER BY min(id)
            %s
            "#,
        [SqlArg::Sql(criteria), SqlArg::Sql(group_fields), SqlArg::Sql(limit)],
    )
}

method! {
    /// `_compute_selected_groupby(self)` (base_partner_merge.py:569): returns
    /// the list of field names the partner can be grouped (as merge criteria)
    /// according to the option checked on the wizard.
    pub async fn _compute_selected_groupby(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut groups: Vec<Value> = Vec::new();
        let group_by_prefix = "group_by_";

        // Python: `for field_name in self._fields: if
        // field_name.startswith(group_by_prefix): if field_name in self and
        // self[field_name]:` -- `field_name in self` checks the record cache
        for field_name in recs.class().fields.keys() {
            if field_name.starts_with(group_by_prefix)
                && recs.cache()?.contains(field_name).await?
                && recs.get(field_name).await?.is_truthy()
            {
                groups.push(v!(&field_name[group_by_prefix.len()..]));
            }
        }

        if groups.is_empty() {
            return Err(OdooError::user("You have to specify a filter for your selection."));
        }

        Ok(Ret::Value(Value::from_vec(groups)))
    }
}

method! {
    /// `_partner_use_in(self, aggr_ids, models)` (base_partner_merge.py:587):
    /// check if there is no occurence of this group of partner in the selected
    /// model.
    ///
    /// :param aggr_ids : stringified list of partner ids separated with a comma (sql array_agg)
    /// :param models : dict mapping a model name with its foreign key with res_partner table
    pub async fn _partner_use_in(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aggr_ids: Vec<i64> = p.opt("aggr_ids")?
            .ok_or_else(|| OdooError::internal("_partner_use_in() missing 1 required positional argument: 'aggr_ids'"))?;
        let models: Object = p.opt("models")?
            .ok_or_else(|| OdooError::internal("_partner_use_in() missing 1 required positional argument: 'models'"))?;
        p.done()?;
        // Python: `any(self.env[model].search_count([(field, 'in', aggr_ids)])
        // for model, field in models.items())`
        for (model, field) in &models {
            let Some(field_name) = field.as_str() else {
                return Err(OdooError::internal("_partner_use_in expects {model: field} string pairs"));
            };
            // Python: `self.env[model]` raises KeyError for an unknown model
            let model_recs = recs
                .env()
                .try_model(model)
                .map_err(|_| OdooError::internal(format!("KeyError: {model:?}")))?;
            let domain = v!([v!([field_name, "in", Value::from_vec(aggr_ids.clone())])]);
            let count = model_recs.search_count(&domain, None).await?;
            if count > 0 {
                return Ok(Ret::Value(v!(true)));
            }
        }
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_get_ordered_partner(self, partner_ids)` (base_partner_merge.py:598):
    /// helper: returns a `res.partner` recordset ordered by
    /// create_date/active fields.
    ///
    /// :param partner_ids : list of partner ids to sort
    pub async fn _get_ordered_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Vec<i64> = p.opt("partner_ids")?
            .ok_or_else(|| OdooError::internal("_get_ordered_partner() missing 1 required positional argument: 'partner_ids'"))?;
        p.done()?;
        let partners = recs.env().model("res.partner").browse(partner_ids);
        // Python: `.sorted(key=lambda p: (not p.active, (p.create_date or
        // datetime.datetime(1970, 1, 1))), reverse=True)`
        let ordered = partners
            .sorted_by(
                |partner| async move {
                    let active = partner.get("active").await?;
                    let create_date = partner.get("create_date").await?;
                    // Python: `p.create_date or datetime.datetime(1970, 1, 1)`
                    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)
                        .and_then(|date| date.and_hms_opt(0, 0, 0))
                        .expect("datetime.datetime(1970, 1, 1)");
                    let create_date = if create_date.is_truthy() { create_date } else { Value::from(epoch) };
                    Ok(Value::Tuple(vec![Value::from(!active.is_truthy()), create_date]))
                },
                true,
            )
            .await?;
        Ok(Ret::Records(ordered))
    }
}

method! {
    /// `_compute_models(self)` (base_partner_merge.py:607): compute the
    /// different models needed by the system if you want to exclude some
    /// partners.
    pub async fn _compute_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut model_mapping = Object::new();
        if recs.get("exclude_contact").await?.is_truthy() {
            model_mapping.insert("res.users".to_string(), v!("partner_id"));
        }
        // Python: `if 'account.move.line' in self.env and self.exclude_journal_item:`
        if recs.env().contains_model("account.move.line") && recs.get("exclude_journal_item").await?.is_truthy() {
            model_mapping.insert("account.move.line".to_string(), v!("partner_id"));
        }
        Ok(Ret::Value(Value::Object(model_mapping)))
    }
}
