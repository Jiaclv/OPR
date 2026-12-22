//! Port of `odoo/orm/models.py` lines 1416-1497, 1521-1622, 2380-2393,
//! 4734-4953, 5048-5125 and 5243-5282 — the search side of `BaseModel`
//! (unit: orm-search): `search_count`, `search`, `search_fetch`,
//! `_search_display_name`, `name_search`, `_field_to_sql`, `_check_qorder`,
//! `_order_to_sql`, `_order_field_to_sql`, `_search`, `_as_query`, `exists`,
//! `lock_for_update`, `try_lock_for_update` and `search_read`.
//!
//! The module also carries the field-SQL generation the first wave left as
//! `todo!()` for this unit — [`field_sql`] (the `Field.to_sql` /
//! `property_to_sql` / `condition_to_sql` / `filter_function` free functions
//! the integrator wires into `query.rs`, `domains/condition.rs` and
//! `fields_relational/sql.rs`), and the hierarchy walks of
//! `domains.py:1874/1900` — [`child_of_domain`] / [`parent_of_domain`].

use std::collections::HashSet;

use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

use odoo_tools::misc::partition;
use odoo_tools::sql::{SqlArg, SQL};

use crate::domains::value::{CondValue, OrderedSet};
use crate::domains::{Domain, NEGATIVE_CONDITION_OPERATORS};
use crate::fields::{field_key, FieldDef, FieldType};
use crate::identifiers::Id;
use crate::method::{Method, MethodFn, Params, Ret};
use crate::query::{FieldSQL, Query, TableSQL};
use crate::records::ContextReplace;
use crate::records::Records;

#[path = "models_search/field_sql.rs"]
pub mod field_sql;

pub use field_sql::{
    base_condition_to_sql, condition_to_sql, falsy_value, field_join, field_join_only_ids,
    field_to_sql, filter_function, property_to_sql,
};

/// `regex_order` (models.py:88): one term of an order string — the field, an
/// optional property, an optional direction and NULLS placement. The Python
/// regex matches the whole order string at once (with a repetition); like
/// `models_recordset.rs`, the port matches it comma-split part by part, with
/// the trailing `(?<!,)` of the Python regex covered by rejecting the empty
/// part.
static REGEX_ORDER: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^\s*(?P<term>(?P<field>[a-z0-9_]+)(\.(?P<property>[a-z0-9_]+))?(:(?P<func>[a-z_]+))?)(\s+(?P<direction>desc|asc))?(\s+(?P<nulls>nulls[ ]first|nulls[ ]last))?\s*$")
        .expect("regex_order compiles")
});

/// The RPC shape of the `limit` parameter (models.py:4946): "In RPC, None is
/// not available; False is used instead to mean 'no limit'. True is kept for
/// backward-compatibility (treated as 1)."
pub fn rpc_limit(limit: Option<&Value>) -> Option<i64> {
    match limit? {
        Value::Bool(false) => None,
        Value::Bool(true) => Some(1),
        value => value.to_i64(),
    }
}

/// The query of a `('id', 'any!', query)` condition (models.py:4925).
fn id_any_query(domain: &Domain) -> Option<Query> {
    let condition = domain.as_condition()?;
    if condition.field_expr != "id" || condition.operator != "any!" {
        return None;
    }
    match &condition.value {
        CondValue::Query(query) => Some(query.clone()),
        _ => None,
    }
}

/// Python `table._query._order_groupby.append(sql_field)`
/// (models.py:4821/4830/4833/4858/2260).
fn push_order_groupby(table: &TableSQL, sql: SQL) -> OdooResult<()> {
    table.query().push_order_groupby(sql);
    Ok(())
}

impl Records {
    //
    // The search entry points (models.py:1416-1497, 1521-1622).
    //

    /// `search_count(domain, limit=None)` (models.py:1416): the number of
    /// records matching the domain. A high-level method; the implementation
    /// is `_search`.
    pub async fn search_count(&self, domain: &Value, limit: Option<i64>) -> OdooResult<i64> {
        let query = self.search_query(domain, 0, limit, None).await?;
        Ok(query.len().await? as i64)
    }

    /// `search(domain, offset=0, limit=None, order=None)` (models.py:1432):
    /// the records satisfying the domain. A high-level method; the
    /// implementation is `search_fetch`.
    pub async fn search(&self, domain: &Value, offset: i64, limit: Option<i64>, order: Option<&str>) -> OdooResult<Records> {
        self.search_fetch(domain, None, offset, limit, order).await
    }

    /// `search_fetch(domain, field_names=None, offset=0, limit=None,
    /// order=None)` (models.py:1452): search for the records and fetch the
    /// given fields to the cache, with a minimal number of SQL queries.
    pub async fn search_fetch(
        &self,
        domain: &Value,
        field_names: Option<&[&str]>,
        offset: i64,
        limit: Option<i64>,
        order: Option<&str>,
    ) -> OdooResult<Records> {
        // first determine a query that satisfies the domain and access rules
        let order = match order {
            Some(order) if !order.is_empty() => order.to_string(),
            _ => self.class().order().to_string(), // Python: `order or self._order`
        };
        let query = self.search_query(domain, offset, limit, Some(&order)).await?;

        if query.is_empty() {
            // optimization: don't execute the query at all
            if !self.env().su() {
                // Python: self._determine_fields_to_fetch(field_names) —
                // check access to the fields
                self._determine_fields_to_fetch(field_names, false).await?;
            }
            return Ok(self.browse(()));
        }
        let fields_to_fetch = self._determine_fields_to_fetch(field_names, false).await?;
        let fetched = self._fetch_query(&query, &fields_to_fetch).await?;
        // Python: `if not self.env.su: self.env._add_to_access_cache(fetched)`
        // — a warm-up of the read-access cache (environments.py); the port
        // keeps no such method (the same skip as `fetch`): skipping it only
        // misses the cache, never a permission.
        // force computation of fields
        for field_name in field_names.into_iter().flatten() {
            let field = self.class().get_field(field_name)?;
            if field.store != Some(true)
                && !self.env().cache().get_missing_ids(&fetched, field).await?.is_empty()
            {
                let _ = fetched.mapped(field_name).await?;
            }
        }
        Ok(fetched)
    }

    /// `self._search(domain, offset=offset, limit=limit, order=order)` of the
    /// high-level searches (models.py:1445, 1467): through the method chain
    /// when the class overrides `_search` — the override returns its `Query`
    /// as a token ([`Query::to_token`]) — and the inherent implementation
    /// otherwise.
    pub(crate) async fn search_query(
        &self,
        domain: &Value,
        offset: i64,
        limit: Option<i64>,
        order: Option<&str>,
    ) -> OdooResult<Query> {
        let overridden = self.class().method_chain("_search").is_some_and(|chain| {
            chain.0.iter().any(|method| !std::ptr::fn_addr_eq(method.func, _search as MethodFn))
        });
        if !overridden {
            return self._search(&Domain::new(domain)?, offset, limit, order, true, false).await;
        }
        let mut kwargs = Object::new();
        kwargs.insert("domain".to_string(), domain.clone());
        kwargs.insert("offset".to_string(), Value::Int(offset));
        kwargs.insert("limit".to_string(), limit.map_or(Value::Null, Value::Int));
        kwargs.insert("order".to_string(), order.map_or(Value::Null, |order| Value::from(order)));
        match self.call("_search", &[], &kwargs).await? {
            Ret::Value(value) => Query::from_token(&value).ok_or_else(|| {
                OdooError::internal(format!(
                    "{}._search did not return its query as a token (Query::to_token)",
                    self.model_name()
                ))
            }),
            _ => Err(OdooError::internal(format!("{}._search did not return a query", self.model_name()))),
        }
    }

