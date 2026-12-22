//! Port of `odoo/orm/query.py` (unit: orm-domain).
//!
//! A `Query` is a cheap handle on the SQL being built for a model
//! (`Arc<Mutex<..>>`, like the base crate's `Cursor`): tables with aliases,
//! join clauses, where clauses, group by / having / order / limit / offset,
//! and a memoized result. `TableSQL` is one alias in a query — it *is* an SQL
//! identifier ([`TableSQL::sql`]) on which fields are looked up — and
//! `FieldSQL` the expression of one field of a `TableSQL`.
//!
//! The query is bound to a `Records` recordset handle (`query._model`); the
//! field SQL ([`TableSQL::get`], [`FieldSQL::property`], `join_field`) comes
//! from the search unit's `Field.to_sql` / `property_to_sql` / `join`
//! (`models_search::field_sql`).

use std::sync::{Arc, Mutex};

use odoo::prelude::*;

use odoo_tools::sql::{make_identifier, SqlArg, SQL};

use crate::fields::FieldDef;
use crate::records::Records;

/// The mutable state of a [`Query`].
#[derive(Debug)]
struct QueryState {
    /// The model the query runs for (`self._model`).
    model: Option<Records>,
    /// joins {alias: (kind(SQL), table(SQL), condition(SQL))}; the first
    /// entry is the FROM table (`self._joins`).
    joins: indexmap::IndexMap<String, Join>,
    /// The WHERE conditions, to be joined with 'AND' (`self._where_clauses`).
    where_clauses: Vec<SQL>,
    /// groupby, having, order, limit, offset.
    groupby: Option<SQL>,
    /// `_read_group` order terms (`self._order_groupby` — written by the
    /// `_read_group*` code of models_read_group, unit orm-search).
    order_groupby: Vec<SQL>,
    having: Option<SQL>,
    order: Option<SQL>,
    limit: Option<i64>,
    offset: Option<i64>,
    /// Memoized result (`self._ids`): `None` = unknown, `Some(empty)` = known
    /// to return nothing.
    ids: Option<Vec<i64>>,
}

/// One join clause of a [`Query`].
#[derive(Debug, Clone, PartialEq)]
struct Join {
    kind: SQL,
    table: SQL,
    condition: SQL,
}

/// `SQL()` — the empty SQL object.
fn sql_empty() -> OdooResult<SQL> {
    SQL::new("")
}

/// The JOIN kinds a query accepts (`_SQL_JOINS`).
fn sql_join_kind(kind: &str) -> OdooResult<SQL> {
    match kind.to_ascii_uppercase().as_str() {
        "JOIN" => SQL::new("JOIN"),
        "LEFT JOIN" => SQL::new("LEFT JOIN"),
        "LEFT JOIN LATERAL" => SQL::new("LEFT JOIN LATERAL"),
        _ => Err(OdooError::internal(format!("Invalid JOIN type {kind:?}"))),
    }
}

/// Return a FROM clause element from ``alias`` and ``table``
/// (`_sql_from_table`).
pub fn _sql_from_table(alias: &str, table: SQL) -> OdooResult<SQL> {
    let alias_identifier = SQL::identifier(alias)?;
    if alias_identifier == table {
        return Ok(table);
    }
    SQL::format("%s AS %s", [SqlArg::Sql(table), SqlArg::Sql(alias_identifier)])
}

/// The key of a table token value: `{"__odoo_table__": <number>}`.
pub const TABLE_TOKEN_KEY: &str = "__odoo_table__";

/// The tables handed out as tokens (see [`TableSQL::to_token`]): the next
/// number and the live tokens.
fn table_tokens() -> &'static Mutex<(i64, std::collections::HashMap<i64, TableSQL>)> {
    static TOKENS: std::sync::OnceLock<Mutex<(i64, std::collections::HashMap<i64, TableSQL>)>> = std::sync::OnceLock::new();
    TOKENS.get_or_init(|| Mutex::new((0, std::collections::HashMap::new())))
}

/// The key of a query token value: `{"__odoo_query__": <number>}`.
pub const QUERY_TOKEN_KEY: &str = "__odoo_query__";

/// The queries handed out as tokens (see [`Query::to_token`]): the next
/// number and the live tokens.
fn query_tokens() -> &'static Mutex<(i64, std::collections::HashMap<i64, Query>)> {
    static TOKENS: std::sync::OnceLock<Mutex<(i64, std::collections::HashMap<i64, Query>)>> = std::sync::OnceLock::new();
    TOKENS.get_or_init(|| Mutex::new((0, std::collections::HashMap::new())))
}

/// Forget the tokens nobody holds any more once this many are live: a token
/// that is never taken back would otherwise keep its query (and its
/// transaction) alive. The most recent [`QUERY_TOKEN_RECENT`] are kept — they
/// may still be in transit between a method and its caller.
const QUERY_TOKEN_SWEEP: usize = 256;
const QUERY_TOKEN_RECENT: i64 = 32;

fn sweep_query_tokens(tokens: &mut (i64, std::collections::HashMap<i64, Query>)) {
    let oldest_kept = tokens.0.saturating_sub(QUERY_TOKEN_RECENT);
    tokens.1.retain(|number, query| *number > oldest_kept || Arc::strong_count(&query.state) > 1);
}

/// Generate a standard table alias name (`_generate_table_alias`). An alias
/// is generated as following:
///
/// - the base is the source table name (that can already be an alias)
/// - then, the joined table is added in the alias using a 'link field name'
///   that is used to render unique aliases for a given path
/// - the name is shortcut if it goes beyond PostgreSQL's identifier limits
///
/// ```text
/// _generate_table_alias('res_users', link='parent_id') == 'res_users__parent_id'
/// ```
pub fn _generate_table_alias(src_table_alias: &str, link: &str) -> String {
    make_identifier(&format!("{src_table_alias}__{link}"))
}

/// Simple implementation of a query object (`Query`), managing tables with
/// aliases, join clauses (with aliases, condition and parameters), where
/// clauses (with parameters), group by, order, limit and offset.
///
/// A `Query` is a cheap handle (clones share the same query); all its methods
/// take `&self`.
#[derive(Clone, Debug)]
pub struct Query {
    state: Arc<Mutex<QueryState>>,
}

