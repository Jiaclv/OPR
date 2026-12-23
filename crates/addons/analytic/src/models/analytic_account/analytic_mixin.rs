//! Port of `odoo/addons/analytic/models/analytic_mixin.py`: the abstract
//! `analytic.mixin` model and its `analytic_distribution` handling
//! (analytic_mixin.py:13-324).
//!
//! The SQL fragments of `_query_analytic_accounts` cannot travel through a
//! dynamic call as `SQL` objects; the registered method returns the
//! `[sql_text, params]` form of `SQL::sql_tuple()` (the compute_sql
//! convention, docs/ORM_DESIGN.md §11), and the unit calls the Rust helper
//! [`query_analytic_accounts_sql`] directly.

use std::collections::{HashMap, HashSet};

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_tools::float_utils::{float_compare, float_round, RoundingMethod};
use odoo_tools::sql::SQL;

use super::shared::ids_value;
use super::analytic_plan::get_all_plans;

/// `default=lambda self: self.env['decimal.precision'].precision_get("Percentage
/// Analytic")` (analytic_mixin.py:25).
fn default_analytic_precision() -> odoo_orm::fields::MethodSpec {
    odoo_orm::fields::MethodSpec::Default(std::sync::Arc::new(|recs: &Records| {
        Box::pin(async move {
            let ret = recs
                .model("decimal.precision")
                .call("precision_get", &[v!("Percentage Analytic")], &Object::new())
                .await?;
            match ret {
                Ret::Value(value) => Ok(value),
                _ => Ok(Value::Null),
            }
        })
    }))
}

/// `analytic.mixin` (`models.AbstractModel`): adds the `analytic_distribution`
/// JSON field to the models that mix it in.
pub struct AnalyticMixin;

impl ModelDef for AnalyticMixin {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("analytic.mixin") // _name
            .abstract_() // models.AbstractModel
            .description("Analytic Mixin") // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::json("analytic_distribution")
                .string("Analytic Distribution")
                .compute("_compute_analytic_distribution")
                .search("_search_analytic_distribution")
                .store(true)
                .copy(true)
                .readonly(false),
            FieldDef::integer("analytic_precision").store(false).default(default_analytic_precision()),
            // Python leaves the relation implicit (the '%s_%s_rel' of the tables)
            FieldDef::many2many("distribution_analytic_account_ids", "account.analytic.account", "", "", "")
                .compute("_compute_distribution_analytic_account_ids")
                .search("_search_distribution_analytic_account_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("init", init).private(),
            Method::new("_query_analytic_accounts", _query_analytic_accounts),
            // @api.model
            Method::new("_get_analytic_account_ids_from_distributions", _get_analytic_account_ids_from_distributions)
                .model(),
            Method::new("_compute_distribution_analytic_account_ids", _compute_distribution_analytic_account_ids)
                .depends(&["analytic_distribution"]),
            Method::new("_search_distribution_analytic_account_ids", _search_distribution_analytic_account_ids),
            Method::new("_compute_analytic_distribution", _compute_analytic_distribution),
            Method::new("_search_analytic_distribution", _search_analytic_distribution),
            // @api.constrains('analytic_distribution')
            Method::new("_check_analytic_distribution", _check_analytic_distribution)
                .constrains(&["analytic_distribution"]),
            Method::new("_read_group_groupby", _read_group_groupby),
            Method::new("_read_group_select", _read_group_select),
            Method::new("_get_count_id", _get_count_id),
            Method::new("filtered_domain", filtered_domain),
            Method::new("write", write),
            Method::new("_clean_stale_analytic_distributions", _clean_stale_analytic_distributions),
            // @api.model_create_multi
            Method::new("create", create).model().create_multi(),
            Method::new("_validate_distribution", _validate_distribution),
            Method::new("_sanitize_values", _sanitize_values),
            Method::new("_modifiying_distribution_values", _modifiying_distribution_values),
            Method::new("_merge_distribution", _merge_distribution),
        ]
    }
}

// ---------------------------------------------------------------------------
// Schema (analytic_mixin.py:33-47).
// ---------------------------------------------------------------------------