    /// `_search_display_name(operator, value)` (models.py:1521): a domain
    /// matching the records whose display name matches the given pattern.
    /// Searches `_rec_names_search` or `_rec_name`.
    pub async fn _search_display_name(&self, operator: &str, value: &Value) -> OdooResult<Domain> {
        // Python: `self._rec_names_search or ([self._rec_name] if self._rec_name else [])`
        let mut search_fnames: Vec<String> = self.class().rec_names_search().to_vec();
        if search_fnames.is_empty() {
            if let Some(rec_name) = self.class().rec_name() {
                search_fnames.push(rec_name.to_string());
            }
        }
        if search_fnames.is_empty() {
            log::warn!(
                "Cannot search on display_name, no _rec_name or _rec_names_search defined on {}",
                self.model_name()
            );
            // do not restrain anything
            return Ok(Domain::true_());
        }
        if operator.ends_with("like") && !value.is_truthy() && !operator.contains('=') {
            // optimize out the default criterion of ``like ''`` that matches
            // everything; return all when operator is positive
            return Ok(if NEGATIVE_CONDITION_OPERATORS.contains_key(operator) {
                Domain::false_()
            } else {
                Domain::true_()
            });
        }
        let aggregate = if NEGATIVE_CONDITION_OPERATORS.contains_key(operator) {
            Domain::and_all
        } else {
            Domain::or_all
        };
        let mut domains = Vec::new();
        for field_name in &search_fnames {
            // field_name may be a sequence of field names (partner_id.name):
            // retrieve the last field in the sequence
            let mut model: Option<Records> = Some(self.clone());
            let mut field: Option<FieldDef> = None;
            for fname in field_name.split('.') {
                let Some(current) = model else {
                    return Err(OdooError::internal(format!(
                        "Traversing non-relational field in {0}._rec_names_search or {0}._rec_name",
                        self.model_name()
                    )));
                };
                let f = current.class().get_field(fname)?;
                let comodel_name = if f.ty.is_relational() { f.comodel().map(str::to_string) } else { None };
                model = match comodel_name {
                    Some(name) => self.env().try_model(&name).ok(),
                    None => None,
                };
                field = Some(f.clone());
            }
            let field = field.expect("at least one part of the path");
            // depending on the operator, we may need to cast the value to the
            // type of the field
            if field.ty.is_relational() {
                // relational fields will search on the display_name
                domains.push(Domain::leaf(
                    &Value::from(format!("{field_name}.display_name")),
                    &Value::from(operator),
                    value,
                )?);
            } else if operator.ends_with("like") {
                domains.push(Domain::leaf(&Value::from(field_name.as_str()), &Value::from(operator), value)?);
            } else if crate::utils::is_collection(value) {
                let mut typed_value = Vec::new();
                for v in value.as_slice().unwrap_or_default() {
                    // Python: contextlib.suppress(ValueError, TypeError)
                    if let Ok(converted) = field.convert_to_write(v, self).await {
                        typed_value.push(converted);
                    }
                }
                domains.push(Domain::leaf(
                    &Value::from(field_name.as_str()),
                    &Value::from(operator),
                    &Value::from_vec(typed_value),
                )?);
            } else {
                // Python: contextlib.suppress(ValueError)
                if let Ok(typed_value) = field.convert_to_write(value, self).await {
                    domains.push(Domain::leaf(
                        &Value::from(field_name.as_str()),
                        &Value::from(operator),
                        &typed_value,
                    )?);
                }
                continue;
            }
            // ignore that case if the value doesn't match the field type
            // (Python: contextlib.suppress(ValueError, TypeError))
            if let Ok(typed_value) = field.convert_to_write(value, self).await {
                domains.push(Domain::leaf(
                    &Value::from(field_name.as_str()),
                    &Value::from(operator),
                    &typed_value,
                )?);
            }
        }
        Ok(aggregate(domains))
    }

    /// `name_search(name='', domain=None, operator='ilike', limit=100)`
    /// (models.py:1593): search for the records whose display name matches
    /// the pattern, as `(id, display_name)` pairs.
    pub async fn name_search(
        &self,
        name: &str,
        domain: Option<&Value>,
        operator: &str,
        limit: i64,
    ) -> OdooResult<Vec<(Value, Value)>> {
        let rest = match domain {
            // Python: `Domain(domain or Domain.TRUE)`
            Some(domain) if domain.is_truthy() => Domain::new(domain)?,
            _ => Domain::true_(),
        };
        let full = Domain::leaf(&v!("display_name"), &Value::from(operator), &Value::from(name))?.and_(rest);
        let domain_value = Value::from_vec(full.iter_legacy());
        let records = self
            .search_fetch(&domain_value, Some(&["display_name"]), 0, Some(limit), None)
            .await?;
        let records = records.sudo(true);
        let mut pairs = Vec::with_capacity(records.len());
        for record in records.iter() {
            pairs.push((record.id()?.to_value(), record.get("display_name").await?));
        }
        Ok(pairs)
    }

    //
    // The order machinery (models.py:4734-4860).
    //

    /// `_check_qorder(word)` (models.py:4734): validate an order string.
    /// The port matches the order part by part (see [`REGEX_ORDER`]).
    pub fn _check_qorder(&self, word: &str) -> OdooResult<()> {
        for part in word.split(',') {
            if part.is_empty() || !REGEX_ORDER.is_match(part) {
                return Err(OdooError::user(format!(
                    "Invalid \"order\" specified ({}). A valid \"order\" specification is a comma-separated \
                     list of valid field names (optionally followed by asc/desc for the direction)",
                    word,
                )));
            }
        }
        Ok(())
    }

    /// `_order_to_sql(table, order, reverse=False)` (models.py:4743): the
    /// ORDER BY clause, without the ORDER BY keyword. The fields of the
    /// order are checked for read access.
    pub async fn _order_to_sql(&self, table: &TableSQL, order: &str, reverse: bool) -> OdooResult<SQL> {
        let order = if order.is_empty() { self.class().order().to_string() } else { order.to_string() };
        if order.is_empty() {
            return SQL::new("");
        }
        self._check_qorder(&order)?;

        let mut terms = Vec::new();
        for order_part in order.split(',') {
            let Some(match_) = REGEX_ORDER.captures(order_part) else {
                // Python: assert order_match is not None
                return Err(OdooError::internal("No match found"));
            };
            let field_name = match_.name("field").expect("regex_order has a field group").as_str().to_string();
            let mut direction = match_.name("direction").map(|m| m.as_str().to_uppercase()).unwrap_or_default();
            let mut nulls = match_.name("nulls").map(|m| m.as_str().to_uppercase()).unwrap_or_default();
            if reverse {
                direction = if direction == "DESC" { "ASC".to_string() } else { "DESC".to_string() };
                if !nulls.is_empty() {
                    nulls = if nulls == "NULLS FIRST" { "NULLS LAST".to_string() } else { "NULLS FIRST".to_string() };
                }
            }

            let sql_direction = match direction.as_str() {
                "ASC" => SQL::new("ASC")?,
                "DESC" => SQL::new("DESC")?,
                _ => SQL::new("")?,
            };
            let sql_nulls = match nulls.as_str() {
                "NULLS FIRST" => SQL::new("NULLS FIRST")?,
                "NULLS LAST" => SQL::new("NULLS LAST")?,
                _ => SQL::new("")?,
            };

            let mut field_expr = field_name.clone();
            if let Some(property) = match_.name("property") {
                // field_name is an expression
                field_expr = format!("{field_name}.{}", property.as_str());
            }
            let term = self._order_field_to_sql(table, &field_expr, sql_direction, sql_nulls).await?;
            if term.is_truthy() {
                terms.push(term);
            }
        }

        SQL::new(", ")?.join(terms.into_iter().map(SqlArg::Sql))
    }