impl Query {
    /// `Query(model, alias=None, table=None)`. Without a model, the alias and
    /// the table must be given.
    pub fn new(model: Option<&Records>, alias: Option<&str>, table: Option<SQL>) -> OdooResult<Query> {
        let table_name = model.map(|model| model.class().table());
        let alias = match alias {
            Some(alias) => alias.to_string(),
            None => table_name
                .as_deref()
                .ok_or_else(|| OdooError::internal("Query() without a model requires an alias"))?
                .to_string(),
        };
        let table = match table {
            Some(table) => table,
            // Python: table = model._table_sql — an explicit table
            // expression, or SQL.identifier(self._table)
            None => model
                .ok_or_else(|| OdooError::internal("Query() without a model requires a table"))?
                .class()
                .table_sql()?,
        };
        let mut joins = indexmap::IndexMap::new();
        joins.insert(alias, Join { kind: sql_empty()?, table, condition: sql_empty()? });
        Ok(Query {
            state: Arc::new(Mutex::new(QueryState {
                model: model.cloned(),
                joins,
                where_clauses: Vec::new(),
                groupby: None,
                order_groupby: Vec::new(),
                having: None,
                order: None,
                limit: None,
                offset: None,
                ids: None,
            })),
        })
    }

    /// A query from a plain alias and table (no model): the shape used for
    /// tests and sub-queries.
    pub fn from_table(alias: &str, table: SQL) -> OdooResult<Query> {
        Query::new(None, Some(alias), Some(table))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, QueryState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The model the query is bound to (`self._model`) — a cheap handle
    /// clone.
    pub fn model(&self) -> Option<Records> {
        self.lock().model.clone()
    }

    /// The memoized result (`self._ids`): `None` = unknown, `Some(empty)` =
    /// known to return nothing.
    fn memoized_ids(&self) -> Option<Vec<i64>> {
        self.lock().ids.clone()
    }

    /// `self._ids = self._ids and None`: forget a known non-empty result,
    /// keep the known-empty one.
    fn invalidate_ids(state: &mut QueryState) {
        if state.ids.as_ref().is_some_and(|ids| !ids.is_empty()) {
            state.ids = None;
        }
    }

    /// Return an alias based on ``alias`` and ``link`` (`Query.make_alias`).
    pub fn make_alias(alias: &str, link: &str) -> String {
        _generate_table_alias(alias, link)
    }

    /// Add a join clause with the given alias, table and condition
    /// (`Query.add_join`). The alias may be a [`TableSQL`]; the table may be
    /// `None` (then it defaults to the alias itself, or to the model's table).
    pub fn add_join(
        &self,
        kind: &str,
        alias: impl IntoJoinAlias,
        table: Option<TableOrName>,
        condition: SQL,
    ) -> OdooResult<()> {
        let sql_kind = sql_join_kind(kind)?;
        let mut table = match table {
            Some(t) => Some(t.into_sql()?),
            None => None,
        };
        let alias = match alias.into_join_alias() {
            JoinAlias::Name(name) => name,
            JoinAlias::Table(table_alias) => {
                if table.is_none() {
                    match table_alias.model() {
                        Some(model) => {
                            // Python: table = alias._model._table_sql
                            table = Some(model.class().table_sql()?);
                        }
                        None => table = Some(SQL::identifier(table_alias.alias())?),
                    }
                }
                table_alias.alias().to_string()
            }
        };
        let table = match table {
            Some(table) => table,
            None => SQL::identifier(&alias)?,
        };

        let mut state = self.lock();
        if let Some(entry) = state.joins.get(&alias) {
            if *entry == (Join { kind: sql_kind.clone(), table: table.clone(), condition: condition.clone() }) {
                return Ok(());
            }
            // this permits changing the kind to a non LEFT JOIN, as long as
            // the rest remains the same
            let force_kind = kind.to_ascii_uppercase() != "LEFT JOIN";
            if !(force_kind && entry.table == table && entry.condition == condition) {
                return Err(OdooError::internal(format!(
                    "Cannot change the JOIN condition from {:?}",
                    (entry.kind.sql_tuple().0, entry.table.sql_tuple().0, entry.condition.sql_tuple().0)
                )));
            }
        }

        state.joins.insert(alias, Join { kind: sql_kind, table, condition });
        Self::invalidate_ids(&mut state);
        Ok(())
    }

    /// Add a condition to the where clause (`Query.add_where`). The port
    /// takes an [`SQL`] only (Python still accepts `str` + params, with a
    /// deprecation warning).
    pub fn add_where(&self, where_clause: SQL) -> OdooResult<()> {
        let mut state = self.lock();
        state.where_clauses.push(where_clause);
        Self::invalidate_ids(&mut state);
        Ok(())
    }

    /// Perform a join between a table already present in the current Query
    /// object and another table (`Query.join`). This method is essentially a
    /// shortcut for methods [`Query::make_alias`] and [`Query::add_join`].
    ///
    /// - `lhs_alias`: alias of a table already defined in the current Query object.
    /// - `lhs_column`: column of `lhs_alias` to be used for the join's ON condition.
    /// - `rhs_table`: name of the table to join to `lhs_alias`.
    /// - `rhs_column`: column of `rhs_alias` to be used for the join's ON condition.
    /// - `link`: used to generate the alias for the joined table, this string
    ///   should represent the relationship (the link) between both tables.
    pub fn join(
        &self,
        lhs_alias: &str,
        lhs_column: &str,
        rhs_table: &str,
        rhs_column: &str,
        link: &str,
    ) -> OdooResult<String> {
        if !self.lock().joins.contains_key(lhs_alias) {
            return Err(OdooError::internal(format!("Alias {lhs_alias:?} not in {self}")));
        }
        let rhs_alias = Self::make_alias(lhs_alias, link);
        let condition = SQL::format(
            "%s = %s",
            [
                SqlArg::Sql(SQL::identifier_sub(lhs_alias, lhs_column)?),
                SqlArg::Sql(SQL::identifier_sub(&rhs_alias, rhs_column)?),
            ],
        )?;
        self.add_join("JOIN", rhs_alias.clone(), Some(TableOrName::Name(rhs_table.to_string())), condition)?;
        Ok(rhs_alias)
    }

    /// Add a LEFT JOIN to the current table (if necessary), and return the
    /// alias corresponding to ``rhs_table`` (`Query.left_join`).
    ///
    /// See the documentation of [`Query::join`] for a better overview of the
    /// arguments and what they do.
    pub fn left_join(
        &self,
        lhs_alias: &str,
        lhs_column: &str,
        rhs_table: &str,
        rhs_column: &str,
        link: &str,
    ) -> OdooResult<String> {
        if !self.lock().joins.contains_key(lhs_alias) {
            return Err(OdooError::internal(format!("Alias {lhs_alias:?} not in {self}")));
        }
        let rhs_alias = Self::make_alias(lhs_alias, link);
        let condition = SQL::format(
            "%s = %s",
            [
                SqlArg::Sql(SQL::identifier_sub(lhs_alias, lhs_column)?),
                SqlArg::Sql(SQL::identifier_sub(&rhs_alias, rhs_column)?),
            ],
        )?;
        self.add_join("LEFT JOIN", rhs_alias.clone(), Some(TableOrName::Name(rhs_table.to_string())), condition)?;
        Ok(rhs_alias)
    }

    /// Push an SQL term on `_order_groupby` (`query._order_groupby.append`).
    /// The `_order_field_to_sql` m2o delegation records there the SQL it used,
    /// and `_read_group_orderby` merges those terms into its groupby ones
    /// (models.py:4821/4830/4833/4858, models.py:2259-2262).
    pub fn push_order_groupby(&self, sql: SQL) {
        self.lock().order_groupby.push(sql);
    }

    /// The `_order_groupby` terms (`query._order_groupby`, a copy).
    pub fn order_groupby(&self) -> Vec<SQL> {
        self.lock().order_groupby.clone()
    }

    /// Empty `_order_groupby` (`query._order_groupby.clear()`).
    pub fn clear_order_groupby(&self) {
        self.lock().order_groupby.clear();
    }

    /// The ORDER BY clause (`query.order`).
    pub fn order(&self) -> Option<SQL> {
        self.lock().order.clone()
    }

    /// Set the ORDER BY clause (`query.order = value`).
    pub fn set_order(&self, value: Option<SQL>) {
        self.lock().order = value;
    }

    /// The GROUP BY clause (`query.groupby`).
    pub fn groupby(&self) -> Option<SQL> {
        self.lock().groupby.clone()
    }

    /// Set the GROUP BY clause.
    pub fn set_groupby(&self, value: Option<SQL>) {
        self.lock().groupby = value;
    }

    /// The HAVING clause (`query.having`).
    pub fn having(&self) -> Option<SQL> {
        self.lock().having.clone()
    }

    /// Set the HAVING clause.
    pub fn set_having(&self, value: Option<SQL>) {
        self.lock().having = value;
    }

    /// The LIMIT (`query.limit`).
    pub fn limit(&self) -> Option<i64> {
        self.lock().limit
    }

    /// Set the LIMIT.
    pub fn set_limit(&self, value: Option<i64>) {
        self.lock().limit = value;
    }

    /// The OFFSET (`query.offset`).
    pub fn offset(&self) -> Option<i64> {
        self.lock().offset
    }

    /// Set the OFFSET.
    pub fn set_offset(&self, value: Option<i64>) {
        self.lock().offset = value;
    }

    /// The query's main table, i.e., the first one in the FROM clause
    /// (`query.table`).
    pub fn table(&self) -> TableSQL {
        let state = self.lock();
        let (alias, _) = state.joins.iter().next().expect("a query always has a FROM table");
        TableSQL::new(alias.clone(), state.model.clone(), self.clone())
    }

    /// The kind of the join registered for ``alias``
    /// (`query._joins[alias][0]`): `None` for the FROM table (empty SQL),
    /// the join kind SQL otherwise. The m2o join uses it to upgrade a
    /// LEFT JOIN to a JOIN (fields_relational.py:576).
    pub fn join_kind(&self, alias: &str) -> OdooResult<Option<SQL>> {
        let kind = {
            let state = self.lock();
            state
                .joins
                .get(alias)
                .map(|join| join.kind.is_truthy().then(|| join.kind.clone()))
        };
        // the error message shows the query (`Display` takes the same lock)
        kind.ok_or_else(|| OdooError::internal(format!("Alias {alias:?} not in {self}")))
    }

    /// `alias in query._joins`: whether the alias is joined (or is the FROM
    /// table) — [`Query::join_kind`] without its error on an unknown alias.
    pub fn has_join(&self, alias: &str) -> bool {
        self.lock().joins.contains_key(alias)
    }

    /// The FROM clause of the query, without the FROM keyword
    /// (`query.from_clause`).
    pub fn from_clause(&self) -> OdooResult<SQL> {
        let state = self.lock();
        let mut parts: Vec<SqlArg> = Vec::with_capacity(state.joins.len());
        for (alias, join) in state.joins.iter() {
            let from_table = _sql_from_table(alias, join.table.clone())?;
            if join.kind.is_truthy() {
                parts.push(SqlArg::Sql(SQL::format(
                    "%s %s ON (%s)",
                    [
                        SqlArg::Sql(join.kind.clone()),
                        SqlArg::Sql(from_table),
                        SqlArg::Sql(join.condition.clone()),
                    ],
                )?));
            } else {
                // first table
                parts.push(SqlArg::Sql(from_table));
            }
        }
        drop(state);
        SQL::new(" ")?.join(parts)
    }

    /// The WHERE condition of the query, without the WHERE keyword
    /// (`query.where_clause`).
    pub fn where_clause(&self) -> OdooResult<SQL> {
        let clauses = self.lock().where_clauses.clone();
        SQL::new(" AND ")?.join(clauses.into_iter().map(SqlArg::Sql))
    }

    /// Whether the query is known to return nothing (`query.is_empty()`).
    pub fn is_empty(&self) -> bool {
        self.memoized_ids().is_some_and(|ids| ids.is_empty())
    }

    /// The SQL expression of the main table's `id` column: the default
    /// SELECT clause.
    fn table_id(&self) -> OdooResult<SQL> {
        self.table().id()
    }

    /// Return the SELECT query as an [`SQL`] object (`query.select`).
    pub fn select(&self, args: &[SQL]) -> OdooResult<SQL> {
        let empty = sql_empty()?;
        let select_clause = if args.is_empty() {
            self.table_id()?
        } else {
            SQL::new(", ")?.join(args.iter().cloned().map(SqlArg::Sql))?
        };
        let state = self.lock();
        let where_clause = if state.where_clauses.is_empty() {
            empty.clone()
        } else {
            SQL::format(" WHERE %s", [SqlArg::Sql(state_where(&state)?)])?
        };
        let groupby = match &state.groupby {
            Some(g) => SQL::format(" GROUP BY %s", [SqlArg::Sql(g.clone())])?,
            None => empty.clone(),
        };
        let having = match &state.having {
            Some(h) => SQL::format(" HAVING %s", [SqlArg::Sql(h.clone())])?,
            None => empty.clone(),
        };
        let order = match &state.order {
            Some(o) => SQL::format(" ORDER BY %s", [SqlArg::Sql(o.clone())])?,
            None => empty.clone(),
        };
        let limit = match state.limit {
            Some(limit) => SQL::new(format!(" LIMIT {limit}"))?,
            None => empty.clone(),
        };
        let offset = match state.offset {
            // Python: `if self.offset` — an offset of 0 renders nothing
            Some(offset) if offset != 0 => SQL::new(format!(" OFFSET {offset}"))?,
            _ => empty.clone(),
        };
        drop(state);
        SQL::format(
            "%s%s%s%s%s%s%s%s",
            [
                SqlArg::Sql(SQL::format("SELECT %s", [SqlArg::Sql(select_clause)])?),
                SqlArg::Sql(SQL::format(" FROM %s", [SqlArg::Sql(self.from_clause()?)])?),
                SqlArg::Sql(where_clause),
                SqlArg::Sql(groupby),
                SqlArg::Sql(having),
                SqlArg::Sql(order),
                SqlArg::Sql(limit),
                SqlArg::Sql(offset),
            ],
        )
    }

    /// Similar to [`Query::select`], but for sub-queries (`query.subselect`):
    /// this one avoids the ORDER BY clause when possible, and includes
    /// parentheses around the subquery.
    pub fn subselect(&self, args: &[SQL]) -> OdooResult<SQL> {
        if args.is_empty() {
            if let Some(ids) = self.memoized_ids() {
                // inject the known result instead of the subquery
                if ids.is_empty() {
                    // in case we have nothing, we want to use a sub_query with
                    // no records, because an empty tuple leads to a syntax
                    // error, and a tuple containing just None creates issues
                    // for `NOT IN`
                    return SQL::new("(SELECT 1 WHERE FALSE)");
                }
                return SQL::format("%s", [SqlArg::Value(Value::from_vec(ids))]);
            }
        }

        if self.limit().is_some() || self.offset().is_some_and(|o| o != 0) {
            // in this case, the ORDER BY clause is necessary
            return SQL::format("(%s)", [SqlArg::Sql(self.select(args)?)]);
        }

        let empty = sql_empty()?;
        let select_clause = if args.is_empty() {
            self.table_id()?
        } else {
            SQL::new(", ")?.join(args.iter().cloned().map(SqlArg::Sql))?
        };
        let state = self.lock();
        let where_clause = if state.where_clauses.is_empty() {
            empty.clone()
        } else {
            SQL::format(" WHERE %s", [SqlArg::Sql(state_where(&state)?)])?
        };
        let groupby = match &state.groupby {
            Some(g) => SQL::format(" GROUP BY %s", [SqlArg::Sql(g.clone())])?,
            None => empty.clone(),
        };
        let having = match &state.having {
            Some(h) => SQL::format(" HAVING %s", [SqlArg::Sql(h.clone())])?,
            None => empty,
        };
        drop(state);
        SQL::format(
            "(%s%s%s%s%s)",
            [
                SqlArg::Sql(SQL::format("SELECT %s", [SqlArg::Sql(select_clause)])?),
                SqlArg::Sql(SQL::format(" FROM %s", [SqlArg::Sql(self.from_clause()?)])?),
                SqlArg::Sql(where_clause),
                SqlArg::Sql(groupby),
                SqlArg::Sql(having),
            ],
        )
    }

    /// Return the result of [`Query::select`] as a tuple of ids
    /// (`query.get_result_ids`). The result is memoized for future use, which
    /// avoids making the same query twice.
    pub async fn get_result_ids(&self) -> OdooResult<Vec<i64>> {
        if let Some(ids) = self.memoized_ids() {
            return Ok(ids);
        }
        let sql = self.select(&[])?;
        let model = self
            .model()
            .ok_or_else(|| OdooError::internal(format!("cannot run {sql} without a model")))?;
        let rows = model.env().execute_query(&sql).await?;
        Ok(rows
            .iter()
            .filter_map(|row| row.first().and_then(odoo::Value::as_i64))
            .collect())
    }

    /// Set up the query to return the lines given by ``ids``
    /// (`query.set_result_ids`). The parameter ``ordered`` tells whether the
    /// query must be ordered to match exactly the sequence ``ids``.
    pub fn set_result_ids(&self, ids: impl IntoIterator<Item = i64>, ordered: bool) -> OdooResult<()> {
        {
            let state = self.lock();
            if state.joins.len() > 1
                || !state.where_clauses.is_empty()
                || state.limit.is_some()
                || state.offset.is_some_and(|o| o != 0)
            {
                return Err(OdooError::internal(
                    "Method set_result_ids() can only be called on a virgin Query",
                ));
            }
        }
        let ids: Vec<i64> = ids.into_iter().collect();
        if ids.is_empty() {
            self.add_where(SQL::new("FALSE")?)?;
        } else if ordered {
            // This guarantees that self.select() returns the results in the
            // expected order of ids:
            //   SELECT "stuff".id
            //   FROM "stuff"
            //   JOIN (SELECT * FROM unnest(%s) WITH ORDINALITY) AS "stuff__ids"
            //       ON ("stuff"."id" = "stuff__ids"."unnest")
            //   WHERE 1=1  -- some code uses the fact there is a WHERE to
            //              -- detect restrictions
            //   ORDER BY "stuff__ids"."ordinality"
            let table = self.table();
            let alias = table.make_alias("ids");
            let alias_name = alias.alias().to_string();
            self.add_join(
                "JOIN",
                alias_name.clone(),
                Some(TableOrName::Sql(SQL::format(
                    "(SELECT * FROM unnest(%s) WITH ORDINALITY)",
                    [SqlArg::Value(Value::from_vec(ids.clone()))],
                )?)),
                SQL::format(
                    "%s = %s",
                    [
                        SqlArg::Sql(table.id()?),
                        SqlArg::Sql(SQL::identifier_sub(&alias_name, "unnest")?),
                    ],
                )?,
            )?;
            self.add_where(SQL::new("1=1")?)?;
            self.set_order(Some(SQL::identifier_sub(&alias_name, "ordinality")?));
        } else {
            self.add_where(SQL::format(
                "%s IN %s",
                [SqlArg::Sql(self.table().id()?), SqlArg::Value(Value::from_vec(ids.clone()))],
            )?)?;
        }
        self.lock().ids = Some(ids);
        Ok(())
    }

    /// Return the number of records the query returns (`query.__len__`): a
    /// `SELECT COUNT(*)` on the query, or the memoized result's length.
    pub async fn len(&self) -> OdooResult<usize> {
        if let Some(ids) = self.memoized_ids() {
            return Ok(ids.len());
        }
        let sql = if self.limit().is_some() || self.offset().is_some_and(|o| o != 0) {
            // optimization: generate a SELECT FROM, and then count the rows
            SQL::format("SELECT COUNT(*) FROM (%s) t", [SqlArg::Sql(self.select(&[SQL::new("")?])?)])?
        } else {
            self.select(&[SQL::new("COUNT(*)")?])?
        };
        let model = self
            .model()
            .ok_or_else(|| OdooError::internal(format!("cannot run {sql} without a model")))?;
        let rows = model.env().execute_query(&sql).await?;
        Ok(rows
            .first()
            .and_then(|row| row.first())
            .and_then(odoo::Value::as_i64)
            .unwrap_or(0) as usize)
    }
}

impl std::fmt::Display for Query {
    /// `__str__`: `<Query: <select>>`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.select(&[]) {
            Ok(select) => write!(f, "<Query: {}>", select.sql_tuple().0),
            Err(err) => write!(f, "<Query: {err}>"),
        }
    }
}