method! {
    /// `init(self)` (analytic_mixin.py:33): add a gin index for the json
    /// search on the keys, on the models that actually have a table.
    async fn init(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let table = recs.class().table();
        let field = recs.class().get_field("analytic_distribution")?;
        if odoo_tools::sql::table_exists(recs.env().cr(), &table).await? && field.store.unwrap_or(true) {
            let query = format!(
                r#"
                CREATE INDEX IF NOT EXISTS {table}_analytic_distribution_accounts_gin_index
                                        ON {table} USING gin(regexp_split_to_array(jsonb_path_query_array(analytic_distribution, '$.keyvalue()."key"')::text, '\D+'));
            "#
            );
            recs.env().cr().execute(&query, &[]).await?;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

// ---------------------------------------------------------------------------
// `_query_analytic_accounts` (analytic_mixin.py:43).
// ---------------------------------------------------------------------------

/// The body of `_query_analytic_accounts(table=False)` (analytic_mixin.py:43):
/// the SQL array of the account ids found in the keys of the distribution.
pub(super) async fn query_analytic_accounts_sql(recs: &Records, table: Option<&str>) -> OdooResult<SQL> {
    let table = table.map(str::to_string).unwrap_or_else(|| recs.class().table());
    let field_sql = recs._field_to_sql(&table, "analytic_distribution", None).await?;
    SQL::format(
        r#"regexp_split_to_array(jsonb_path_query_array(%s, '$.keyvalue()."key"')::text, '\D+')"#,
        [odoo_tools::sql::SqlArg::Sql(field_sql)],
    )
}

method! {
    /// `_query_analytic_accounts(self, table=False)` (analytic_mixin.py:43).
    /// The `SQL` object cannot travel through a dynamic call: the registered
    /// form returns `[sql_text, params]` (`SQL::sql_tuple()`), like the
    /// `compute_sql` convention; the in-unit callers use
    /// [`query_analytic_accounts_sql`].
    async fn _query_analytic_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: Option<String> = p.opt("table")?;
        p.done()?;
        let sql = query_analytic_accounts_sql(recs, table.as_deref()).await?;
        let (text, params) = sql.sql_tuple();
        Ok(Ret::Value(v!([text, params])))
    }
}

// ---------------------------------------------------------------------------
// Distributions helpers (analytic_mixin.py:49-76).
// ---------------------------------------------------------------------------

method! {
    /// `_get_analytic_account_ids_from_distributions(distributions)`
    /// (analytic_mixin.py:50): the account ids mentioned in the keys of the
    /// given distribution(s). Python returns a `set`; the port returns it
    /// sorted (a `Value` list has a stable order).
    async fn _get_analytic_account_ids_from_distributions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let distributions: Value = p.get("distributions", Value::Null)?;
        p.done()?;
        let mut ids: HashSet<i64> = HashSet::new();
        match distributions.as_slice() {
            // isinstance(distributions, (list, tuple, set))
            Some(items) => {
                for distribution in items {
                    for key in distribution.as_object().unwrap_or(&Object::new()).keys() {
                        collect_account_ids(key, &mut ids)?;
                    }
                }
            }
            None => {
                for key in distributions.as_object().unwrap_or(&Object::new()).keys() {
                    collect_account_ids(key, &mut ids)?;
                }
            }
        }
        let mut sorted: Vec<i64> = ids.into_iter().collect();
        sorted.sort();
        Ok(Ret::Value(Value::from_vec(sorted)))
    }
}

/// `int(_id) for _id in key.split(',')` of
/// `_get_analytic_account_ids_from_distributions` (a non-numeric id raises,
/// like Python's `int()`).
fn collect_account_ids(key: &str, ids: &mut HashSet<i64>) -> OdooResult<()> {
    for part in key.split(',') {
        let id = part
            .trim()
            .parse::<i64>()
            .map_err(|_| OdooError::internal(format!("invalid literal for int() with base 10: {part:?}")))?;
        ids.insert(id);
    }
    Ok(())
}

method! {
    /// `_compute_distribution_analytic_account_ids(self)` (analytic_mixin.py:60):
    /// the accounts of the distribution that still exist.
    async fn _compute_distribution_analytic_account_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // all_ids = {int(_id) ... if _id.isdigit()}
        let mut all_ids: HashSet<i64> = HashSet::new();
        for rec in recs.iter() {
            let distribution = rec.get("analytic_distribution").await?;
            for key in distribution.as_object().unwrap_or(&Object::new()).keys() {
                for part in key.split(',') {
                    if part.chars().all(|c| c.is_ascii_digit()) && !part.is_empty() {
                        if let Ok(id) = part.parse::<i64>() {
                            all_ids.insert(id);
                        }
                    }
                }
            }
        }
        let existing = recs
            .model("account.analytic.account")
            .browse(all_ids.into_iter().map(Id::Db).collect::<Vec<_>>())
            .exists()
            .await?;
        let existing_ids: HashSet<i64> = existing.ids().iter().filter_map(|id| id.as_i64()).collect();
        for rec in recs.iter() {
            let distribution = rec.get("analytic_distribution").await?;
            let mut ids: Vec<i64> = Vec::new();
            for key in distribution.as_object().unwrap_or(&Object::new()).keys() {
                for part in key.split(',') {
                    if part.chars().all(|c| c.is_ascii_digit()) && !part.is_empty() {
                        if let Ok(id) = part.parse::<i64>() {
                            if existing_ids.contains(&id) && !ids.contains(&id) {
                                // Python: `unique(...)` keeps the first occurrence
                                ids.push(id);
                            }
                        }
                    }
                }
            }
            let accounts = recs.model("account.analytic.account").browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>());
            rec.set("distribution_analytic_account_ids", ids_value(&accounts)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_distribution_analytic_account_ids(self, operator, value)`
    /// (analytic_mixin.py:67).
    async fn _search_distribution_analytic_account_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let mut operator = operator;
        let mut value = value;
        if matches!(operator.as_str(), "any" | "not any" | "any!" | "not any!") {
            if let Some(domain) = value.as_slice() {
                // isinstance(value, Domain): value = search(value).ids
                let parsed = Domain::new(&Value::from_vec(domain.to_vec()))?;
                let legacy = Value::from_vec(parsed.iter_legacy());
                let accounts = recs
                    .model("account.analytic.account")
                    .search(&legacy, 0, None, None)
                    .await?;
                value = ids_value(&accounts);
            } else if let Some(query) = odoo_orm::query::Query::from_token(&value) {
                // isinstance(value, Query): value = value.get_result_ids()
                let ids = query.get_result_ids().await?;
                value = Value::from_vec(ids.into_iter().map(Value::Int).collect::<Vec<_>>());
            } else {
                return Ok(Ret::None); // Python: return NotImplemented
            }
            operator = if matches!(operator.as_str(), "any" | "any!") { "in".to_string() } else { "not in".to_string() };
        }
        Ok(Ret::Value(v!([v!(["analytic_distribution", operator.as_str(), value])])))
    }
}

method! {
    /// `_compute_analytic_distribution(self)` (analytic_mixin.py:78): to
    /// override.
    async fn _compute_analytic_distribution(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_search_analytic_distribution(self, operator, value)`
    /// (analytic_mixin.py:81): search the distribution by the account names.
    /// The final `Domain.custom(to_sql=...)` of the Python method has no
    /// `Value` form (the custom-SQL leaf cannot cross a dynamic call), so the
    /// port stops at the ids computation -- see the status file.
    async fn _search_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Don't use this override when account_report_analytic_groupby is
        // truly in the context: `analytic_distribution` doesn't have the same
        // format and the table is a temporary one (see
        // _prepare_lines_for_analytic_groupby).
        let groupby_context = recs.env().context().get("account_report_analytic_groupby").is_some_and(Value::is_truthy);
        let falsy_in_value = matches!(operator.as_str(), "in" | "not in")
            && value.as_slice().unwrap_or_default().iter().any(|v| !v.is_truthy());
        if groupby_context || falsy_in_value {
            return Ok(Ret::Value(v!([v!(["analytic_distribution", operator.as_str(), value])])));
        }

        // reformulate the condition as <field> in/not in <ids>
        let mut ids: Vec<Value> = Vec::new();
        if matches!(operator.as_str(), "in" | "not in") {
            let items = value.as_slice().unwrap_or_default().to_vec();
            for item in items {
                // Python: `search_value(v, exact=True) if isinstance(value, str)
                // else [v]` -- `value` is the whole list here, so the isinstance
                // is always False and the items are kept as they are.
                ids.push(item);
            }
        } else if matches!(operator.as_str(), "ilike" | "not ilike") {
            ids = search_distribution_value(recs, &value, false).await?;
            let operator = if operator.starts_with("not") { "not in" } else { "in" };
            return finish_search_analytic_distribution(recs, operator, ids).await;
        } else {
            return Err(OdooError::user("Operation not supported"));
        }
        finish_search_analytic_distribution(recs, &operator, ids).await
    }
}

/// `search_value(value, exact)` (analytic_mixin.py:88): the ids of the
/// accounts whose display name matches.
async fn search_distribution_value(recs: &Records, value: &Value, exact: bool) -> OdooResult<Vec<Value>> {
    let operator = if exact { "=" } else { "ilike" };
    let value = value.clone();
    let query = recs
        .model("account.analytic.account")
        ._search(
            &Domain::new(&v!([v!(["display_name", operator, value])]))?,
            0,
            None,
            None,
            true,
            false,
        )
        .await?;
    Ok(query.get_result_ids().await?.into_iter().map(Value::Int).collect())
}

/// The tail of `_search_analytic_distribution`: the `Domain.custom` result.
async fn finish_search_analytic_distribution(
    recs: &Records,
    operator: &str,
    ids: Vec<Value>,
) -> OdooResult<Ret> {
    if ids.is_empty() {
        // not ids found, just let it optimize to a constant
        // (Python: `Domain(operator == 'not in')` -- TRUE for 'not in')
        return Ok(Ret::Value(Value::Bool(operator == "not in")));
    }
    // keys can be comma-separated ids, we will split those into an array and
    // then make an array comparison with the list of ids to check
    let ids: Vec<Value> = ids.iter().filter(|id| id.is_truthy()).map(|id| Value::from(id.to_string())).collect();
    let ids_sql = query_analytic_accounts_sql(recs, None).await?;
    let _ = ids;
    let _ = ids_sql;
    todo!(
        "TODO(port): analytic_mixin.py:113 the Domain.custom(to_sql=...) result (a '%s && %s' \
         array comparison on the distribution keys) cannot cross a dynamic search-method call \
         as a Value; needs a Rust-side contract for search methods returning custom domains"
    )
}

// ---------------------------------------------------------------------------
// Constraints (analytic_mixin.py:126).
// ---------------------------------------------------------------------------

method! {
    /// `_check_analytic_distribution(self)` (analytic_mixin.py:127): the keys
    /// of the distribution are comma-separated account ids.
    async fn _check_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let distribution = record.get("analytic_distribution").await?;
            let bad = distribution.as_object().unwrap_or(&Object::new()).keys().any(|key| {
                key.split(',').any(|part| !part.chars().all(|c| c.is_ascii_digit()) || part.is_empty())
            });
            if bad {
                return Err(OdooError::validation("Wrong analytic distribution format"));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// read_group overrides (analytic_mixin.py:136-170).
// ---------------------------------------------------------------------------

method! {
    /// `_read_group_groupby(table, groupby_spec)` (analytic_mixin.py:136): to
    /// group by `analytic_distribution`, join a per-account projection of the
    /// query and group by the account id.
    async fn _read_group_groupby(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groupby_spec: String = p.get("groupby_spec", String::new())?;
        p.done()?;
        if groupby_spec == "analytic_distribution" {
            let table = odoo_orm::models_search::table_of(recs)?;
            let query = table.query();
            let _ = query;
            // Python: query._joins['distribution'] = (SQL(), SQL(...), SQL())
            // (a comma-FROM table: an empty join kind) and
            // query._where_clauses = [] (the clauses moved into the nested
            // query). The port's Query API renders every join as
            // '%s %s ON (%s)' and has no public way to clear the where
            // clauses, so the mutation cannot be expressed yet.
            todo!(
                "TODO(port): analytic_mixin.py:136 the Query port cannot render the comma-FROM \
                 join (empty join kind) of _joins['distribution'] nor clear the where clauses"
            );
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_read_group_select(table, aggregate_spec)` (analytic_mixin.py:157).
    async fn _read_group_select(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        // the registered base form only binds `aggregate_spec`; the table
        // crosses as a token when the caller follows the Python signature
        let aggregate_spec: String = p.get("aggregate_spec", String::new())?;
        let table_value: Option<Value> = p.opt("table")?;
        p.done()?;
        let table = match table_value {
            Some(value) if !value.is_null() => TableSQL::from_token(&value)?,
            _ => odoo_orm::models_search::table_of(recs)?,
        };
        if table.alias() == "distribution" && aggregate_spec != "__count" {
            return Err(OdooError::internal(format!(
                "analytic_distribution grouping does not accept {aggregate_spec} as aggregate."
            )));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_count_id(query)` (analytic_mixin.py:162): the id column to count
    /// for the model of the query. The `SQL` result crosses as its text.
    async fn _get_count_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let table = odoo_orm::models_search::table_of(recs)?;
        let alias = table.alias().to_string();
        let column = match alias.as_str() {
            "account_move_line" => "move_id",
            "purchase_order_line" => "order_id",
            "account_asset" | "hr_expense" => "id",
            _ => {
                return Err(OdooError::internal(format!(
                    "{alias} does not support analytic_distribution grouping."
                )))
            }
        };
        Ok(Ret::Value(v!(column)))
    }
}

// ---------------------------------------------------------------------------
// `filtered_domain` (analytic_mixin.py:172).
// ---------------------------------------------------------------------------

method! {
    /// `filtered_domain(domain)` (analytic_mixin.py:172): filter based on the
    /// accounts used (i.e. allowing a name_search) instead of the
    /// distribution.
    async fn filtered_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_value: Value = p.get("domain", v!([]))?;
        p.done()?;
        let domain = Domain::new(&domain_value)?;
        let mapped = domain.map_conditions(&mut |cond| {
            let (cond_field, cond_operator, cond_value) = condition_triple(cond);
            if cond_field == "analytic_distribution" {
                Domain::condition("distribution_analytic_account_ids", cond_operator, CondValue::from_value(cond_value))
            } else {
                Domain::from(cond.clone())
            }
        });
        // Python: `super().filtered_domain(domain)` -- the base implementation
        // is the typed `Records::filtered_domain` (the chain has no base
        // `filtered_domain` method to call).
        let records = recs.filtered_domain(&mapped).await?;
        Ok(Ret::Records(records))
    }
}

/// `(field_expr, operator, value)` of a domain condition, through its legacy
/// leaf (the fields of a `DomainCondition` are crate-private; the idiom of
/// mail/mail_message_2.rs).
fn condition_triple(cond: &odoo_orm::domains::DomainCondition) -> (String, String, Value) {
    let legacy = Domain::from(cond.clone()).iter_legacy();
    match legacy.first().and_then(Value::as_slice) {
        Some([field, operator, value]) => (
            field.as_str().unwrap_or_default().to_string(),
            operator.as_str().unwrap_or_default().to_string(),
            value.clone(),
        ),
        _ => (String::new(), String::new(), Value::Null),
    }
}

// ---------------------------------------------------------------------------
// create / write (analytic_mixin.py:179-228).
// ---------------------------------------------------------------------------

method! {
    /// `write(vals)` (analytic_mixin.py:179): format the
    /// analytic_distribution float values, so equality on
    /// analytic_distribution can be done.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if vals.contains_key("analytic_distribution") {
            recs.call("_clean_stale_analytic_distributions", &[], &Object::new()).await?;
        }
        let decimal_precision = precision_of(recs).await?;
        sanitize_values(&mut vals, decimal_precision)?;
        let vals_value = Value::Object(vals);
        cx.call_super(recs, &[vals_value], &Object::new()).await
    }
}

method! {
    /// `_clean_stale_analytic_distributions(self)` (analytic_mixin.py:188):
    /// persist the removal of deleted analytic accounts, in batch.
    async fn _clean_stale_analytic_distributions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.is_empty()
            || recs.env().context().get("skip_analytic_sync").is_some_and(Value::is_truthy)
        {
            return Ok(Ret::None);
        }
        // distributions = {record.id: record.analytic_distribution for record in self if ...}
        let mut distributions: Vec<(Value, Object)> = Vec::new();
        for record in recs.iter() {
            let distribution = record.get("analytic_distribution").await?;
            if distribution.is_truthy() {
                let object = match distribution {
                    Value::Object(object) => object,
                    _ => Object::new(),
                };
                distributions.push((record.id()?.to_value(), object));
            }
        }
        // account_ids = {int(account_id) ... if account_id.isdigit()}
        let mut account_ids: HashSet<i64> = HashSet::new();
        for (_record_id, distribution) in &distributions {
            for (key, _percentage) in distribution {
                if key != "__update__" {
                    for account_id in key.split(',') {
                        if account_id.chars().all(|c| c.is_ascii_digit()) && !account_id.is_empty() {
                            account_ids.insert(account_id.parse().unwrap_or_default());
                        }
                    }
                }
            }
        }
        let existing = recs
            .model("account.analytic.account")
            .browse(account_ids.into_iter().map(Id::Db).collect::<Vec<_>>())
            .exists()
            .await?;
        let existing_ids: HashSet<i64> = existing.ids().iter().filter_map(|id| id.as_i64()).collect();

        // to_write = defaultdict(list): cleaned distribution -> [record ids]
        let mut to_write: Vec<(Object, Vec<Value>)> = Vec::new();
        for (record_id, distribution) in &distributions {
            let mut cleaned: Vec<(String, f64)> = Vec::new();
            let mut push_cleaned = |key: String, percentage: f64| {
                if let Some(entry) = cleaned.iter_mut().find(|(k, _)| *k == key) {
                    entry.1 += percentage;
                } else {
                    cleaned.push((key, percentage));
                }
            };
            for (key, percentage) in distribution {
                if key == "__update__" {
                    push_cleaned(key.clone(), percentage.to_f64().unwrap_or(0.0));
                    continue;
                }
                let valid_ids: Vec<&str> = key
                    .split(',')
                    .filter(|account_id| {
                        account_id.chars().all(|c| c.is_ascii_digit())
                            && !account_id.is_empty()
                            && existing_ids.contains(&account_id.parse::<i64>().unwrap_or_default())
                    })
                    .collect();
                if !valid_ids.is_empty() {
                    push_cleaned(valid_ids.join(","), percentage.to_f64().unwrap_or(0.0));
                }
            }
            let cleaned_object = object_of_cleaned(&cleaned);
            // `if cleaned != distribution`
            if !objects_equal(&cleaned_object, distribution) {
                if let Some(entry) = to_write.iter_mut().find(|(key, _)| objects_equal(key, &cleaned_object)) {
                    entry.1.push(record_id.clone());
                } else {
                    to_write.push((cleaned_object, vec![record_id.clone()]));
                }
            }
        }
        for (cleaned, ids) in to_write {
            // records = self.browse(ids).with_context(skip_analytic_sync=True)
            let records = recs
                .browse(ids.iter().filter_map(|id| id.to_i64().map(Id::Db)).collect::<Vec<_>>())
                .with_context(vals! {"skip_analytic_sync": true});
            records.set("analytic_distribution", Value::Object(cleaned)).await?;
            records.flush_recordset(Some(&["analytic_distribution"])).await?;
        }
        Ok(Ret::None)
    }
}