    /// `_order_field_to_sql(table, field_expr, direction, nulls)`
    /// (models.py:4786): the ordering by one field of the order string. The
    /// field is checked for read access.
    pub async fn _order_field_to_sql(
        &self,
        table: &TableSQL,
        field_expr: &str,
        direction: SQL,
        nulls: SQL,
    ) -> OdooResult<SQL> {
        // field_name is an expression
        let Some((fname, property_name)) = crate::utils::parse_field_expr(field_expr) else {
            return Err(OdooError::internal(format!("Invalid field expression {field_expr:?}")));
        };
        let Some(field) = self.class().field(&fname) else {
            return Err(OdooError::internal(format!(
                "Invalid field {fname:?} on model {:?}",
                self.model_name()
            )));
        };

        if field.ty == FieldType::Many2one {
            // Python: seen = self.env.context.get('__m2o_order_seen', ()) — a
            // frozenset of field objects; the port keys it by "model.field"
            // names, like `models_recordset.rs` does for its sort.
            let seen: Vec<String> = self
                .env()
                .context()
                .get("__m2o_order_seen")
                .and_then(Value::as_slice)
                .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let seen_key = format!("{}.{}", self.model_name(), fname);
            if seen.contains(&seen_key) {
                return SQL::new("");
            }
            let mut seen = seen;
            seen.push(seen_key);
            let self_m2o = self.with_context(vals! {"__m2o_order_seen": Value::from_vec(seen)});

            // figure out the applicable order_by for the m2o
            // special case: ordering by "x_id.id" doesn't recurse on x_id's comodel
            let comodel = self_m2o.model(field.comodel().unwrap_or_default());
            let sql_field = field_to_sql(field, table).await?;
            let coorder: String = match property_name.as_deref() {
                Some("id") => "id".to_string(),
                Some(_) => {
                    return Err(OdooError::internal(format!(
                        "Cannot order by comodel fields in {field_expr:?}"
                    )))
                }
                None => comodel.class().order().to_string(),
            };

            if coorder == "id" {
                push_order_groupby(table, sql_field.clone())?;
                return SQL::format("%s %s %s", [SqlArg::Sql(sql_field), SqlArg::Sql(direction), SqlArg::Sql(nulls)]);
            }

            // instead of ordering by the field's raw value, use the comodel's
            // order on many2one values
            let mut terms: Vec<SQL> = Vec::new();
            let nulls_code = nulls.sql_tuple().0;
            // The null-ordering expression must be grouped too.
            if nulls_code == "NULLS FIRST" {
                push_order_groupby(table, sql_field.clone())?;
                terms.push(SQL::format("%s IS NOT NULL", [SqlArg::Sql(sql_field)])?);
            } else if nulls_code == "NULLS LAST" {
                push_order_groupby(table, sql_field.clone())?;
                terms.push(SQL::format("%s IS NULL", [SqlArg::Sql(sql_field)])?);
            }

            // LEFT JOIN the comodel table, in order to include NULL values,
            // too. Run as sudo because we can order by inaccessible models as
            // we can only order by the default order or the id.
            let cotable = field_join(field, &table.with_model(self_m2o.sudo(true)), "LEFT JOIN").await?;

            // delegate the order to the comodel
            let reverse = direction.sql_tuple().0 == "DESC";
            let term = Box::pin(comodel._order_to_sql(&cotable, &coorder, reverse)).await?;
            if term.is_truthy() {
                terms.push(term);
            }
            return SQL::new(", ")?.join(terms.into_iter().map(SqlArg::Sql));
        }

        let sql_field = field_to_sql(field, table).await?;

        let mut sql_field = sql_field;
        if let Some(property_name) = &property_name {
            let field_sql = FieldSQL::new(table.clone(), field, sql_field.clone());
            sql_field = property_to_sql(field, &field_sql, property_name).await?;
        }
        if field.ty == FieldType::Boolean
            && !self
                .env()
                .registry()
                .not_null_fields
                .contains(&field_key(&field.model_name, &field.name))
        {
            sql_field = SQL::format("COALESCE(%s, FALSE)", [SqlArg::Sql(sql_field)])?;
        } else if field.ty == FieldType::Selection
            && !matches!(
                &field.args,
                crate::fields::FieldArgs::Selection { order_by_key: Some(true), .. }
            )
        {
            let sql_keys: Vec<Value> = crate::fields_selection::selection_get_values(field, self)
                .await?
                .into_iter()
                .map(Value::from)
                .collect();
            sql_field = SQL::format(
                "array_position(%s::text[], %s::text)",
                [SqlArg::Value(Value::from_vec(sql_keys)), SqlArg::Sql(sql_field)],
            )?;
        }

        push_order_groupby(table, sql_field.clone())?;

        SQL::format("%s %s %s", [SqlArg::Sql(sql_field), SqlArg::Sql(direction), SqlArg::Sql(nulls)])
    }

    //
    // `_search` / `_as_query` (models.py:4863-4963).
    //

    /// `_search(domain, offset=0, limit=None, order=None, *, active_test=True,
    /// bypass_access=False)` (models.py:4863): the private implementation of
    /// `search()`. Returns a `Query` that represents the matching records.
    pub async fn _search(
        &self,
        domain: &Domain,
        offset: i64,
        limit: Option<i64>,
        order: Option<&str>,
        active_test: bool,
        bypass_access: bool,
    ) -> OdooResult<Query> {
        let sec_domain = if self.env().su() || bypass_access {
            Domain::true_()
        } else {
            // Python: sec_domain = self._access_domain('read')
            let sec_domain = self.access_domain("read").await?;
            if sec_domain.is_false() {
                self.browse(()).check_access("read").await?;
                Domain::false_()
            } else {
                sec_domain
            }
        };
        let mut domain = domain.clone();
        // inactive records unless they were explicitly asked for
        if let Some(active_name) = self.class().active_name() {
            let active_test_enabled = self
                .env()
                .context()
                .get("active_test")
                .map_or(true, Value::is_truthy);
            if active_test
                && active_test_enabled
                && !domain.iter_conditions().iter().any(|cond| cond.field_expr == active_name)
            {
                // try to create the domain close to what it will look like
                // after optimization to avoid reoptimizing it
                domain = Domain::condition(active_name, "in", CondValue::Set(OrderedSet::new([Value::Bool(true)])))
                    .and_(domain);
            }
        }

        // build the query
        let domain = domain.optimize_full(self, None).await?;
        if domain.is_false() {
            return self.browse(())._as_query(true);
        }
        let query = Query::new(Some(self), None, None)?;
        if !domain.is_true() {
            query.add_where(domain.to_sql(&query.table()).await?)?;
        }

        // security access domain
        if !sec_domain.is_true() {
            let self_sudo = self.sudo(true).with_context(vals! {"active_test": false});
            let sec_domain = sec_domain.optimize_full(&self_sudo, Some(domain.clone())).await?;
            if sec_domain.is_false() {
                return self.browse(())._as_query(true);
            }
            // Python: `sec_domain.is_condition('id', 'any!', Query) and
            // (ids := sec_domain.value._ids) is not None` — only memoized
            // queries take the branch; the port runs `get_result_ids()` on it
            // (one query executed instead of a subselect, same results — see
            // the status file).
            if let Some(access_query) = id_any_query(&sec_domain) {
                // optimization: browse ids and filter using the domain
                let ids = access_query.get_result_ids().await?;
                let mut records = self.browse(ids);
                // Python: self.env._add_to_access_cache(records) — the access
                // cache warm-up (environments.py) belongs to unit orm-access;
                // skipping it only misses the cache.
                records = records.filtered_domain(&domain).await?;
                if let Some(order) = order {
                    records = records.with_prefetch(None).sorted(Some(order), false).await?;
                }
                if offset != 0 {
                    records = records.slice(offset as usize, None);
                }
                if let Some(limit) = limit {
                    records = records.slice(0, Some(limit as usize));
                }
                return records._as_query(order.is_some());
            }
            if !sec_domain.is_true() {
                query.add_where(sec_domain.to_sql(&query.table().with_model(self_sudo)).await?)?;
            }
        }

        // add order and limits
        if let Some(order) = order {
            let sql = self._order_to_sql(&query.table(), order, false).await?;
            query.set_order(Some(sql));
        }

        // In RPC, None is not available; False is used instead to mean "no
        // limit" (see `rpc_limit`, applied by the `search` wrappers).
        if let Some(limit) = limit {
            query.set_limit(Some(limit));
        }
        query.set_offset(Some(offset));

        Ok(query)
    }

    /// `_as_query(ordered=True)` (models.py:4955): a `Query` corresponding to
    /// the recordset `self`, with a known result.
    pub fn _as_query(&self, ordered: bool) -> OdooResult<Query> {
        let query = Query::new(Some(self), None, None)?;
        let ids = self
            .ids()
            .iter()
            .map(|id| {
                id.as_i64()
                    .ok_or_else(|| OdooError::internal(format!("_as_query() on a recordset with new ids: {self}")))
            })
            .collect::<OdooResult<Vec<i64>>>()?;
        query.set_result_ids(ids, ordered)?;
        Ok(query)
    }

    //
    // `exists` and the row locks (models.py:5048-5125).
    //

    /// `exists()` (models.py:5048): the subset of records in ``self`` that
    /// exist. New records are returned as existing.
    pub async fn exists(&self) -> OdooResult<Records> {
        // Python: new_ids, ids = partition(lambda i: isinstance(i, NewId), self._ids)
        let (new_ids, ids) = partition(Id::is_new, self.ids().to_vec());
        if ids.is_empty() {
            return Ok(self.clone());
        }
        let query = Query::new(Some(self), None, None)?;
        let db_ids: Vec<Value> = ids.iter().filter_map(Id::as_i64).map(Value::Int).collect();
        query.add_where(SQL::format(
            "%s IN %s",
            [
                SqlArg::Sql(SQL::identifier_sub(&self.class().table(), "id")?),
                SqlArg::Value(Value::Tuple(db_ids)),
            ],
        )?)?;
        let rows = self.env().execute_query(&query.select(&[])?).await?;
        let mut valid_ids: HashSet<Id> = rows
            .iter()
            .filter_map(|row| row.first())
            .filter_map(Value::as_i64)
            .map(Id::Db)
            .collect();
        valid_ids.extend(new_ids);
        let kept: Vec<Id> = self.ids().iter().filter(|id| valid_ids.contains(id)).cloned().collect();
        Ok(self.browse(kept))
    }