/// The WHERE part of a state, without re-locking.
fn state_where(state: &QueryState) -> OdooResult<SQL> {
    SQL::new(" AND ")?.join(state.where_clauses.iter().cloned().map(SqlArg::Sql))
}

/// The `alias` argument of [`Query::add_join`].
pub enum JoinAlias {
    Name(String),
    Table(TableSQL),
}

/// Something convertible into a join alias.
pub trait IntoJoinAlias {
    fn into_join_alias(self) -> JoinAlias;
}

impl IntoJoinAlias for String {
    fn into_join_alias(self) -> JoinAlias {
        JoinAlias::Name(self)
    }
}

impl IntoJoinAlias for &str {
    fn into_join_alias(self) -> JoinAlias {
        JoinAlias::Name(self.to_string())
    }
}

impl IntoJoinAlias for TableSQL {
    fn into_join_alias(self) -> JoinAlias {
        JoinAlias::Table(self)
    }
}

/// The `table` argument of [`Query::add_join`].
pub enum TableOrName {
    Name(String),
    Sql(SQL),
}

impl TableOrName {
    fn into_sql(self) -> OdooResult<SQL> {
        match self {
            TableOrName::Name(name) => SQL::identifier(&name),
            TableOrName::Sql(sql) => Ok(sql),
        }
    }
}