/// `{key: value}` object built from the ordered `(key, percentage)` pairs.
fn object_of_cleaned(cleaned: &[(String, f64)]) -> Object {
    let mut object = Object::new();
    for (key, percentage) in cleaned {
        object.insert(key.clone(), Value::from(*percentage));
    }
    object
}

/// Python dict equality (`cleaned != distribution`): same keys, same values.
fn objects_equal(cleaned: &Object, distribution: &Object) -> bool {
    cleaned.len() == distribution.len()
        && cleaned.iter().all(|(key, value)| {
            distribution
                .get(key)
                .map(|other| value.py_eq(other))
                .unwrap_or(false)
        })
}

method! {
    /// `create(vals_list)` (analytic_mixin.py:224): format the
    /// analytic_distribution float values.
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let decimal_precision = precision_of(recs).await?;
        let items = match vals_list_value {
            Value::Object(_) => vec![vals_list_value],
            _ => vals_list_value.as_slice().unwrap_or_default().to_vec(),
        };
        let mut sanitized: Vec<Value> = Vec::with_capacity(items.len());
        for item in items {
            let mut vals = Object::from_value(&item)?;
            sanitize_values(&mut vals, decimal_precision)?;
            sanitized.push(Value::Object(vals));
        }
        cx.call_super(recs, &[Value::from_vec(sanitized)], &Object::new()).await
    }
}