    /// `lock_for_update(*, allow_referencing=False)` (models.py:5067): grab
    /// an exclusive write-lock to the rows with the given ids. Raises a
    /// `LockError` when some records could not be locked.
    pub async fn lock_for_update(&self, allow_referencing: bool) -> OdooResult<()> {
        let mut ids: Vec<i64> = self.ids().iter().filter(|id| id.is_truthy()).filter_map(Id::as_i64).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(());
        }
        let query = Query::new(Some(self), None, None)?;
        query.add_where(SQL::format(
            "%s IN %s",
            [
                SqlArg::Sql(SQL::identifier_sub(&self.class().table(), "id")?),
                SqlArg::Value(Value::Tuple(ids.iter().map(|id| Value::Int(*id)).collect())),
            ],
        )?)?;
        // Use SKIP LOCKED instead of NOWAIT because the later aborts the
        // transaction and we do not want to use SAVEPOINTS.
        let lock_sql = if allow_referencing {
            SQL::new("FOR NO KEY UPDATE SKIP LOCKED")?
        } else {
            SQL::new("FOR UPDATE SKIP LOCKED")?
        };
        let sql = SQL::format("%s %s", [SqlArg::Sql(query.select(&[])?), SqlArg::Sql(lock_sql)])?;
        let rows = self.env().execute_query(&sql).await?;
        if rows.len() != ids.len() {
            return Err(OdooError::lock("Cannot grab a lock on records"));
        }
        Ok(())
    }

    /// `try_lock_for_update(*, allow_referencing=False, limit=None)`
    /// (models.py:5095): grab an exclusive write-lock on some rows with the
    /// given ids; skip locked records and browse the records that could be
    /// locked.
    pub async fn try_lock_for_update(&self, allow_referencing: bool, limit: Option<i64>) -> OdooResult<Records> {
        // Python: new_ids, ids = partition(lambda i: isinstance(i, NewId), self._ids)
        let (new_ids, ids) = partition(Id::is_new, self.ids().to_vec());
        let query = match limit {
            Some(limit) => {
                if new_ids.len() as i64 >= limit {
                    return Ok(self.browse(new_ids[..limit as usize].to_vec()));
                }
                // keep the order of ids when trying to lock
                let query = self.browse(ids.clone())._as_query(true)?;
                query.set_limit(Some(limit - new_ids.len() as i64));
                query
            }
            None => {
                let query = Query::new(Some(self), None, None)?;
                let db_ids: Vec<Value> = ids.iter().filter_map(Id::as_i64).map(Value::Int).collect();
                query.add_where(SQL::format(
                    "%s IN %s",
                    [
                        SqlArg::Sql(SQL::identifier_sub(&self.class().table(), "id")?),
                        SqlArg::Value(Value::Tuple(db_ids)),
                    ],
                )?)?;
                query
            }
        };
        if ids.is_empty() {
            return Ok(self.clone());
        }
        let lock_sql = if allow_referencing {
            SQL::new("FOR NO KEY UPDATE SKIP LOCKED")?
        } else {
            SQL::new("FOR UPDATE SKIP LOCKED")?
        };
        let sql = SQL::format("%s %s", [SqlArg::Sql(query.select(&[])?), SqlArg::Sql(lock_sql)])?;
        let rows = self.env().execute_query(&sql).await?;
        let mut valid_ids: HashSet<Id> = rows
            .iter()
            .filter_map(|row| row.first())
            .filter_map(Value::as_i64)
            .map(Id::Db)
            .collect();
        valid_ids.extend(new_ids);
        let kept: Vec<Id> = self.ids().iter().filter(|id| valid_ids.contains(id)).cloned().collect();
        Ok(self.browse(kept))
    }

    //
    // `_field_to_sql` (models.py:2380) and `search_read` (models.py:5243).
    //

    /// `_field_to_sql(alias, field_expr, query=None)` (models.py:2380): an
    /// SQL object that represents the value of the field from the given
    /// table alias, in the context of the given query. Also checks that the
    /// field is accessible for reading.
    pub async fn _field_to_sql(&self, alias: &str, field_expr: &str, query: Option<&Query>) -> OdooResult<SQL> {
        let Some((fname, property_name)) = crate::utils::parse_field_expr(field_expr) else {
            return Err(OdooError::internal(format!("Invalid field expression {field_expr:?}")));
        };
        let query = match query {
            Some(query) => query.clone(),
            None => Query::new(Some(self), None, None)?,
        };
        let table = TableSQL::new(alias.to_string(), Some(self.clone()), query);
        let Some(field) = self.class().field(&fname) else {
            // Python: TableSQL.__getitem__ raises for an unknown field
            return Err(OdooError::internal(format!(
                "Invalid field {fname:?} on model {:?}",
                self.model_name()
            )));
        };
        let mut sql = field_to_sql(field, &table).await?;
        if let Some(property_name) = &property_name {
            let field_sql = FieldSQL::new(table.clone(), field, sql);
            sql = property_to_sql(field, &field_sql, property_name).await?;
        }
        Ok(sql)
    }

    /// `search_read(domain=None, fields=None, offset=0, limit=None,
    /// order=None, **read_kwargs)` (models.py:5243): a `search_fetch`
    /// followed by a `_read_format`.
    pub async fn search_read(
        &self,
        domain: Option<&Value>,
        fields: Option<Vec<String>>,
        offset: i64,
        limit: Option<i64>,
        order: Option<&str>,
        read_kwargs: Object,
    ) -> OdooResult<Value> {
        let fields = match fields {
            Some(fields) if !fields.is_empty() => fields,
            _ => {
                // Python: fields = list(self.fields_get(attributes=())) — the
                // field descriptions (unit orm-read); the keys are the names.
                let ret = self.call("fields_get", &[], &vals! {"attributes": v!([])}).await?;
                let Ret::Value(value) = ret else {
                    return Err(OdooError::internal("fields_get did not return a value"));
                };
                value
                    .as_object()
                    .map(|fields| fields.keys().cloned().collect())
                    .ok_or_else(|| OdooError::internal("fields_get did not return a dict"))?
            }
        };
        let empty_domain = v!([]);
        let names = fields.iter().map(String::as_str).collect::<Vec<_>>();
        let records = self
            .search_fetch(
                domain.filter(|domain| domain.is_truthy()).unwrap_or(&empty_domain),
                Some(&names),
                offset,
                limit,
                order,
            )
            .await?;

        // Method _read_format() ignores 'active_test', but it would forward
        // it to any downstream search call, and this is not the desired
        // behavior. The flag was presumably only meant for the main search().
        let records = if self.env().context().contains_key("active_test") {
            let mut context = self.env().context().clone();
            context.shift_remove("active_test");
            records.with_context(ContextReplace(context))
        } else {
            records
        };

        // Python: records._read_format(fnames=fields, **read_kwargs)
        let mut kwargs = read_kwargs;
        kwargs.insert(
            "fnames".to_string(),
            Value::from_vec(fields.iter().map(|fname| Value::from(fname.as_str())).collect::<Vec<_>>()),
        );
        let ret = records.call("_read_format", &[], &kwargs).await?;
        match ret {
            Ret::Value(value) => Ok(value),
            Ret::None => Err(OdooError::internal("_read_format did not return a value")),
            Ret::Records(_) => Err(OdooError::internal("_read_format did not return a value")),
        }
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `search_count(domain, limit=None)` (models.py:1416).
    pub async fn search_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let limit: Option<Value> = p.opt("limit")?;
        p.done()?;
        let count = recs.search_count(&domain, rpc_limit(limit.as_ref())).await?;
        Ok(Ret::Value(Value::Int(count)))
    }

    /// `search(domain, offset=0, limit=None, order=None)` (models.py:1432).
    pub async fn search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        let records = recs
            .search(&domain, offset, rpc_limit(limit.as_ref()), order.as_deref())
            .await?;
        Ok(Ret::Records(records))
    }

    /// `search_fetch(domain, field_names=None, offset=0, limit=None,
    /// order=None)` (models.py:1452).
    pub async fn search_fetch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let field_names: Option<Vec<String>> = p.opt("field_names")?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        let names = field_names.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        let records = recs
            .search_fetch(
                &domain,
                names.as_deref(),
                offset,
                rpc_limit(limit.as_ref()),
                order.as_deref(),
            )
            .await?;
        Ok(Ret::Records(records))
    }

    /// `_search_display_name(operator, value)` (models.py:1521): the domain,
    /// in its legacy list form (the shape a search method returns).
    pub async fn _search_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", "ilike".to_string())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let domain = recs._search_display_name(&operator, &value).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }

    /// `name_search(name='', domain=None, operator='ilike', limit=100)`
    /// (models.py:1593): the `(id, display_name)` pairs.
    pub async fn name_search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let domain: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        let limit: i64 = p.get("limit", 100)?;
        p.done()?;
        let pairs = recs.name_search(&name, domain.as_ref(), &operator, limit).await?;
        let rows = pairs
            .into_iter()
            .map(|(id, display_name)| Value::from_vec([id, display_name]))
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }

    /// `_search(domain, offset=0, limit=None, order=None, active_test=True,
    /// bypass_access=False)` (models.py:4863): the built `Query`, as a token
    /// (the caller takes it back with `Query::from_token`).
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
        let query = recs
            ._search(
                &Domain::new(&domain)?,
                offset,
                rpc_limit(limit.as_ref()),
                order.as_deref(),
                active_test,
                bypass_access,
            )
            .await?;
        Ok(Ret::Value(query.to_token()))
    }

    /// `search_read(domain=None, fields=None, offset=0, limit=None,
    /// order=None, **read_kwargs)` (models.py:5243).
    pub async fn search_read(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Option<Value> = p.opt("domain")?;
        let fields: Option<Vec<String>> = p.opt("fields")?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        // the remaining keywords are the `**read_kwargs` of `_read_format`
        let (read_args, read_kwargs) = p.remaining();
        if !read_args.is_empty() {
            return Err(OdooError::internal("search_read() takes no extra positional argument"));
        }
        let value = recs
            .search_read(
                domain.as_ref(),
                fields,
                offset,
                rpc_limit(limit.as_ref()),
                order.as_deref(),
                read_kwargs,
            )
            .await?;
        Ok(Ret::Value(value))
    }

    /// `_field_to_sql(alias, field_expr, query=None)` (models.py:2380): the
    /// generated SQL cannot travel in a `Ret`; the registered form returns
    /// its code.
    pub async fn _field_to_sql(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let alias: String = p.get("alias", String::new())?;
        let field_expr: String = p.get("field_expr", String::new())?;
        p.done()?;
        let sql = recs._field_to_sql(&alias, &field_expr, None).await?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }

    /// `exists()` (models.py:5048).
    pub async fn exists(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let records = recs.exists().await?;
        Ok(Ret::Records(records))
    }

    /// `lock_for_update(*, allow_referencing=False)` (models.py:5067).
    pub async fn lock_for_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allow_referencing: bool = p.get("allow_referencing", false)?;
        p.done()?;
        recs.lock_for_update(allow_referencing).await?;
        Ok(Ret::None)
    }

    /// `try_lock_for_update(*, allow_referencing=False, limit=None)`
    /// (models.py:5095).
    pub async fn try_lock_for_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allow_referencing: bool = p.get("allow_referencing", false)?;
        let limit: Option<Value> = p.opt("limit")?;
        p.done()?;
        let records = recs.try_lock_for_update(allow_referencing, rpc_limit(limit.as_ref())).await?;
        Ok(Ret::Records(records))
    }

    /// `_check_qorder(word)` (models.py:4734).
    pub async fn _check_qorder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let word: String = p.get("word", String::new())?;
        p.done()?;
        recs._check_qorder(&word)?;
        Ok(Ret::None)
    }

    /// `_order_to_sql(table, order, reverse=False)` (models.py:4743): the
    /// built SQL cannot travel in a `Ret`; the registered form returns its
    /// code.
    pub async fn _order_to_sql(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let order: String = p.get("order", String::new())?;
        let reverse: bool = p.get("reverse", false)?;
        p.done()?;
        let table = table_of(recs)?;
        let sql = recs._order_to_sql(&table, &order, reverse).await?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }
}