impl From<&str> for TableOrName {
    fn from(name: &str) -> TableOrName {
        TableOrName::Name(name.to_string())
    }
}

impl From<String> for TableOrName {
    fn from(name: String) -> TableOrName {
        TableOrName::Name(name)
    }
}

impl From<SQL> for TableOrName {
    fn from(sql: SQL) -> TableOrName {
        TableOrName::Sql(sql)
    }
}

/// An alias of a table in a `Query` (`TableSQL`): it is an SQL identifier
/// ([`TableSQL::sql`]), bound to the query it came from and optionally to a
/// model. Asking for a field ([`TableSQL::get`]) gives the SQL of that field.
#[derive(Clone, Debug)]
pub struct TableSQL {
    alias: String,
    model: Option<Records>,
    query: Query,
    /// The `id` override of the `TableSQLId` returned by the many2many join
    /// with `only_ids=True` (fields_relational.py:1798): the relation column
    /// standing for `id`.
    id_column: Option<SQL>,
}

impl TableSQL {
    /// `TableSQL(alias, model, query)`.
    pub fn new(alias: String, model: Option<Records>, query: Query) -> TableSQL {
        TableSQL { alias, model, query, id_column: None }
    }

    /// The `TableSQLId` form: `id` resolves to ``column`` instead of the
    /// alias's `id` (fields_relational.py:1798).
    pub fn with_id_column(mut self, column: SQL) -> TableSQL {
        self.id_column = Some(column);
        self
    }