/// `self.env['decimal.precision'].precision_get('Percentage Analytic')`.
async fn precision_of(recs: &Records) -> OdooResult<i64> {
    let ret = recs
        .model("decimal.precision")
        .call("precision_get", &[v!("Percentage Analytic")], &Object::new())
        .await?;
    Ok(ret_value_of(ret).to_i64().unwrap_or_default())
}

/// Unwrap a dynamic-call result that must be a value.
fn ret_value_of(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        _ => Value::Null,
    }
}

method! {
    /// `_validate_distribution(**kwargs)` (analytic_mixin.py:230).
    async fn _validate_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_, kwargs) = p.remaining();
        if !recs.env().context().get("validate_analytic").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }
        let company = recs.recs("company_id").await?;
        let plans_model = recs.model("account.analytic.plan").sudo(true).with_company(&company).await?;
        let ret = plans_model.call("get_relevant_plans", &[], &kwargs).await?;
        let plans = match ret {
            Ret::Value(value) => value,
            _ => Value::Null,
        };
        // mandatory_plans_ids = [plan['id'] for plan in ... if plan['applicability'] == 'mandatory']
        let mut mandatory_plans_ids: Vec<i64> = Vec::new();
        for plan in plans.as_slice().unwrap_or_default() {
            let applicability = plan.get("applicability").cloned().unwrap_or(Value::Null);
            let id = plan.get("id").and_then(Value::to_i64).unwrap_or_default();
            if applicability.as_str() == Some("mandatory") {
                mandatory_plans_ids.push(id);
            }
        }
        if mandatory_plans_ids.is_empty() {
            return Ok(Ret::None);
        }
        let decimal_precision = precision_of(recs).await?;
        let distribution = recs.get("analytic_distribution").await?;
        // distribution_by_root_plan = {root_plan.id: sum of the percentages}
        let mut distribution_by_root_plan: HashMap<i64, f64> = HashMap::new();
        for (analytic_account_ids, percentage) in distribution.as_object().unwrap_or(&Object::new()) {
            let percentage = percentage.to_f64().unwrap_or(0.0);
            let ids: Vec<Id> = analytic_account_ids
                .to_string()
                .split(',')
                .filter_map(|part| part.trim().parse::<i64>().ok())
                .map(Id::Db)
                .collect();
            let accounts = recs.model("account.analytic.account").browse(ids).exists().await?;
            for account in accounts.iter() {
                let root_plan = account.recs("root_plan_id").await?;
                let root_plan_id = root_plan.ids().first().and_then(|id| id.as_i64()).unwrap_or_default();
                *distribution_by_root_plan.entry(root_plan_id).or_insert(0.0) += percentage;
            }
        }
        for plan_id in &mandatory_plans_ids {
            let amount = distribution_by_root_plan.get(plan_id).copied().unwrap_or(0.0);
            if float_compare(amount, 100.0, Some(decimal_precision), None)? != 0 {
                return Err(OdooError::validation(
                    "One or more lines require a 100% analytic distribution.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_sanitize_values(vals, decimal_precision)` (analytic_mixin.py:246):
    /// normalize the float of the distribution.
    async fn _sanitize_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        let decimal_precision: i64 = p.get("decimal_precision", 0)?;
        p.done()?;
        sanitize_values(&mut vals, decimal_precision)?;
        Ok(Ret::Value(Value::Object(vals)))
    }
}

/// The body of `_sanitize_values` (analytic_mixin.py:246), mutating the vals
/// like Python does.
fn sanitize_values(vals: &mut Object, decimal_precision: i64) -> OdooResult<()> {
    if let Some(distribution) = vals.get("analytic_distribution").cloned() {
        // `vals.get('analytic_distribution') and {...}`: a falsy distribution
        // is kept as it is
        let new_distribution = if distribution.is_truthy() {
            let mut object = Object::new();
            for (account_id, amount) in distribution.as_object().unwrap_or(&Object::new()) {
                if account_id != "__update__" {
                    let amount = amount.to_f64().ok_or_else(|| {
                        OdooError::internal(format!(
                            "float_round() argument must be a float, not {}",
                            amount.type_name()
                        ))
                    })?;
                    object.insert(
                        account_id.clone(),
                        Value::from(float_round(amount, Some(decimal_precision), None, RoundingMethod::HalfUp)?),
                    );
                } else {
                    object.insert(account_id.clone(), amount.clone());
                }
            }
            Value::Object(object)
        } else {
            distribution
        };
        vals.insert("analytic_distribution".to_string(), new_distribution);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_modifiying_distribution_values` / `_merge_distribution`
// (analytic_mixin.py:255-324).
// ---------------------------------------------------------------------------

method! {
    /// `_modifiying_distribution_values(old_distribution, new_distribution)`
    /// (analytic_mixin.py:255): the parts of the distributions keyed by the
    /// plans that change and the plans that don't. The Python tuple keys
    /// (sorted account ids) cross as comma-joined id strings, and the result
    /// as `[non_changing_values, changing_values, non_changing_amount,
    /// changing_amount]`.
    async fn _modifiying_distribution_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let old_distribution: Object = p.get("old_distribution", Object::new())?;
        let mut new_distribution: Object = p.get("new_distribution", Object::new())?;
        p.done()?;
        let (non_changing, changing) =
            modifying_distribution_values(recs, old_distribution, &mut new_distribution).await?;
        let encode = |values: &HashMap<Vec<i64>, f64>| -> Value {
            let mut object = Object::new();
            let mut keys: Vec<&Vec<i64>> = values.keys().collect();
            keys.sort();
            for key in keys {
                let percentage = values[key];
                let joined = key.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(",");
                object.insert(joined, Value::from(percentage));
            }
            Value::Object(object)
        };
        Ok(Ret::Value(v!([
            encode(&non_changing.0),
            encode(&changing.0),
            Value::from(non_changing.1),
            Value::from(changing.1),
        ])))
    }
}

/// The result of [`modifying_distribution_values`]: the values keyed by the
/// sorted account ids, and their total.
type DistributionPart = (HashMap<Vec<i64>, f64>, f64);

/// The body of `_modifiying_distribution_values` (analytic_mixin.py:255), the
/// shape the Rust callers use (`new_distribution` loses its `__update__` key,
/// like the Python `pop`).
async fn modifying_distribution_values(
    recs: &Records,
    mut old_distribution: Object,
    new_distribution: &mut Object,
) -> OdooResult<(DistributionPart, DistributionPart)> {
    // fnames_to_update = set(new_distribution.pop('__update__', ()))
    let fnames_to_update: HashSet<String> = match new_distribution.shift_remove("__update__") {
        Some(value) => value
            .as_slice()
            .unwrap_or_default()
            .iter()
            .map(|fname| fname.to_string())
            .collect(),
        None => HashSet::new(),
    };
    if !old_distribution.is_empty() {
        // might be set before in `create`
        old_distribution.shift_remove("__update__");
    }
    let (project_plan, other_plans) = get_all_plans(recs).await?;
    let all_plans = project_plan.concat_one(&other_plans)?;
    // non_changing_plans = {plan ... if plan._column_name() not in fnames_to_update}
    let mut non_changing_plan_ids: HashSet<i64> = HashSet::new();
    for plan in all_plans.iter() {
        let column = super::shared::ret_required(
            plan.call("_column_name", &[], &Object::new()).await?,
            "plan._column_name",
        )?;
        if !fnames_to_update.contains(&column.to_string()) {
            if let Some(id) = plan.ids().first().and_then(|id| id.as_i64()) {
                non_changing_plan_ids.insert(id);
            }
        }
    }

    let mut non_changing: DistributionPart = (HashMap::new(), 0.0);
    let mut changing: DistributionPart = (HashMap::new(), 0.0);
    for (key, value) in &old_distribution {
        if let Some(remaining) = remaining_key(recs, key, &non_changing_plan_ids, true).await? {
            let value = value.to_f64().unwrap_or(0.0);
            *non_changing.0.entry(remaining).or_insert(0.0) += value;
            non_changing.1 += value;
        }
    }
    for (key, value) in new_distribution.iter() {
        if let Some(remaining) = remaining_key(recs, key, &non_changing_plan_ids, false).await? {
            let value = value.to_f64().unwrap_or(0.0);
            *changing.0.entry(remaining).or_insert(0.0) += value;
            changing.1 += value;
        }
    }
    Ok((non_changing, changing))
}

/// The sorted ids of the accounts of ``key`` kept (``in_plans``) or dropped
/// (`!in_plans`) depending on whether their root plan is among the
/// non-changing plans (analytic_mixin.py:269-287). `None` when empty (the
/// Python `if remaining_key:`).
async fn remaining_key(
    recs: &Records,
    key: &str,
    non_changing_plan_ids: &HashSet<i64>,
    in_plans: bool,
) -> OdooResult<Option<Vec<i64>>> {
    let ids: Vec<Id> = key
        .split(',')
        .filter_map(|aid| aid.trim().parse::<i64>().ok())
        .map(Id::Db)
        .collect();
    let accounts = recs.model("account.analytic.account").browse(ids).exists().await?;
    let mut remaining: Vec<i64> = Vec::new();
    for account in accounts.iter() {
        let root = account.recs("plan_id").await?.recs("root_id").await?;
        let root_id = root.ids().first().and_then(|id| id.as_i64());
        let is_non_changing = root_id.map(|id| non_changing_plan_ids.contains(&id)).unwrap_or(false);
        if is_non_changing == in_plans {
            if let Some(id) = account.ids().first().and_then(|id| id.as_i64()) {
                remaining.push(id);
            }
        }
    }
    remaining.sort();
    if remaining.is_empty() {
        Ok(None)
    } else {
        Ok(Some(remaining))
    }
}

method! {
    /// `_merge_distribution(old_distribution, new_distribution)`
    /// (analytic_mixin.py:292): merge two distributions, keeping the
    /// percentages of the plans that don't change.
    async fn _merge_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let old_distribution: Object = p.get("old_distribution", Object::new())?;
        let new_distribution: Object = p.get("new_distribution", Object::new())?;
        p.done()?;
        let merged = merge_distribution(recs, old_distribution, &new_distribution).await?;
        Ok(Ret::Value(Value::Object(merged)))
    }
}

// ---------------------------------------------------------------------------
// Tests: the distribution helpers, the sanitize/merge math, the constraint.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::shared::fixture;

    fn value_of(ret: Ret) -> Value {
        match ret {
            Ret::Value(value) => value,
            _ => panic!("expected a value, got {ret:?}"),
        }
    }

    #[test]
    fn test_meta_and_fields_match_the_python_class() {
        let meta = AnalyticMixin.meta();
        assert_eq!(meta.name.as_deref(), Some("analytic.mixin"));
        assert!(meta.abstract_);
        assert_eq!(meta.description.as_deref(), Some("Analytic Mixin"));
        let fields = AnalyticMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["analytic_distribution", "analytic_precision", "distribution_analytic_account_ids"]
        );
        let distribution = &fields[0];
        assert_eq!(distribution.ty, odoo_orm::fields::FieldType::Json);
        assert_eq!(distribution.string.as_deref(), Some("Analytic Distribution"));
        assert_eq!(distribution.store, Some(true));
        assert_eq!(distribution.copy, Some(true));
        assert_eq!(distribution.readonly, Some(false));
        assert_eq!(
            distribution.search.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name),
            Some("_search_analytic_distribution")
        );
        // analytic_precision: store=False, the decimal precision default
        assert_eq!(fields[1].store, Some(false));
        assert!(fields[1].default.is_some());
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let names: Vec<&str> = AnalyticMixin.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "init",
                "_query_analytic_accounts",
                "_get_analytic_account_ids_from_distributions",
                "_compute_distribution_analytic_account_ids",
                "_search_distribution_analytic_account_ids",
                "_compute_analytic_distribution",
                "_search_analytic_distribution",
                "_check_analytic_distribution",
                "_read_group_groupby",
                "_read_group_select",
                "_get_count_id",
                "filtered_domain",
                "write",
                "_clean_stale_analytic_distributions",
                "create",
                "_validate_distribution",
                "_sanitize_values",
                "_modifiying_distribution_values",
                "_merge_distribution",
            ]
        );
        let methods = AnalyticMixin.methods();
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        // @api.model
        assert!(flags_of("_get_analytic_account_ids_from_distributions").model);
        // @api.model_create_multi
        assert!(flags_of("create").model && flags_of("create").create_multi);
        // @api.constrains('analytic_distribution')
        assert_eq!(flags_of("_check_analytic_distribution").constrains, vec!["analytic_distribution"]);
        // @api.depends('analytic_distribution')
        assert_eq!(flags_of("_compute_distribution_analytic_account_ids").depends, vec!["analytic_distribution"]);
    }

    #[tokio::test]
    async fn test_get_analytic_account_ids_from_distributions() {
        // analytic_mixin.py:50: a set of the int() of every id of the keys.
        let mixin = fixture::recs("analytic.mixin");
        let ret = mixin
            .call("_get_analytic_account_ids_from_distributions", &[Value::Object(vals! {"1,2": 100.0})], &Object::new())
            .await
            .unwrap();
        // Python returns a set; the port returns it sorted
        assert_eq!(value_of(ret), v!([1, 2]));
        let ret = mixin
            .call(
                "_get_analytic_account_ids_from_distributions",
                &[v!([Value::Object(vals! {"3": 50.0}), Value::Object(vals! {"1": 50.0})])],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(value_of(ret), v!([1, 3]));
        let ret = mixin
            .call("_get_analytic_account_ids_from_distributions", &[v!({})], &Object::new())
            .await
            .unwrap();
        assert_eq!(value_of(ret), v!([]));
    }

    #[test]
    fn test_sanitize_values_rounds_the_percentages() {
        // analytic_mixin.py:246: float_round of every percentage, __update__ kept.
        let mut vals = vals! {
            "analytic_distribution": vals! {"1,2": 33.33333333, "__update__": v!(["account_id"])},
            "name": "x",
        };
        sanitize_values(&mut vals, 2).unwrap();
        let object = vals.get("analytic_distribution").unwrap().as_object().unwrap();
        assert_eq!(object.get("1,2").and_then(Value::to_f64), Some(33.33));
        assert_eq!(
            object.get("__update__"),
            Some(&v!(["account_id"])),
            "the __update__ value is kept as it is"
        );
        assert_eq!(vals.get("name"), Some(&v!("x")), "the other values are kept");

        // a falsy distribution is kept as it is (the Python `and` chain)
        let mut vals = vals! {"analytic_distribution": v!(false)};
        sanitize_values(&mut vals, 2).unwrap();
        assert_eq!(vals.get("analytic_distribution"), Some(&v!(false)));
    }

    #[tokio::test]
    async fn test_merge_distribution_updates_everything_without_update_key() {
        // analytic_mixin.py:293: no __update__ in the new distribution means
        // "update everything": the new distribution is returned as it is.
        let mixin = fixture::recs("analytic.mixin");
        let ret = mixin
            .call("_merge_distribution", &[Value::Object(vals! {"1": 100.0}), Value::Object(vals! {"2": 100.0})], &Object::new())
            .await
            .unwrap();
        assert_eq!(value_of(ret), Value::Object(vals! {"2": 100.0}));
    }

    #[tokio::test]
    #[ignore = "needs the ORM search path (query.rs:847 todo), see test_search_auto_account"]
    async fn test_merge_distribution_with_empty_plans_yields_empty() {
        // With the `__update__` key and no plan in the fixture database,
        // every account drops out of the merge (its root plan is unknown).
        let mixin = fixture::recs("analytic.mixin");
        let ret = mixin
            .call(
                "_merge_distribution",
                &[
                    Value::Object(vals! {"1": 100.0}),
                    Value::Object(vals! {"2": 100.0, "__update__": v!(["account_id"])}),
                ],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(value_of(ret), v!({}));
    }

    #[tokio::test]
    async fn test_check_analytic_distribution_constraint() {
        // analytic_mixin.py:127: the keys are comma-separated digit ids.
        let mixin = fixture::env().model("analytic.mixin");
        let record = mixin.browse(vec![Id::Db(1)]);
        record
            .update_cache(vals! {"analytic_distribution": vals! {"1,2": 100.0}}, false)
            .await
            .unwrap();
        record.call("_check_analytic_distribution", &[], &Object::new()).await.unwrap();

        record
            .update_cache(vals! {"analytic_distribution": vals! {"1,x": 100.0}}, false)
            .await
            .unwrap();
        let err = record.call("_check_analytic_distribution", &[], &Object::new()).await.unwrap_err();
        assert!(
            matches!(err, OdooError::ValidationError(ref message) if message.contains("Wrong analytic distribution format")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn test_registered_sanitize_values_form() {
        let mixin = fixture::recs("analytic.mixin");
        let ret = mixin
            .call(
                "_sanitize_values",
                &[],
                &vals! {"vals": Value::Object(vals! {"analytic_distribution": vals! {"1": 10.555}}), "decimal_precision": 2},
            )
            .await
            .unwrap();
        let vals = value_of(ret);
        assert_eq!(
            vals.get("analytic_distribution").and_then(|d| d.get("1")).and_then(Value::to_f64),
            Some(10.56)
        );
    }
}

/// The body of `_merge_distribution` (analytic_mixin.py:292), the shape the
/// Rust callers use.
pub(super) async fn merge_distribution(
    recs: &Records,
    old_distribution: Object,
    new_distribution: &Object,
) -> OdooResult<Object> {
    // update everything by default
    if !new_distribution.contains_key("__update__") {
        return Ok(new_distribution.clone());
    }
    let mut new_distribution = new_distribution.clone();
    let (non_changing, changing) = modifying_distribution_values(recs, old_distribution, &mut new_distribution).await?;
    let (non_changing_values, non_changing_amount) = non_changing;
    let (changing_values, changing_amount) = changing;

    let (ratio, additional_vals): (f64, Vec<(String, f64)>) = if non_changing_amount > changing_amount {
            let ratio = changing_amount / non_changing_amount;
            let additional = non_changing_values
                .iter()
                .filter(|(key, _)| !key.is_empty())
                .map(|(key, value)| {
                    (
                        key.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(","),
                        value * (1.0 - ratio),
                    )
                })
                .collect();
            (1.0, additional)
        } else if changing_amount > non_changing_amount {
            let ratio = non_changing_amount / changing_amount;
            let additional = changing_values
                .iter()
                .filter(|(key, _)| !key.is_empty())
                .map(|(key, value)| {
                    (
                        key.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(","),
                        value * (1.0 - ratio),
                    )
                })
                .collect();
            (ratio, additional)
        } else {
            (1.0, Vec::new())
        };

    // the cross product of the kept and the changing values
    let mut merged: Vec<(String, f64)> = Vec::new();
    for (old_key, old_val) in &non_changing_values {
        for (new_key, new_val) in &changing_values {
            let key = old_key
                .iter()
                .chain(new_key.iter())
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
                .join(",");
            merged.push((key, ratio * old_val * new_val / non_changing_amount));
        }
    }
    // `| additional_vals`: the additional values override
    for (key, value) in additional_vals {
        if let Some(entry) = merged.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = value;
        } else {
            merged.push((key, value));
        }
    }
    let mut object = Object::new();
    for (key, value) in merged {
        object.insert(key, Value::from(value));
    }
    Ok(object)
}