/// The FROM table of a fresh query on the recordset's model, for the
/// registered forms that take a `TableSQL` (Python passes a `TableSQL`
/// object, which cannot travel in a `Value`).
pub fn table_of(recs: &Records) -> OdooResult<TableSQL> {
    Ok(Query::new(Some(recs), None, None)?.table())
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("search_count", search_count).model().readonly(),
        Method::new("search", search).model().readonly(),
        Method::new("search_fetch", search_fetch).model().private().readonly(),
        Method::new("_search_display_name", _search_display_name).model(),
        Method::new("name_search", name_search).model().readonly(),
        Method::new("_search", _search).model(),
        Method::new("search_read", search_read).model().readonly(),
        Method::new("_field_to_sql", _field_to_sql),
        Method::new("exists", exists).private(),
        Method::new("lock_for_update", lock_for_update).private(),
        Method::new("try_lock_for_update", try_lock_for_update).private(),
        Method::new("_check_qorder", _check_qorder),
        Method::new("_order_to_sql", _order_to_sql),
    ]
}

// ---------------------------------------------------------------------------
// The hierarchy walks of `domains.py` (`_operator_child_of_domain` /
// `_operator_parent_of_domain`, domains.py:1874/1900) — provided here because
// they run `search()` (this unit); the integrator wires
// `domains/optimize.rs::_operator_hierarchy` to them.
// ---------------------------------------------------------------------------

/// The result of a hierarchy walk: a domain (`parent_path` walks) or a set of
/// ids (the recursive walks) — Python's `Domain | OrderedSet`.
pub enum HierarchyResult {
    /// `Domain.OR(DomainCondition('parent_path', '=like', path + '%'))`.
    Domain(Domain),
    /// An `OrderedSet` of ids.
    Ids(OrderedSet),
}

/// `_operator_child_of_domain(comodel, parent)` (domains.py:1874): a set of
/// ids or a domain finding all children of the given records.
pub async fn child_of_domain(comodel: &Records, parent: &str) -> OdooResult<HierarchyResult> {
    let class = comodel.class();
    if class.meta.parent_store && parent == class.parent_name() {
        let paths = hierarchy_parent_paths(comodel).await?;
        let domain = Domain::or_all(paths.into_iter().map(|path| {
            Domain::condition("parent_path", "=like", CondValue::from_value(Value::from(format!("{path}%"))))
        }));
        Ok(HierarchyResult::Domain(domain))
    } else {
        // recursively retrieve all children nodes with sudo(); the filtering
        // of forbidden records is done by the rest of the domain
        let mut child_ids = OrderedSet::default();
        let mut comodel = comodel.sudo(true);
        while !comodel.is_empty() {
            for id in comodel.ids() {
                child_ids.add(id.to_value());
            }
            // same as searching with the condition and bypassing all rules
            // and overrides
            let query = Query::new(Some(&comodel), None, None)?;
            let condition = Domain::condition(
                parent,
                "in",
                CondValue::from_value(Value::from_vec(comodel.ids().iter().map(Id::to_value).collect::<Vec<_>>())),
            );
            let optimized = condition.optimize_full(&comodel, None).await?;
            query.add_where(optimized.to_sql(&query.table()).await?)?;
            // Python: comodel.browse(OrderedSet(query.get_result_ids()) - child_ids)
            let next_ids = OrderedSet::new(
                query.get_result_ids().await?.into_iter().map(|id| Value::Int(id)).collect::<Vec<_>>(),
            );
            let remaining: Vec<Id> = next_ids
                .iter()
                .filter(|value| !child_ids.contains(value))
                .filter_map(Value::as_i64)
                .map(Id::Db)
                .collect();
            comodel = comodel.browse(remaining);
        }
        Ok(HierarchyResult::Ids(child_ids))
    }
}

/// `_operator_parent_of_domain(comodel, parent)` (domains.py:1900): a set of
/// ids finding all parents of the given records.
pub async fn parent_of_domain(comodel: &Records, parent: &str) -> OdooResult<HierarchyResult> {
    let class = comodel.class();
    if class.meta.parent_store && parent == class.parent_name() {
        let paths = hierarchy_parent_paths(comodel).await?;
        let mut parent_ids = OrderedSet::default();
        for path in &paths {
            // Python: `for label in path.split('/')[:-1]`
            let labels: Vec<&str> = path.split('/').collect();
            if labels.is_empty() {
                continue;
            }
            for label in &labels[..labels.len() - 1] {
                if let Ok(id) = label.parse::<i64>() {
                    parent_ids.add(Value::Int(id));
                }
            }
        }
        Ok(HierarchyResult::Ids(parent_ids))
    } else {
        // recursively retrieve all parent nodes with sudo() to avoid access
        // rights errors; the filtering of forbidden records is done by the
        // rest of the domain
        let mut parent_ids = OrderedSet::default();
        let mut comodel = comodel.sudo(true);
        // Python: try comodel.mapped(parent) except MissingError:
        // comodel = comodel.exists()
        if let Err(err) = comodel.mapped(parent).await {
            if matches!(err, OdooError::MissingError(_)) {
                comodel = comodel.exists().await?;
            } else {
                return Err(err);
            }
        }
        while !comodel.is_empty() {
            for id in comodel.ids() {
                parent_ids.add(id.to_value());
            }
            // Python: comodel = comodel[parent].filtered(lambda p: p.id not in parent_ids)
            let parents = comodel.recs(parent).await?;
            comodel = parents
                .filtered(|p| {
                    let parent_ids = parent_ids.clone();
                    Box::pin(async move {
                        let id = p.id()?;
                        Ok(!parent_ids.contains(&id.to_value()))
                    })
                })
                .await?;
        }
        Ok(HierarchyResult::Ids(parent_ids))
    }
}