    /// The alias (`self._alias`).
    pub fn alias(&self) -> &str {
        &self.alias
    }

    /// The bound model (`self._model`).
    pub fn model(&self) -> Option<&Records> {
        self.model.as_ref()
    }

    /// The query the table belongs to (`self._query`).
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// The table as an SQL identifier (the inherited `SQL` identity:
    /// `SQL.identifier(self._alias)`).
    pub fn sql(&self) -> OdooResult<SQL> {
        SQL::identifier(&self.alias)
    }

    /// The `id` column of the table (`table.id`): the [`TableSQLId`] column
    /// when the table is a many2many relation alias, a [`FieldSQL`]
    /// expression when a model provides the field, a plain identifier
    /// otherwise.
    pub fn id(&self) -> OdooResult<SQL> {
        if let Some(column) = &self.id_column {
            return Ok(column.clone());
        }
        self.get("id")
    }

    /// The SQL of one field of the table (`table[field_name]`): a
    /// [`FieldSQL`] when a model provides the field, a plain qualified
    /// identifier otherwise.
    ///
    /// Python builds a `FieldSQL`, whose expression is `field.to_sql(table)`
    /// (query.py:330). The cases `FieldDef::to_sql` resolves without the
    /// environment (the relational expressions, a plain stored column) are
    /// answered here, synchronously; the related / company-dependent /
    /// access-checked ones need the async [`TableSQL::get_field_sql`], like
    /// every caller of `FieldDef::to_sql` (fields.py:1357).
    pub fn get(&self, field_name: &str) -> OdooResult<SQL> {
        match self.model.as_ref().and_then(|model| model.class().field(field_name)) {
            Some(field) => {
                let compute_sql = field.has_compute_sql();
                if compute_sql
                    || field.store != Some(true)
                    || field.column_type().is_none()
                    || field.company_dependent
                {
                    // Python: check_field_access + the related traversal / the
                    // company-dependent COALESCE — async in the port (the
                    // relational to_sql may join); use `get_field_sql`
                    todo!("TODO(port): orm/query.py:330 TableSQL::get sync path cannot run Field.to_sql's async parts (related/company-dependent/access check); use TableSQL::get_field_sql")
                }
                // Python: SQL.identifier(table._alias, self.name) — the stored
                // column (the port's SQL carries no to_flush)
                SQL::identifier_sub(&self.alias, field_name)
            }
            None => SQL::identifier_sub(&self.alias, field_name),
        }
    }

    /// The full `TableSQL.__getitem__` (query.py:330): the expression of
    /// `FieldDef::to_sql` — the async form of [`TableSQL::get`].
    pub async fn get_field_sql(&self, field_name: &str) -> OdooResult<SQL> {
        match self.model.as_ref().and_then(|model| model.class().field(field_name)) {
            Some(field) => crate::models_search::field_to_sql(field, self).await,
            None => SQL::identifier_sub(&self.alias, field_name),
        }
    }

    /// Bind a model to a new instance (`TableSQL._with_model`).
    pub fn with_model(&self, model: Records) -> TableSQL {
        TableSQL::new(self.alias.clone(), Some(model), self.query.clone())
    }

    /// Like [`TableSQL::with_model`], just sudo the existing model
    /// (`TableSQL._sudo`).
    pub fn sudo(&self, flag: bool) -> TableSQL {
        match self.model.as_ref() {
            Some(model) if model.env().su() != flag => self.with_model(model.sudo(flag)),
            _ => self.clone(),
        }
    }

    /// Generate a new table/alias using this as source
    /// (`TableSQL._make_alias`).
    pub fn make_alias(&self, link: &str) -> TableSQL {
        TableSQL::new(_generate_table_alias(&self.alias, link), self.model.clone(), self.query.clone())
    }

    /// `table.a.b.c`: a dotted path on the table (the `FieldSQL` attribute
    /// chains of query.py). Every step but the last joins the comodel of its
    /// field (`LEFT JOIN`, the `Field.join` default), the last step is the
    /// field itself.
    pub async fn get_path_sql(&self, path: &str) -> OdooResult<SQL> {
        let mut steps = path.split('.');
        let Some(mut field_name) = steps.next() else {
            return Err(OdooError::internal(format!("Invalid field {path:?}")));
        };
        let mut table = self.clone();
        for next in steps {
            table = table.join_field(field_name).await?;
            field_name = next;
        }
        table.get_field_sql(field_name).await
    }

    /// A token standing for this table in the arguments of a dynamic call —
    /// Python passes the `TableSQL` itself (`compute_sql='_compute_sql_x'`,
    /// whose method takes `(self, table)`); a `TableSQL` is not a `Value`.
    /// The method takes the table back with [`TableSQL::from_token`], the
    /// caller releases the token with [`TableSQL::release_token`].
    pub fn to_token(&self) -> OdooResult<Value> {
        let mut tokens = table_tokens().lock().map_err(|_| OdooError::internal("the table token registry is poisoned"))?;
        tokens.0 += 1;
        let number = tokens.0;
        tokens.1.insert(number, self.clone());
        let mut token = Object::new();
        token.insert(TABLE_TOKEN_KEY.to_string(), Value::Int(number));
        Ok(Value::Object(token))
    }

    /// The table a token stands for ([`TableSQL::to_token`]).
    pub fn from_token(value: &Value) -> OdooResult<TableSQL> {
        let number = match value {
            Value::Object(object) => object.get(TABLE_TOKEN_KEY).and_then(Value::as_i64),
            _ => None,
        }
        .ok_or_else(|| OdooError::internal(format!("expected a table token, got {}", value.type_name())))?;
        let tokens = table_tokens().lock().map_err(|_| OdooError::internal("the table token registry is poisoned"))?;
        tokens.1.get(&number).cloned().ok_or_else(|| OdooError::internal("unknown table token"))
    }

    /// Forget a token once its call is over ([`TableSQL::to_token`]).
    pub fn release_token(value: &Value) {
        if let Some(number) = match value {
            Value::Object(object) => object.get(TABLE_TOKEN_KEY).and_then(Value::as_i64),
            _ => None,
        } {
            if let Ok(mut tokens) = table_tokens().lock() {
                tokens.1.remove(&number);
            }
        }
    }
}

impl Query {
    /// Whether two handles share the same query (Python: `a is b`).
    pub fn ptr_eq(&self, other: &Query) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    /// A token standing for this query in the result of a dynamic call —
    /// Python returns the `Query` object itself (`_search`, the search methods
    /// with `[('id', 'in', query)]`); a `Query` is not a `Value`. The caller
    /// takes the query back with [`Query::from_token`]. A token stays valid
    /// while the query lives somewhere (in a condition value) and is swept
    /// once many unused tokens pile up.
    pub fn to_token(&self) -> Value {
        let mut tokens = query_tokens().lock().unwrap_or_else(|e| e.into_inner());
        if tokens.1.len() >= QUERY_TOKEN_SWEEP {
            sweep_query_tokens(&mut tokens);
        }
        tokens.0 += 1;
        let number = tokens.0;
        tokens.1.insert(number, self.clone());
        let mut token = Object::new();
        token.insert(QUERY_TOKEN_KEY.to_string(), Value::Int(number));
        Value::Object(token)
    }

    /// Whether the value is a query token ([`Query::to_token`]).
    pub fn is_token(value: &Value) -> bool {
        matches!(value, Value::Object(object) if object.contains_key(QUERY_TOKEN_KEY))
    }

    /// The query a token stands for ([`Query::to_token`]), `None` if the
    /// value is not a token or its query was swept.
    pub fn from_token(value: &Value) -> Option<Query> {
        let number = match value {
            Value::Object(object) => object.get(QUERY_TOKEN_KEY).and_then(Value::as_i64),
            _ => None,
        }?;
        query_tokens().lock().unwrap_or_else(|e| e.into_inner()).1.get(&number).cloned()
    }

    /// Forget a token (its query lives on wherever it was taken).
    pub fn release_token(value: &Value) {
        if let Some(number) = match value {
            Value::Object(object) => object.get(QUERY_TOKEN_KEY).and_then(Value::as_i64),
            _ => None,
        } {
            query_tokens().lock().unwrap_or_else(|e| e.into_inner()).1.remove(&number);
        }
    }
}

impl TableSQL {
    /// Join a table (`TableSQL._join`): given a field, use its `Field.join`
    /// to join to another model (query.py:368).
    pub async fn join_field(&self, field_name: &str) -> OdooResult<TableSQL> {
        let Some(model) = self.model.as_ref() else {
            return Err(OdooError::internal(format!(
                "Cannot TableSQL({:?}, -)._join() without a model",
                self.alias
            )));
        };
        match model.class().field(field_name) {
            Some(field) => {
                // Python: `field.join(self, **kw)` — the callers pass no
                // keyword, so the per-type default `kind='LEFT JOIN'` holds
                crate::models_search::field_join(field, self, "LEFT JOIN").await
            }
            None => Err(OdooError::internal(format!(
                "Invalid field {field_name:?} on model {:?}",
                model.model_name()
            ))),
        }
    }
}

impl std::fmt::Display for TableSQL {
    /// `__repr__`: `TableSQL('alias', 'model', <query>)`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let model = match self.model.as_ref() {
            Some(model) => model.model_name().to_string(),
            None => "-".to_string(),
        };
        write!(f, "TableSQL({:?}, {model}, {self:?})", self.alias)
    }
}

/// An SQL object that represents the expression of a field (`FieldSQL`).
/// Accessing a property builds the SQL for that property of the field.
#[derive(Clone, Debug)]
pub struct FieldSQL {
    /// The generated SQL expression (`field.to_sql(table)`).
    expression: SQL,
    /// The table the expression was generated for (`self._table`).
    table: TableSQL,
    /// The field the expression was generated for (`self._field`).
    field: FieldDef,
}

impl FieldSQL {
    /// `FieldSQL(table, field)`: generating the expression needs
    /// `FieldDef::to_sql` (unit orm-search); the port takes the
    /// already-generated expression.
    pub fn new(table: TableSQL, field: &FieldDef, expression: SQL) -> FieldSQL {
        FieldSQL { table, field: field.clone(), expression }
    }