/// The `parent_path` values of the comodel, retrying through `exists()` on
/// deleted records (Python: `except MissingError`).
async fn hierarchy_parent_paths(comodel: &Records) -> OdooResult<Vec<String>> {
    let paths = match comodel.mapped("parent_path").await {
        Ok(paths) => paths,
        Err(err) if matches!(err, OdooError::MissingError(_)) => comodel.exists().await?.mapped("parent_path").await?,
        Err(err) => return Err(err),
    };
    Ok(paths
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::identifiers::NewId;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with `res.partner(name, active)` plus the base method
    /// chains of the port.
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner").rec_name("name"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        class.fields
            .insert("active".into(), defined("res.partner", FieldDef::boolean("active").store(true)));
        let mut registry = Registry::init("search_test_db", Vec::new());
        let class = Arc::new(install_base_methods(class));
        registry.set_model("res.partner", Arc::clone(&class));
        (Environment::detached(Arc::new(registry)), class)
    }

    /// Install the base method chains on a class, like the registry
    /// composition does.
    fn install_base_methods(mut class: ModelClass) -> ModelClass {
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    #[test]
    fn test_check_qorder() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        // valid order strings (models.py:4734, regex_order)
        for word in ["name", "name desc", "id asc", "name desc nulls last", "name, id desc", " name asc "] {
            recs._check_qorder(word).unwrap_or_else(|err| panic!("{word}: {err}"));
        }
        // invalid ones raise a UserError
        for word in ["na me", "name ascending", "name,", "", "id; DROP TABLE x"] {
            let err = recs._check_qorder(word).unwrap_err();
            assert!(err.to_string().contains("Invalid \"order\" specified"), "{word}: {err}");
        }
    }

    #[tokio::test]
    async fn test_check_qorder_registered() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        recs.call("_check_qorder", &[v!("name")], &Object::new()).await.unwrap();
        let err = recs.call("_check_qorder", &[v!("nope!")], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("Invalid \"order\" specified"), "{err}");
    }

    #[tokio::test]
    async fn test_order_to_sql_validates_before_sql_work() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        // an invalid order is refused by _check_qorder
        let err = recs._order_to_sql(&table, "invalid order", false).await.unwrap_err();
        assert!(err.to_string().contains("Invalid \"order\" specified"), "{err}");
        // an unknown field is refused before any SQL work
        let err = recs
            ._order_field_to_sql(&table, "nope", SQL::new("ASC").unwrap(), SQL::new("").unwrap())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Invalid field \"nope\" on model"), "{err}");
    }

    /// The happy-path order SQL (query.rs: the `id` expression through
    /// `FieldDef::to_sql`, the `_order_groupby` accessor of the query).
    #[tokio::test]
    async fn test_order_to_sql() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let sql = recs._order_to_sql(&table, "name desc, id", false).await.unwrap();
        assert!(sql.is_truthy());
        let (text, _) = sql.sql_tuple();
        assert!(text.contains("DESC"), "{text}");
        assert!(text.contains("id"), "{text}");
    }

    #[tokio::test]
    async fn test_as_query_on_empty_and_real_ids() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        // unordered empty: WHERE FALSE, known-empty
        let empty = recs.browse(());
        let query = empty._as_query(false).unwrap();
        assert!(query.is_empty());
        // new ids cannot become a query (Python would embed the NewId object)
        let new_recs = recs.browse(vec![Id::New(NewId::with_origin(1))]);
        let err = new_recs._as_query(true).unwrap_err();
        assert!(err.to_string().contains("new ids"), "{err}");
    }

    /// The ordered `_as_query` sets the result ids on a model-bound query,
    /// whose `id` expression comes from `FieldDef::to_sql` (query.rs): the
    /// SELECT is built on the model's table.
    #[tokio::test]
    async fn test_as_query_ordered_select() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        let query = recs._as_query(true).unwrap();
        let (sql, _) = query.select(&[]).unwrap().sql_tuple();
        assert!(sql.contains("res_partner"), "{sql}");
        assert!(sql.contains("ORDER BY"), "{sql}");
    }

    /// A model without an `active` field, so that `_search` keeps a TRUE
    /// domain (the active_test auto-condition would need
    /// `DomainCondition::to_sql`, wired by the integrator).
    fn test_env_no_active() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.city", ModelMeta::new("res.city"));
        class.fields.insert("id".into(), defined("res.city", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.city", FieldDef::char("name").store(true)));
        let mut registry = Registry::init("search_test_db_no_active", Vec::new());
        let class = Arc::new(install_base_methods(class));
        registry.set_model("res.city", Arc::clone(&class));
        (Environment::detached(Arc::new(registry)), class)
    }

    #[tokio::test]
    async fn test_search_false_domain_and_empty_domain() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        // a FALSE domain: `_as_query` of the empty recordset, known-empty
        let query = recs._search(&Domain::false_(), 0, None, None, true, false).await.unwrap();
        assert!(query.is_empty());
        // a limit of False from RPC means no limit; True is 1 (models.py:4946)
        assert_eq!(rpc_limit(Some(&v!(false))), None);
        assert_eq!(rpc_limit(Some(&v!(true))), Some(1));
        assert_eq!(rpc_limit(Some(&v!(7))), Some(7));
        assert_eq!(rpc_limit(None), None);
        // on a model without an active field, a TRUE domain stays TRUE: a
        // plain query on the table, no WHERE (the SQL text itself needs the
        // `TableSQL::get` wiring of query.rs, see the ordered `_as_query`
        // test)
        let (env, class) = test_env_no_active();
        let recs = Records::new(env, Arc::clone(&class), ());
        let query = recs._search(&Domain::true_(), 0, None, None, true, false).await.unwrap();
        assert!(!query.is_empty());
        // limits and offsets are set on the query
        let query = recs._search(&Domain::true_(), 5, Some(10), None, true, false).await.unwrap();
        assert_eq!(query.limit(), Some(10));
        assert_eq!(query.offset(), Some(5));
    }

    /// A class that overrides `_search` (like account.account's
    /// include_inactive_account_parents): the high-level searches take the
    /// query of the override — handed back as a token — instead of the base
    /// implementation's; a class with the base `_search` only (or none) goes
    /// through the inherent implementation.
    #[tokio::test]
    async fn test_search_goes_through_the_override() {
        let mut class = ModelClass::new("res.city", ModelMeta::new("res.city"));
        class.fields.insert("id".into(), defined("res.city", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.city", FieldDef::char("name").store(true)));
        // the base `_search` of the chains, then the override in front of it
        let class = Arc::new(install_base_methods(class));
        let mut override_class = (*class).clone();
        override_class.methods.insert(
            "_search".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_search", search_override), Method::new("_search", _search)])),
        );
        let mut registry = Registry::init("search_test_db_override", Vec::new());
        registry.set_model("res.city", Arc::clone(&class));
        registry.set_model("res.city.overridden", Arc::new(override_class));
        let env = Environment::detached(Arc::new(registry));
        for model in ["res.city", "res.city.overridden"] {
            let recs = env.model(model);
            let (sql, params) = recs.search_query(&v!([]), 3, Some(7), Some("name")).await.unwrap().where_clause().unwrap().sql_tuple();
            assert!(params.is_empty(), "{params:?}");
            if model == "res.city" {
                // a TRUE domain: no WHERE
                assert!(!sql.contains("override"), "{sql}");
            } else {
                assert!(sql.contains("/* override */"), "{sql}");
            }
        }
        // an override that does not return a token is an error, not a wrong search
        let mut legacy_class = ModelClass::new("res.city.legacy", ModelMeta::new("res.city.legacy"));
        legacy_class.fields.insert("id".into(), defined("res.city.legacy", FieldDef::id()));
        legacy_class.methods.insert(
            "_search".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_search", search_legacy_text)])),
        );
        let mut registry = Registry::init("search_test_db_legacy", Vec::new());
        registry.set_model("res.city.legacy", Arc::new(legacy_class));
        let recs = Environment::detached(Arc::new(registry)).model("res.city.legacy");
        let error = recs.search_query(&v!([]), 0, None, None).await.unwrap_err();
        assert!(error.to_string().contains("did not return its query as a token"), "{error}");
    }

    crate::method! {
        async fn search_override(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            let mut p = Params::new(args, kwargs);
            let domain: Value = p.get("domain", v!([]))?;
            let offset: i64 = p.get("offset", 0)?;
            let limit: Option<Value> = p.opt("limit")?;
            let order: Option<String> = p.opt("order")?;
            p.done()?;
            assert_eq!((offset, order.as_deref()), (3, Some("name")));
            let query = recs._search(&Domain::new(&domain)?, offset, rpc_limit(limit.as_ref()), order.as_deref(), true, true).await?;
            query.add_where(SQL::new("TRUE /* override */")?)?;
            Ok(Ret::Value(query.to_token()))
        }
    }

    // An override written before the token convention: the SQL text of the select.
    crate::method! {
        async fn search_legacy_text(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            Ok(Ret::Value(Value::from("SELECT id FROM res_city")))
        }
    }

    /// A non-superuser `_search` needs the access domain, whose permissions
    /// come from the `ir.access` model of the base addon (models_access.rs):
    /// the dynamic lookup fails on a registry without it.
    #[tokio::test]
    #[should_panic(expected = "not found in registry")]
    async fn test_search_without_superuser_needs_access_domain() {
        let (_, class) = test_env();
        let mut registry = Registry::init("search_test_db2", Vec::new());
        registry.set_model("res.partner", Arc::clone(&class));
        let env = Environment::detached_as(Arc::new(registry), 2, false);
        let class = env.registry().get_model("res.partner").unwrap();
        let recs = Records::new(env, class, ());
        recs._search(&Domain::true_(), 0, None, None, true, false).await.unwrap();
    }

    /// The active_test auto-condition adds `active = True` to a TRUE domain
    /// (domains/condition.rs): the query carries it in its WHERE clause.
    #[tokio::test]
    async fn test_search_active_test_condition() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let query = recs._search(&Domain::true_(), 0, None, None, true, false).await.unwrap();
        let where_clause = query.where_clause().unwrap();
        assert!(where_clause.to_string().contains("active"), "{where_clause}");
    }

    #[tokio::test]
    async fn test_search_display_name_domains() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        // a like operator on a falsy value optimizes out to TRUE / FALSE
        let domain = recs._search_display_name("ilike", &v!("")).await.unwrap();
        assert!(domain.is_true());
        let domain = recs._search_display_name("not ilike", &v!("")).await.unwrap();
        assert!(domain.is_false());
        // a like operator: an OR of the raw condition and the typed one
        let domain = recs._search_display_name("ilike", &v!("foo")).await.unwrap();
        let nary = domain.as_nary().expect("an OR of the leaves");
        assert_eq!(nary.kind, crate::domains::NaryKind::Or);
        assert_eq!(nary.children.len(), 2);
        assert_eq!(nary.children[0].iter_legacy(), vec![v!(["name", "ilike", "foo"])]);
        // a plain value: the typed condition only (a char keeps the string)
        let domain = recs._search_display_name("=", &v!("foo")).await.unwrap();
        assert_eq!(domain.iter_legacy(), vec![v!(["name", "=", "foo"])]);
        // a collection value: the typed list condition, plus the converted
        // whole value (Python falls through to the trailing conversion)
        let domain = recs._search_display_name("in", &v!(["foo", "bar"])).await.unwrap();
        let nary = domain.as_nary().expect("an OR of the leaves");
        assert_eq!(nary.children.len(), 2);
        let leaf = Value::from_vec([v!("name"), v!("in"), v!(["foo", "bar"])]);
        assert_eq!(nary.children[0].iter_legacy(), vec![leaf.clone()]);
        assert_eq!(nary.children[1].iter_legacy(), vec![leaf]);
        // a negative like operator ends with 'like': the raw condition and
        // the typed one, aggregated with AND (the operator is negative)
        let domain = recs._search_display_name("not like", &v!("foo")).await.unwrap();
        let nary = domain.as_nary().expect("an AND of the leaves");
        assert_eq!(nary.kind, crate::domains::NaryKind::And);
        assert_eq!(nary.children.len(), 2);
        let leaf = Value::from_vec([v!("name"), v!("not like"), v!("foo")]);
        assert_eq!(nary.children[0].iter_legacy(), vec![leaf.clone()]);
        assert_eq!(nary.children[1].iter_legacy(), vec![leaf]);
        // a model without _rec_name warns and does not restrain
        let mut registry = Registry::init("search_test_db3", Vec::new());
        let mut no_name = ModelClass::new("res.city", ModelMeta::new("res.city"));
        no_name.fields.insert("id".into(), defined("res.city", FieldDef::id()));
        registry.set_model("res.city", Arc::new(install_base_methods(no_name)));
        let env2 = Environment::detached(Arc::new(registry));
        let recs2 = env2.model("res.city");
        let domain = recs2._search_display_name("ilike", &v!("x")).await.unwrap();
        assert!(domain.is_true());
    }

    /// `_rec_names_search` (models.py:469): the display-name search covers
    /// every field it lists, with OR; `_rec_name` is only the fallback.
    #[tokio::test]
    async fn test_search_display_name_rec_names_search() {
        let mut registry = Registry::init("search_test_db4", Vec::new());
        let mut class = ModelClass::new(
            "res.partner",
            ModelMeta::new("res.partner").rec_name("name").rec_names_search(&["code", "name"]),
        );
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        class.fields.insert("code".into(), defined("res.partner", FieldDef::char("code").store(true)));
        registry.set_model("res.partner", Arc::new(install_base_methods(class)));
        let env = Environment::detached(Arc::new(registry));
        let recs = env.model("res.partner");
        assert_eq!(recs.class().rec_names_search(), ["code", "name"]);
        assert_eq!(recs.class().fold_name(), "fold");
        assert_eq!(recs.class().explanation(), None);
        let domain = recs._search_display_name("=", &v!("foo")).await.unwrap();
        let nary = domain.as_nary().expect("an OR of the leaves");
        assert_eq!(nary.kind, crate::domains::NaryKind::Or);
        let leaves: Vec<Value> = nary.children.iter().map(|child| child.iter_legacy()[0].clone()).collect();
        assert_eq!(
            leaves,
            vec![v!(["code", "=", "foo"]), v!(["name", "=", "foo"])]
        );
    }

    #[tokio::test]
    async fn test_search_display_name_registered() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let ret = recs.call("_search_display_name", &[v!("ilike"), v!("foo")], &Object::new()).await.unwrap();
        let Ret::Value(domain) = ret else { panic!("expected a value") };
        // an OR of the raw condition and the typed one
        let leaf = Value::from_vec([v!("name"), v!("ilike"), v!("foo")]);
        assert_eq!(domain, Value::from_vec([v!("|"), leaf.clone(), leaf]));
        let ret = recs.call("_search_display_name", &[v!("ilike"), v!("")], &Object::new()).await.unwrap();
        let Ret::Value(domain) = ret else { panic!("expected a value") };
        // Domain.TRUE iterates as the (1, '=', 1) leaf
        assert_eq!(domain, Value::from_vec([Value::from_vec([v!(1), v!("="), v!(1)])]));
    }

    #[tokio::test]
    async fn test_field_to_sql_of_stored_fields() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let name = class.get_field("name").unwrap();
        let sql = field_to_sql(&name, &table).await.unwrap();
        assert_eq!(sql.sql_tuple().0, "\"res_partner\".\"name\"");
        // a non-stored field is refused (Python: `store=False`)
        let nick = defined("res.partner", FieldDef::char("nick").store(false));
        let err = field_to_sql(&nick, &table).await.unwrap_err();
        assert!(err.to_string().contains("because it is not stored"), "{err}");
        // an x2many field cannot produce SQL
        let o2m = defined("res.partner", FieldDef::one2many("line_ids", "sale.order.line", "order_id"));
        let err = field_to_sql(&o2m, &table).await.unwrap_err();
        assert!(err.to_string().contains("Cannot generate SQL for multi-relational"), "{err}");
    }

    #[tokio::test]
    async fn test_condition_to_sql_in_and_boolean() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        // a char 'in': the values converted to column format, False/None
        // dropped, and the null-comparison rewrite
        let name = class.get_field("name").unwrap();
        let sql = condition_to_sql(&name, &table, "name", "in", &CondValue::from_value(v!(["a", false, "b"])))
            .await
            .unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(code, "(\"res_partner\".\"name\" IN %s OR \"res_partner\".\"name\" IS NULL)");
        // Python: `elif null_in_condition: params = (*params, null_value)` —
        // the falsy value of a char ('') is appended to the parameters
        assert_eq!(params, vec![Value::Tuple(vec![v!("a"), v!("b"), v!("")])]);
        // a boolean 'in': the TRUE / FALSE rewrite (fields_misc.py:36)
        let active = class.get_field("active").unwrap();
        let sql = condition_to_sql(&active, &table, "active", "in", &CondValue::from_value(v!([true, false])))
            .await
            .unwrap();
        assert_eq!(sql.sql_tuple().0, "TRUE");
        let sql = condition_to_sql(&active, &table, "active", "in", &CondValue::from_value(v!([true])))
            .await
            .unwrap();
        assert_eq!(sql.sql_tuple().0, "\"res_partner\".\"active\" IS TRUE");
        let sql = condition_to_sql(&active, &table, "active", "not in", &CondValue::from_value(v!([true])))
            .await
            .unwrap();
        assert_eq!(sql.sql_tuple().0, "\"res_partner\".\"active\" IS NOT TRUE");
    }

    #[tokio::test]
    async fn test_condition_to_sql_like_and_inequality() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let name = class.get_field("name").unwrap();
        // ilike on a text field: no ::text cast, and no unaccent without the
        // extension (registry.has_unaccent is false in the tests)
        let sql = condition_to_sql(&name, &table, "name", "ilike", &CondValue::from_value(v!("foo")))
            .await
            .unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(code, "\"res_partner\".\"name\" ILIKE %s");
        assert_eq!(params, vec![v!("%foo%")]);
        // =like: no wildcard
        let sql = condition_to_sql(&name, &table, "name", "=like", &CondValue::from_value(v!("foo")))
            .await
            .unwrap();
        assert_eq!(sql.sql_tuple().1, vec![v!("foo")]);
        // inequality on a boolean with a falsy value: the null rewrite
        let active = class.get_field("active").unwrap();
        let sql = condition_to_sql(&active, &table, "active", ">=", &CondValue::from_value(v!(false)))
            .await
            .unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(code, "(\"res_partner\".\"active\" >= %s OR \"res_partner\".\"active\" IS NULL)");
        assert_eq!(params, vec![v!(false)]);
        // an SQL right-hand value is refused
        let err = condition_to_sql(
            &name,
            &table,
            "name",
            "=",
            &CondValue::Sql(SQL::new("\"res_partner\".\"name\"").unwrap()),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("use Domain.custom()"), "{err}");
    }

    #[tokio::test]
    async fn test_property_to_sql_of_date_granularity() {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("date".into(), defined("res.partner", FieldDef::date("date").store(true)));
        let mut registry = Registry::init("search_test_db4", Vec::new());
        registry.set_model("res.partner", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let recs = env.model("res.partner");
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let date = recs.class().get_field("date").unwrap();
        let field_sql = FieldSQL::new(table.clone(), date, SQL::identifier_sub(table.alias(), "date").unwrap());
        // a month granularity on a date: date_trunc, cast back to date
        let sql = property_to_sql(date, &field_sql, "month").await.unwrap();
        assert_eq!(sql.sql_tuple().0, "date_trunc(%s, \"res_partner\".\"date\"::timestamp)::date");
        assert_eq!(sql.sql_tuple().1, vec![v!("month")]);
        // a number granularity: date_part
        let sql = property_to_sql(date, &field_sql, "month_number").await.unwrap();
        assert_eq!(sql.sql_tuple().0, "date_part(%s, \"res_partner\".\"date\")");
        assert_eq!(sql.sql_tuple().1, vec![v!("month")]);
        // 'tz' keeps the expression
        let sql = property_to_sql(date, &field_sql, "tz").await.unwrap();
        assert_eq!(sql.sql_tuple().0, "\"res_partner\".\"date\"");
        // an unknown granularity is refused
        let err = property_to_sql(date, &field_sql, "decade").await.unwrap_err();
        assert!(err.to_string().contains("granularity decade is not supported"), "{err}");
        // a non-temporal field refuses any property (fields.py:1417)
        let id_field = recs.class().get_field("id").unwrap();
        let id_sql = SQL::identifier_sub(table.alias(), "id").unwrap();
        let field_sql = FieldSQL::new(table.clone(), id_field, id_sql);
        let err = property_to_sql(id_field, &field_sql, "x").await.unwrap_err();
        assert!(err.to_string().contains("Invalid field property"), "{err}");
    }

    /// The `week` granularity needs the lang record (fields_temporal.py:102,
    /// `get_lang` is a todo of unit orm-read/tools-a).
    #[tokio::test]
    #[should_panic(expected = "uses get_lang(model.env).week_start")]
    async fn test_property_to_sql_week_needs_lang() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let date = defined("res.partner", FieldDef::date("date").store(true));
        let field_sql = FieldSQL::new(table, &date, SQL::identifier_sub("res_partner", "date").unwrap());
        property_to_sql(&date, &field_sql, "week").await.unwrap();
    }

    #[tokio::test]
    async fn test_filter_function_predicates() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let record = recs
            .new_record(vals! {"name": "Alice", "active": true}, None, None)
            .await
            .unwrap();
        let name = recs.class().get_field("name").unwrap();
        let active = recs.class().get_field("active").unwrap();
        // in
        let pred = filter_function(&name, &recs, "name", "in", &CondValue::from_value(v!(["Alice", "Bob"])))
            .await
            .unwrap();
        assert!(pred(&record).await.unwrap());
        let pred = filter_function(&name, &recs, "name", "in", &CondValue::from_value(v!(["Bob"])))
            .await
            .unwrap();
        assert!(!pred(&record).await.unwrap());
        // in with False: falsy values count as empty
        let pred = filter_function(&name, &recs, "name", "in", &CondValue::from_value(v!([false])))
            .await
            .unwrap();
        assert!(!pred(&record).await.unwrap());
        // like with wildcards
        let pred = filter_function(&name, &recs, "name", "like", &CondValue::from_value(v!("Ali%")))
            .await
            .unwrap();
        assert!(pred(&record).await.unwrap());
        // inequality
        let pred = filter_function(&active, &recs, "active", ">=", &CondValue::from_value(v!(true)))
            .await
            .unwrap();
        assert!(pred(&record).await.unwrap());
        let pred = filter_function(&active, &recs, "active", "<", &CondValue::from_value(v!(true)))
            .await
            .unwrap();
        assert!(!pred(&record).await.unwrap());
        // an unsupported operator
        let err = match filter_function(&name, &recs, "name", "any", &CondValue::from_value(v!([]))).await {
            Err(err) => err,
            Ok(_) => panic!("expected an error"),
        };
        assert!(err.to_string().contains("Invalid simple operator"), "{err}");
    }

    /// Negative operators are refused (fields.py:1571: only positive
    /// operators are implemented) — the Python `assert`.
    #[tokio::test]
    #[should_panic(expected = "only positive operators are implemented")]
    async fn test_filter_function_refuses_negative_operators() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let name = recs.class().get_field("name").unwrap();
        filter_function(&name, &recs, "name", "not like", &CondValue::from_value(v!("x")))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn test_expression_getter() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let name = recs.class().get_field("name").unwrap();
        let getter = field_sql::expression_getter(&name, "name").unwrap();
        let record = recs.new_record(vals! {"name": "Alice"}, None, None).await.unwrap();
        assert_eq!(getter(&record).await.unwrap(), v!("Alice"));
        // an expression that is not the field is refused
        assert!(field_sql::expression_getter(&name, "other").is_err());
    }

    #[test]
    fn test_falsy_value_by_type() {
        assert_eq!(falsy_value(&FieldDef::boolean("b")), Some(v!(false)));
        assert_eq!(falsy_value(&FieldDef::integer("i")), Some(v!(0)));
        assert_eq!(falsy_value(&FieldDef::float("f")), Some(v!(0.0)));
        assert_eq!(falsy_value(&FieldDef::char("c")), Some(v!("")));
        assert_eq!(falsy_value(&FieldDef::date("d")), None);
    }

    /// `exists` / the locks run SQL — they need PostgreSQL.
    #[tokio::test]
    #[ignore = "needs PostgreSQL"]
    async fn test_exists_and_locks() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        recs.exists().await.unwrap();
        recs.lock_for_update(false).await.unwrap();
        recs.try_lock_for_update(false, Some(1)).await.unwrap();
    }

    /// `search_read` goes through `_search` and the field fetch of
    /// `search_fetch`: on the null cursor the query selects nothing, so the
    /// result is empty.
    #[tokio::test]
    async fn test_search_read_without_rows() {
        let (env, class) = test_env();
        let env = Environment::null_cursor(Arc::clone(env.registry()));
        let recs = Records::new(env, Arc::clone(&class), ());
        let rows = recs.search_read(None, None, 0, None, None, Object::new()).await.unwrap();
        assert!(rows.is_empty());
    }
}