    /// The table the expression was generated for.
    pub fn table(&self) -> &TableSQL {
        &self.table
    }

    /// The field.
    pub fn field(&self) -> &FieldDef {
        &self.field
    }

    /// The expression as an [`SQL`] (the inherited `_sql_tuple`).
    pub fn sql(&self) -> SQL {
        self.expression.clone()
    }

    /// The SQL of one property of the field (`field_sql[name]`, query.py:391):
    /// `field.property_to_sql(self, name)`. The m2o property joins the comodel
    /// in the port, so this is `async` (see the orm-search status file).
    pub async fn property(&self, name: &str) -> OdooResult<SQL> {
        crate::models_search::property_to_sql(&self.field, self, name).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc as StdArc;

    fn query() -> Query {
        Query::from_table("res_users", SQL::identifier("res_users").unwrap()).unwrap()
    }

    /// The environment/recordset used by the model-bound tests.
    fn partner_recs() -> Records {
        let mut registry = Registry::init("query_test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        // set up like the registry composition does (`Field.store` defaults
        // to True, a plain stored column)
        let mut name = FieldDef::char("name");
        name.setup_attrs("res.partner", "name");
        class.fields.insert("name".into(), name);
        registry.models.insert("res.partner".into(), StdArc::new(class));
        let registry = StdArc::new(registry);
        let env = Environment::detached(StdArc::clone(&registry));
        env.model("res.partner")
    }

    #[test]
    fn generate_table_alias() {
        assert_eq!(_generate_table_alias("res_users", "parent_id"), "res_users__parent_id");
        // over 63 characters: shortcut by make_identifier
        let long = _generate_table_alias(&"a".repeat(60), "b");
        assert!(long.chars().count() <= 63);
        assert!(long.starts_with('a'));
    }

    #[test]
    fn sql_from_table() {
        let table = SQL::identifier("res_users").unwrap();
        // same identifier: no AS
        assert_eq!(_sql_from_table("res_users", table.clone()).unwrap().sql_tuple().0, "\"res_users\"");
        // different: alias it
        assert_eq!(
            _sql_from_table("res_users__partner", table).unwrap().sql_tuple().0,
            "\"res_users\" AS \"res_users__partner\""
        );
    }

    #[test]
    fn from_and_where_clauses() {
        // a model with an explicit `_table_sql` (account.root: SQL('(0)'))
        let mut registry = Registry::init("query_test_db_table_sql", Vec::new());
        let class = ModelClass::new("account.root", ModelMeta::new("account.root").auto(false).table_sql("(0)"));
        registry.set_model("account.root", StdArc::new(class));
        let recs = Environment::detached(StdArc::new(registry)).model("account.root");
        let q = Query::new(Some(&recs), None, None).unwrap();
        assert_eq!(q.from_clause().unwrap().sql_tuple().0, "(0) AS \"account_root\"");
        assert_eq!(recs.class().table(), "account_root");

        let q = query();
        assert_eq!(q.from_clause().unwrap().sql_tuple().0, "\"res_users\"");
        assert!(!q.where_clause().unwrap().is_truthy());
        q.add_where(SQL::new("\"res_users\".active").unwrap()).unwrap();
        q.add_where(SQL::format("\"res_users\".id IN %s", [SqlArg::Value(v!([1, 2]))]).unwrap()).unwrap();
        assert_eq!(
            q.where_clause().unwrap().sql_tuple().0,
            "\"res_users\".active AND \"res_users\".id IN %s"
        );
        assert_eq!(q.from_clause().unwrap().sql_tuple().0, "\"res_users\"");
    }

    #[test]
    fn joins() {
        let q = query();
        let rhs = q.left_join("res_users", "partner_id", "res_partner", "id", "partner_id").unwrap();
        assert_eq!(rhs, "res_users__partner_id");
        assert_eq!(
            q.from_clause().unwrap().sql_tuple().0,
            "\"res_users\" LEFT JOIN \"res_partner\" AS \"res_users__partner_id\" \
             ON (\"res_users\".\"partner_id\" = \"res_users__partner_id\".\"id\")"
        );
        // same alias with a different condition: refused
        let err = q
            .add_join("LEFT JOIN", rhs.clone(), Some(TableOrName::from("res_partner")), SQL::new("TRUE").unwrap())
            .unwrap_err();
        assert!(err.to_string().contains("Cannot change the JOIN condition"));
        // same table+condition with a stronger kind: the kind is upgraded
        let condition = SQL::format(
            "%s = %s",
            [
                SqlArg::Sql(SQL::identifier_sub("res_users", "partner_id").unwrap()),
                SqlArg::Sql(SQL::identifier_sub(&rhs, "id").unwrap()),
            ],
        )
        .unwrap();
        // adding the exact same join is a no-op
        q.add_join("LEFT JOIN", rhs.clone(), Some(TableOrName::from("res_partner")), condition.clone()).unwrap();
        assert!(q.from_clause().unwrap().sql_tuple().0.starts_with("\"res_users\" LEFT JOIN"));
        // upgrading to a plain JOIN keeps table and condition
        q.add_join("JOIN", rhs.clone(), Some(TableOrName::from("res_partner")), condition.clone()).unwrap();
        assert!(q.from_clause().unwrap().sql_tuple().0.starts_with("\"res_users\" JOIN \"res_partner\""));
        // invalid kind
        assert!(q.add_join("FULL JOIN", "x", Some(TableOrName::from("y")), SQL::new("TRUE").unwrap()).is_err());
    }

    #[test]
    fn select_and_subselect() {
        let q = query();
        q.add_where(SQL::new("\"res_users\".active").unwrap()).unwrap();
        assert_eq!(
            q.select(&[]).unwrap().sql_tuple().0,
            "SELECT \"res_users\".\"id\" FROM \"res_users\" WHERE \"res_users\".active"
        );
        assert_eq!(
            q.select(&[SQL::new("COUNT(*)").unwrap()]).unwrap().sql_tuple().0,
            "SELECT COUNT(*) FROM \"res_users\" WHERE \"res_users\".active"
        );
        assert_eq!(
            q.subselect(&[]).unwrap().sql_tuple().0,
            "(SELECT \"res_users\".\"id\" FROM \"res_users\" WHERE \"res_users\".active)"
        );
        // limit/offset render, and force the ORDER BY in subselect
        q.set_limit(Some(10));
        q.set_order(Some(SQL::new("\"res_users\".id").unwrap()));
        assert!(q.select(&[]).unwrap().sql_tuple().0.ends_with("LIMIT 10"));
        let sub = q.subselect(&[]).unwrap().sql_tuple().0;
        assert!(sub.starts_with('('));
        assert!(sub.contains("ORDER BY"));
        // OFFSET 0 renders nothing
        let q2 = query();
        q2.set_offset(Some(0));
        assert!(!q2.select(&[]).unwrap().sql_tuple().0.contains("OFFSET"));
        // LIMIT 0 does render
        let q3 = query();
        q3.set_limit(Some(0));
        assert!(q3.select(&[]).unwrap().sql_tuple().0.ends_with("LIMIT 0"));
    }

    #[test]
    fn set_result_ids_ordered() {
        let q = query();
        q.set_result_ids([3, 1, 2], true).unwrap();
        assert!(!q.is_empty());
        let sql = q.select(&[]).unwrap().sql_tuple().0;
        assert!(sql.contains("JOIN (SELECT * FROM unnest(%s) WITH ORDINALITY) AS \"res_users__ids\""));
        assert!(sql.contains("WHERE 1=1"));
        assert!(sql.contains("ORDER BY \"res_users__ids\".\"ordinality\""));
        // only on a virgin query
        assert!(q.set_result_ids([1], true).is_err());
    }

    #[test]
    fn set_result_ids_unordered_and_empty() {
        let q = query();
        q.set_result_ids([3, 1], false).unwrap();
        assert!(q.select(&[]).unwrap().sql_tuple().0.contains("WHERE \"res_users\".\"id\" IN %s"));

        let empty = query();
        empty.set_result_ids(Vec::<i64>::new(), false).unwrap();
        assert!(empty.is_empty());
        // empty: injected in subselect as SELECT 1 WHERE FALSE
        assert_eq!(empty.subselect(&[]).unwrap().sql_tuple().0, "(SELECT 1 WHERE FALSE)");

        // non-empty memoized ids: injected as a tuple parameter
        let q3 = query();
        q3.set_result_ids([7, 8], false).unwrap();
        let sub = q3.subselect(&[]).unwrap();
        assert_eq!(sub.sql_tuple().0, "%s");
        assert_eq!(sub.sql_tuple().1, vec![v!([7, 8])]);
    }

    #[test]
    fn table_and_make_alias() {
        let q = query();
        let table = q.table();
        assert_eq!(table.alias(), "res_users");
        let other = table.make_alias("ids");
        assert_eq!(other.alias(), "res_users__ids");
        // model-less table: fields are plain qualified identifiers
        assert_eq!(table.id().unwrap().sql_tuple().0, "\"res_users\".\"id\"");
        assert_eq!(table.get("name").unwrap().sql_tuple().0, "\"res_users\".\"name\"");
        assert_eq!(other.query().model(), None);
    }

    #[test]
    fn table_with_a_model() {
        let recs = partner_recs();
        let q = Query::new(Some(&recs), None, None).unwrap();
        assert_eq!(q.model().as_ref().unwrap().model_name(), "res.partner");
        let table = q.table();
        assert_eq!(table.alias(), "res_partner");
        assert_eq!(table.model().unwrap().model_name(), "res.partner");
        // a stored column field: the same expression `Field.to_sql` gives
        // (SQL.identifier(alias, name))
        assert_eq!(table.get("name").unwrap().sql_tuple().0, "\"res_partner\".\"name\"");
        // unknown field: plain qualified identifier
        assert_eq!(table.get("nope").unwrap().sql_tuple().0, "\"res_partner\".\"nope\"");
        // the FROM table comes from the model's table name
        assert_eq!(q.from_clause().unwrap().sql_tuple().0, "\"res_partner\"");
        // sudo of the table follows the model's sudo
        let sudo_table = table.sudo(true);
        assert!(sudo_table.model().unwrap().env().su());
    }

    #[test]
    fn query_display() {
        let q = query();
        q.add_where(SQL::new("TRUE").unwrap()).unwrap();
        let text = format!("{q}");
        assert!(text.starts_with("<Query: SELECT"), "{text}");
    }

    /// `alias in query._joins` (`has_join`); `join_kind` answers for a joined
    /// alias and errors on an unknown one — without deadlocking on the lock
    /// its error message used to take again through `Display`.
    #[test]
    fn join_kind_and_has_join() {
        let q = query();
        // the FROM table is in the joins, with no join kind
        assert!(q.has_join("res_users"));
        assert_eq!(q.join_kind("res_users").unwrap(), None);
        q.join("res_users", "id", "res_partner", "id", "partner_id").unwrap();
        let alias = _generate_table_alias("res_users", "partner_id");
        assert!(q.has_join(&alias));
        assert_eq!(q.join_kind(&alias).unwrap().map(|kind| kind.sql_tuple().0), Some("JOIN".to_string()));
        // an unknown alias: an error, not a hang
        assert!(!q.has_join("nope"));
        let error = q.join_kind("nope").unwrap_err().to_string();
        assert!(error.contains("Alias \"nope\" not in"), "{error}");
    }

    /// A search method returns its `Query` as a token; the caller takes the
    /// same query back, a plain value is not a token, an unknown token is
    /// `None`.
    #[test]
    fn query_token_round_trip() {
        let q = query();
        q.add_where(SQL::new("\"res_users\".active").unwrap()).unwrap();
        let token = q.to_token();
        assert!(Query::is_token(&token));
        let taken = Query::from_token(&token).expect("the token resolves");
        // the same query, not a copy: a clause added to one shows on the other
        taken.add_where(SQL::new("FALSE").unwrap()).unwrap();
        assert_eq!(q.where_clause().unwrap().sql_tuple().0, "\"res_users\".active AND FALSE");
        Query::release_token(&token);
        assert!(Query::from_token(&token).is_none());
        assert!(!Query::is_token(&v!({"id": 1})));
        assert!(Query::from_token(&Value::from("SELECT id FROM res_users")).is_none());
    }

    /// Unused tokens are swept once many pile up (the most recent ones and
    /// the ones whose query is held elsewhere stay).
    #[test]
    fn query_token_sweep() {
        let held = query();
        let held_token = held.to_token();
        let held_query = Query::from_token(&held_token).expect("the token resolves");
        let old_token = query().to_token();
        assert!(Query::from_token(&old_token).is_some());
        for _ in 0..QUERY_TOKEN_SWEEP {
            query().to_token();
        }
        // the held query stays resolvable, the unused old one is gone
        assert!(Query::from_token(&held_token).is_some());
        assert!(Query::from_token(&old_token).is_none());
        let live = query_tokens().lock().unwrap().1.len();
        assert!(live <= QUERY_TOKEN_SWEEP, "{live} tokens live");
        drop(held_query);
    }
}
