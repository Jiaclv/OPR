//! Port of `odoo/orm/models.py` lines 118-129 and 1677-2377 — the read-group
//! side of `BaseModel` (unit: orm-search): `parse_read_group_spec`,
//! `_read_grouping_sets`, `read_group`, `_read_group`, `_read_group_select`,
//! `_read_group_groupby`, `_read_group_having`, `_read_group_orderby`,
//! `_read_group_empty_value`, `_read_group_postprocess_groupby`,
//! `_read_group_postprocess_aggregate` and `_read_group_expand_full`.
//!
//! Python returns recordsets for the relational groupby values; the port
//! returns their ids (a recordset cannot travel in a `Value`, contract §13)
//! — `read_group` decodes them to ids anyway (models.py:1975-1992).

use std::collections::HashMap;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

use odoo_tools::misc::unique;
use odoo_tools::sql::{SqlArg, SQL};

use crate::domains::Domain;
use crate::fields::{FieldArgs, FieldDef, FieldType};
use crate::method::{Method, Params, Ret};
use crate::query::{FieldSQL, Query, TableSQL};
use crate::records::Records;
use crate::utils::SQL_OPERATORS;

/// `regex_read_group_spec` (models.py:108): a `'field'`,
/// `'field.sub.path'` or `'field:agg'` / `'field.sub:granularity'`
/// specification of `_read_group`.
static REGEX_READ_GROUP_SPEC: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(\w+)(\.([\w\.]+))?(?::(\w+))?$").expect("regex_read_group_spec compiles"));

/// `parse_read_group_spec(spec)` (models.py:118): the triplet
/// `(field_name, sub_field_names, aggregate_or_granularity)` of a spec.
pub fn parse_read_group_spec(spec: &str) -> OdooResult<(String, Option<String>, Option<String>)> {
    let Some(match_) = REGEX_READ_GROUP_SPEC.captures(spec) else {
        return Err(OdooError::internal(format!(
            "Invalid aggregate/groupby specification {spec:?}.\n\
             - Valid aggregate specification looks like \"<field_name>:<agg>\" example: \"quantity:sum\".\n\
             - Valid groupby specification looks like \"<no_datish_field_name>\" or \
             \"<datish_field_name>:<granularity>\" example: \"date:month\" or \
             \"<properties_field_name>.<property>:<granularity>\"."
        )));
    };
    Ok((
        match_.get(1).expect("group 1").as_str().to_string(),
        match_.get(3).map(|m| m.as_str().to_string()),
        match_.get(4).map(|m| m.as_str().to_string()),
    ))
}

/// `READ_GROUP_AGGREGATE` (models.py:329): the SQL of a valid aggregation
/// function over a field expression.
fn read_group_aggregate(func: &str, table: &TableSQL, expr: SQL) -> OdooResult<SQL> {
    match func {
        "sum" => SQL::format("SUM(%s)", [SqlArg::Sql(expr)]),
        "avg" => SQL::format("AVG(%s)", [SqlArg::Sql(expr)]),
        "max" => SQL::format("MAX(%s)", [SqlArg::Sql(expr)]),
        "min" => SQL::format("MIN(%s)", [SqlArg::Sql(expr)]),
        "bool_and" => SQL::format("BOOL_AND(%s)", [SqlArg::Sql(expr)]),
        "bool_or" => SQL::format("BOOL_OR(%s)", [SqlArg::Sql(expr)]),
        "array_agg" | "recordset" => SQL::format(
            "ARRAY_AGG(%s ORDER BY %s)",
            [SqlArg::Sql(expr), SqlArg::Sql(table.id()?)],
        ),
        "array_agg_distinct" => SQL::format(
            "ARRAY_AGG(DISTINCT %s ORDER BY %s)",
            [SqlArg::Sql(expr.clone()), SqlArg::Sql(expr)],
        ),
        "count" => SQL::format("COUNT(%s)", [SqlArg::Sql(expr)]),
        "count_distinct" => SQL::format("COUNT(DISTINCT %s)", [SqlArg::Sql(expr)]),
        _ => Err(OdooError::internal(format!("Invalid aggregate method {func:?}"))),
    }
}

/// The aggregate functions that are not sensitive to duplicated rows
/// (models.py:1766-1768).
const DUPLICATION_INSENSITIVE_AGGREGATES: &[&str] = &[
    ":max",
    ":min",
    ":bool_and",
    ":bool_or",
    ":array_agg_distinct",
    ":recordset",
    ":count_distinct",
];

impl Records {
    //
    // `_read_grouping_sets` (models.py:1677).
    //

    /// `_read_grouping_sets(domain, grouping_sets, aggregates=(), order=None)`
    /// (models.py:1677): perform multiple aggregations with different
    /// groupings in a single query, using SQL `GROUPING SETS`.
    ///
    /// The result is one list of rows per grouping set; every row is a tuple
    /// value of the groupby values followed by the aggregates.
    pub async fn _read_grouping_sets(
        &self,
        domain: &Value,
        grouping_sets: &[Vec<String>],
        aggregates: &[String],
        order: Option<&str>,
    ) -> OdooResult<Vec<Vec<Value>>> {
        if grouping_sets.is_empty() {
            return Err(OdooError::internal("The 'grouping_sets' parameter cannot be empty."));
        }
        let mut aggregates: Vec<String> = aggregates.to_vec();
        let mut order = order.map(str::to_string);

        let query = self._search_domain(domain).await?;
        let mut result: Vec<Vec<Value>> = vec![Vec::new(); grouping_sets.len()];
        if query.is_empty() {
            return Ok(result);
        }

        // grouping_sets: [(a, b), (a), ()]
        // all_groupby_specs: (a, b)
        let all_groupby_specs: Vec<String> = unique(
            grouping_sets
                .iter()
                .flat_map(|groupby| groupby.iter().cloned())
                .collect::<Vec<_>>()
                .into_iter(),
        )
        .collect();

        // --- Many2many Special Handling ---
        let mut many2many_groupby_specs: Vec<String> = Vec::new();
        if grouping_sets.len() > 1 {
            // many2many logic only applies if we have multiple groupings
            for spec in &all_groupby_specs {
                if might_duplicate_rows(self, spec).await? {
                    many2many_groupby_specs.push(spec.clone());
                }
            }
        }

        let duplication_sensitive = aggregates.iter().any(|aggregate| {
            aggregate != "__count"
                && !DUPLICATION_INSENSITIVE_AGGREGATES
                    .iter()
                    .any(|suffix| aggregate.ends_with(suffix))
        });
        if !many2many_groupby_specs.is_empty() && duplication_sensitive {
            // The following logic is a recursive decomposition strategy: find
            // all combinations of M2M fields and create a sub-call for the
            // grouping sets that share that exact combination of M2M fields.
            let m2m_combinations = combinations_of_all_sizes(&many2many_groupby_specs);
            let mut grouping_sets_to_process: HashMap<usize, Vec<String>> =
                grouping_sets.iter().cloned().enumerate().collect();
            let mut batched_calls: Vec<(Vec<usize>, Vec<Vec<String>>)> = Vec::new();

            for m2m_comb in m2m_combinations {
                if grouping_sets_to_process.is_empty() {
                    break;
                }
                let mut sub_grouping_sets: Vec<Vec<String>> = Vec::new();
                let mut sub_result_indexes: Vec<usize> = Vec::new();
                let indexes: Vec<usize> = grouping_sets_to_process.keys().copied().collect();
                for i in indexes {
                    let groupby = grouping_sets_to_process[&i].clone();
                    if m2m_comb.iter().all(|m2m| groupby.contains(m2m)) {
                        sub_grouping_sets.push(groupby);
                        sub_result_indexes.push(i);
                        grouping_sets_to_process.remove(&i);
                    }
                }
                if !sub_grouping_sets.is_empty() {
                    batched_calls.push((sub_result_indexes, sub_grouping_sets));
                }
            }
            debug_assert!(
                grouping_sets_to_process.is_empty(),
                "every grouping set shares the empty m2m combination"
            );
            // If the problem was decomposed, make recursive calls and
            // assemble results.
            if batched_calls.len() > 1 {
                for (indexes, sub_grouping_sets) in batched_calls {
                    let mut sub_order_parts: Vec<&str> = Vec::new();
                    let all_sub_groupby: Vec<&String> =
                        sub_grouping_sets.iter().flat_map(|groupby| groupby.iter()).collect();
                    for order_part in (order.as_deref().unwrap_or_default()).split(',') {
                        let order_part = order_part.trim();
                        let starts_with_excluded = all_groupby_specs.iter().any(|spec| {
                            !all_sub_groupby.contains(&spec) && order_part.starts_with(spec.as_str())
                        });
                        if !starts_with_excluded {
                            sub_order_parts.push(order_part);
                        }
                    }
                    let sub_results = Box::pin(self._read_grouping_sets(
                        domain,
                        &sub_grouping_sets,
                        &aggregates,
                        Some(&sub_order_parts.join(",")),
                    ))
                    .await?;
                    for (index, subresult) in indexes.into_iter().zip(sub_results) {
                        result[index] = subresult;
                    }
                }
                return Ok(result);
            }
        } else if !many2many_groupby_specs.is_empty() && aggregates.iter().any(|a| a == "__count") {
            // Efficiently handle '__count' with M2M fields by using a distinct
            // count on 'id' (this is the very common case).
            aggregates = aggregates
                .iter()
                .map(|aggregate| {
                    if aggregate == "__count" {
                        "id:count_distinct".to_string()
                    } else {
                        aggregate.clone()
                    }
                })
                .collect();
            if let Some(order_str) = &mut order {
                *order_str = order_str.replace("__count", "id:count_distinct");
            }
        }

        // --- SQL Query Construction ---
        let table = query.table();
        let mut groupby_terms: IndexMap<String, SQL> = IndexMap::new();
        for spec in &all_groupby_specs {
            let sql = Box::pin(self._read_group_groupby(&table, spec)).await?;
            groupby_terms.insert(spec.clone(), sql);
        }
        let mut aggregates_terms: Vec<SQL> = Vec::new();
        for spec in &aggregates {
            aggregates_terms.push(self._read_group_select(&table, spec).await?);
        }
        let grouping_select_sql = if !groupby_terms.is_empty() {
            // GROUPING(a, b)
            let terms = unique(groupby_terms.values().cloned()).collect::<Vec<_>>();
            SQL::format(
                "GROUPING(%s)",
                [SqlArg::Sql(SQL::new(", ")?.join(terms.into_iter().map(SqlArg::Sql))?)],
            )?
        } else {
            // GROUPING() is invalid SQL, so we use the 0 as literal
            SQL::new("0")?
        };

        let mut select_args: Vec<SQL> = vec![grouping_select_sql];
        select_args.extend(groupby_terms.values().cloned());
        select_args.extend(aggregates_terms);

        // `_read_group_orderby` may change groupby_terms, so it must be
        // called before
        query.set_order(Some(self._read_group_orderby(&table, order.as_deref(), &mut groupby_terms).await?));
        // GROUPING SETS ((a, b), (a), ())
        let mut grouping_sets_sql: Vec<SQL> = Vec::new();
        for grouping_set in grouping_sets {
            let terms: Vec<SQL> = unique(
                grouping_set
                    .iter()
                    .filter_map(|spec| groupby_terms.get(spec).cloned())
                    .collect::<Vec<_>>()
                    .into_iter(),
            )
            .collect();
            grouping_sets_sql.push(SQL::format(
                "(%s)",
                [SqlArg::Sql(SQL::new(", ")?.join(terms.into_iter().map(SqlArg::Sql))?)],
            )?);
        }
        let unique_sets = unique(grouping_sets_sql).collect::<Vec<_>>();
        query.set_groupby(Some(SQL::format(
            "GROUPING SETS (%s)",
            [SqlArg::Sql(SQL::new(", ")?.join(unique_sets.into_iter().map(SqlArg::Sql))?)],
        )?));

        // row_values: [(GROUPING(...), a1, b1, aggregates...), ...]
        let row_values = self.env().execute_query(&query.select(&select_args)?).await?;

        if row_values.is_empty() {
            // shortcut
            return Ok(result);
        }

        // --- Result Post-Processing ---
        // The integer returned by GROUPING() maps each result row to the
        // grouping set(s) it belongs to; several grouping sets can share the
        // same bitmask, so one row may be dispatched to more than one of
        // them. {GROUPING bitmask: [(result index, column indexes), ...]}
        let mut mask_grouping_mapping: HashMap<i64, Vec<(usize, Vec<usize>)>> = HashMap::new();
        // The terms are reversed to match the PostgreSQL logic where the
        // bitmask is calculated from right to left (LSB first).
        let reversed_terms: Vec<SQL> = groupby_terms.values().cloned().rev().collect();
        let mut mask_sql_mapping: IndexMap<SQL, i64> = IndexMap::new();
        for (i, sql_groupby) in unique(reversed_terms.into_iter()).enumerate() {
            mask_sql_mapping.insert(sql_groupby, 1 << i);
        }

        for (result_index, groupby) in grouping_sets.iter().enumerate() {
            // E.g. GROUPING SET ((a, b), (a), ())
            // GROUPING(a, b): a and b included = 0, a included = 1,
            //                 b included = 2, none included = 3
            let sql_terms: Vec<&SQL> = groupby.iter().filter_map(|spec| groupby_terms.get(spec)).collect();
            let groupby_mask = mask_sql_mapping
                .iter()
                // each bit is 0 if the corresponding expression is included
                // in the grouping set, and 1 if it is not
                .filter(|(sql_term, _)| !sql_terms.contains(sql_term))
                .map(|(_, mask)| mask)
                .sum::<i64>();
            let mut indexes: Vec<usize> = groupby
                .iter()
                .map(|spec| all_groupby_specs.iter().position(|s| s == spec).expect("spec in all_groupby_specs"))
                .collect();
            indexes.extend(all_groupby_specs.len()..all_groupby_specs.len() + aggregates.len());
            mask_grouping_mapping.entry(groupby_mask).or_default().push((result_index, indexes));
        }

        // Transpose rows to columns for efficient, column-wise post-processing.
        let width = row_values.first().map(Vec::len).unwrap_or(0);
        let mut columns: Vec<Vec<Value>> = vec![Vec::with_capacity(row_values.len()); width];
        for row in &row_values {
            for (index, value) in row.iter().enumerate() {
                columns[index].push(value.clone());
            }
        }
        // The first column is the grouping mask
        let masks = std::mem::take(&mut columns[0]);
        let aggregates_start_index = all_groupby_specs.len() + 1;
        let mut processed: Vec<Vec<Value>> = Vec::with_capacity(width - 1);
        for (spec, column) in all_groupby_specs.iter().zip(columns[1..aggregates_start_index].iter()) {
            processed.push(self._read_group_postprocess_groupby(spec, column.clone()).await?);
        }
        for (spec, column) in aggregates.iter().zip(columns[aggregates_start_index..].iter()) {
            processed.push(self._read_group_postprocess_aggregate(spec, column.clone()).await?);
        }

        // result: [
        //   [(a1, b1, <aggregates>), (a2, b2, <aggregates>), ...],
        //   [(a1, <aggregates>), ...],
        //   [(<aggregates>)],
        // ]
        for (row_index, mask) in masks.into_iter().enumerate() {
            let mask = mask.as_i64().unwrap_or(0);
            let Some(entries) = mask_grouping_mapping.get(&mask) else {
                return Err(OdooError::internal(format!(
                    "GROUPING() mask {mask} does not match any grouping set"
                )));
            };
            for (result_index, indexes) in entries {
                let row = indexes.iter().map(|index| processed[*index][row_index].clone()).collect::<Vec<_>>();
                result[*result_index].push(Value::Tuple(row));
            }
        }
        Ok(result)
    }

    /// `read_group(domain, groupby=(), aggregates=(), having=(), offset=0,
    /// limit=None, order=None)` (models.py:1932): the aggregations specified
    /// by ``aggregates`` grouped by ``groupby``, as flat tuples of values.
    pub async fn read_group(
        &self,
        domain: &Value,
        groupby: &[String],
        aggregates: &[String],
        having: &[Value],
        offset: i64,
        limit: Option<i64>,
        order: Option<&str>,
    ) -> OdooResult<Vec<Value>> {
        // Python decodes the recordset values of the groupby/aggregates into
        // ids (models.py:1975-1992); the port already returns ids for the
        // relational values (contract §13), so there is nothing to decode.
        self._read_group(domain, groupby, aggregates, having, offset, limit, order)
            .await
    }

    /// `_read_group(domain, groupby=(), aggregates=(), having=(), offset=0,
    /// limit=None, order=None)` (models.py:1996): the aggregations specified
    /// by ``aggregates`` grouped by ``groupby``, as flat tuples of values.
    /// The relational groupby values are ids (Python: recordsets, see the
    /// module docs).
    pub async fn _read_group(
        &self,
        domain: &Value,
        groupby: &[String],
        aggregates: &[String],
        having: &[Value],
        offset: i64,
        limit: Option<i64>,
        order: Option<&str>,
    ) -> OdooResult<Vec<Value>> {
        let query = self._search_domain(domain).await?;
        if query.is_empty() {
            if groupby.is_empty() {
                // when there is no group, postgresql always return a row
                let mut row = Vec::new();
                for spec in groupby.iter().chain(aggregates.iter()) {
                    row.push(self._read_group_empty_value(spec).await?);
                }
                return Ok(vec![Value::Tuple(row)]);
            }
            return Ok(Vec::new());
        }

        query.set_limit(limit);
        query.set_offset(Some(offset));

        let table = query.table();
        let mut groupby_terms: IndexMap<String, SQL> = IndexMap::new();
        for spec in groupby {
            let sql = Box::pin(self._read_group_groupby(&table, spec)).await?;
            groupby_terms.insert(spec.clone(), sql);
        }
        let mut aggregates_terms: Vec<SQL> = Vec::new();
        for spec in aggregates {
            aggregates_terms.push(self._read_group_select(&table, spec).await?);
        }
        let mut select_args: Vec<SQL> = Vec::new();
        for spec in groupby {
            select_args.push(groupby_terms.get(spec).cloned().expect("spec in groupby_terms"));
        }
        select_args.extend(aggregates_terms);
        if !groupby_terms.is_empty() {
            query.set_order(Some(self._read_group_orderby(&table, order, &mut groupby_terms).await?));
            let terms = groupby_terms.values().cloned().collect::<Vec<_>>();
            query.set_groupby(Some(SQL::new(", ")?.join(terms.into_iter().map(SqlArg::Sql))?));
            query.set_having(Some(self._read_group_having(&table, having).await?));
        } else if select_args.is_empty() {
            return Err(OdooError::user("Need groupby or aggregates."));
        }

        // row_values: [(a1, b1, c1), (a2, b2, c2), ...]
        let row_values = self.env().execute_query(&query.select(&select_args)?).await?;

        if row_values.is_empty() {
            return Ok(Vec::new());
        }

        // post-process values column by column
        let width = row_values.first().map(Vec::len).unwrap_or(0);
        let mut columns: Vec<Vec<Value>> = vec![Vec::with_capacity(row_values.len()); width];
        for row in &row_values {
            for (index, value) in row.iter().enumerate() {
                columns[index].push(value.clone());
            }
        }
        let mut column_result: Vec<Vec<Value>> = Vec::new();
        for (spec, column) in groupby.iter().zip(columns.iter()) {
            column_result.push(self._read_group_postprocess_groupby(spec, column.clone()).await?);
        }
        for (spec, column) in aggregates.iter().zip(columns[groupby.len()..].iter()) {
            column_result.push(self._read_group_postprocess_aggregate(spec, column.clone()).await?);
        }

        // return [(a1, b1, c1), (a2, b2, c2), ...]
        let mut rows = Vec::with_capacity(column_result.first().map(Vec::len).unwrap_or(0));
        for row_index in 0..column_result.first().map(Vec::len).unwrap_or(0) {
            let row = column_result.iter().map(|column| column[row_index].clone()).collect::<Vec<_>>();
            rows.push(Value::Tuple(row));
        }
        Ok(rows)
    }

    //
    // The spec-to-SQL helpers (models.py:2087-2291).
    //

    /// `_read_group_select(table, aggregate_spec)` (models.py:2087): the SQL
    /// expression of the given aggregation. The fields used in the aggregate
    /// are checked for read access.
    pub async fn _read_group_select(&self, table: &TableSQL, aggregate_spec: &str) -> OdooResult<SQL> {
        if aggregate_spec == "__count" {
            return SQL::new("COUNT(*)");
        }

        let (fname, property_name, func) = parse_read_group_spec(aggregate_spec)?;

        if property_name.is_some() {
            return Err(OdooError::internal(format!(
                "Invalid {aggregate_spec:?}, this dot notation is not supported"
            )));
        }

        let Some(field) = self.class().field(&fname) else {
            return Err(OdooError::internal(format!(
                "Invalid field {fname:?} on model {:?} for {aggregate_spec:?}.",
                self.model_name()
            )));
        };
        let Some(func) = func else {
            return Err(OdooError::internal(format!("Aggregate method is mandatory for {fname:?}")));
        };

        // Python: table._with_model(table._model.with_context(
        //     _generating_sql_for_fields=True)) — the access checks of the
        // field SQL are relaxed while generating SQL for the fields.
        let table = match table.model() {
            Some(model) => table.with_model(model.with_context(vals! {"_generating_sql_for_fields": true})),
            None => table.clone(),
        };

        if func == "sum_currency" {
            if field.ty != FieldType::Monetary {
                return Err(OdooError::internal(format!(
                    "Aggregator \"sum_currency\" only works on currency field for {fname:?}"
                )));
            }
            let _currency_field_name = currency_field_of(field);
            // Python: rate_sql = self.env['res.currency']._current_rate_sql(
            //     table, currency_field_name) — the method returns an SQL
            // object, which cannot travel through `call`.
            todo!("TODO(port): models.py:2112 uses res.currency._current_rate_sql (unit base-res-currency; returns an SQL object, needs a Rust-side contract)")
        }

        if !matches!(
            func.as_str(),
            "sum" | "avg"
                | "max"
                | "min"
                | "bool_and"
                | "bool_or"
                | "array_agg"
                | "array_agg_distinct"
                | "recordset"
                | "count"
                | "count_distinct"
        ) {
            return Err(OdooError::internal(format!(
                "Invalid aggregate method {func:?} for {aggregate_spec:?}."
            )));
        }

        if func == "recordset" && !(field.ty.is_relational() || fname == "id") {
            return Err(OdooError::internal(format!(
                "Aggregate method {func:?} can be only used on relational field (or id) (for {aggregate_spec:?})."
            )));
        }

        let sql_field = field_to_sql_of(field, &table).await?;
        read_group_aggregate(&func, &table, sql_field)
    }

    /// `_read_group_groupby(table, groupby_spec)` (models.py:2124): the SQL
    /// expression of the given groupby element. The fields used in the
    /// groupby are checked for read access.
    pub async fn _read_group_groupby(&self, table: &TableSQL, groupby_spec: &str) -> OdooResult<SQL> {
        let (fname, seq_fnames, granularity) = parse_read_group_spec(groupby_spec)?;

        debug_assert!(
            table.model().map(|model| model.model_name()) == Some(self.model_name()),
            "the table is the one of this model"
        );
        let Some(field) = self.class().field(&fname) else {
            return Err(OdooError::internal(format!(
                "Invalid field {fname:?} on model {:?}",
                self.model_name()
            )));
        };
        let table = match table.model() {
            Some(model) => table.with_model(model.with_context(vals! {"_generating_sql_for_fields": true})),
            None => table.clone(),
        };

        if field.ty == FieldType::Properties {
            // Python: `sql_expr = table[fname][seq_fnames]` — the property SQL
            // (`fields_properties::property_to_sql`; `get_property_definition`
            // is landed and called through the chain)
            let fname_field_sql = field_to_sql_of(field, &table).await?;
            let field_sql = FieldSQL::new(table.clone(), field, fname_field_sql);
            let sql_expr =
                crate::fields_properties::property_to_sql(field, &field_sql, &seq_fnames.unwrap_or_default()).await?;
            if granularity.is_none() {
                return Ok(sql_expr);
            }
            // Python: `sql_expr[granularity]` — only a date/datetime property
            // carries the granularity accessor (`SQLWithProperty`); the plain
            // SQL result has no subscript (a `TypeError` in Python, refused as
            // an invalid granularity). The date/datetime branch of
            // `property_to_sql` does not return `SQLWithProperty` yet.
            todo!("TODO(port): models.py:2140 property groupby granularity needs SQLWithProperty, which fields_properties::property_to_sql does not return yet (fields_properties.py:772)")
        } else if let Some(seq_fnames) = &seq_fnames {
            if field.ty != FieldType::Many2one {
                return Err(OdooError::internal(format!(
                    "Only many2one path is accepted for the {groupby_spec:?} groupby spec"
                )));
            }

            let cotable = crate::models_search::field_join(field, &table, "LEFT JOIN").await?;
            let comodel = cotable
                .model()
                .cloned()
                .ok_or_else(|| OdooError::internal("the joined table has no model"))?;
            let spec = match &granularity {
                Some(granularity) => format!("{seq_fnames}:{granularity}"),
                None => seq_fnames.clone(),
            };
            // the recursion needs boxing (an async fn cannot recurse)
            Box::pin(comodel._read_group_groupby(&cotable, &spec)).await
        } else {
            let sql_expr;
            let mut granularity = granularity;
            if field.ty == FieldType::Many2many {
                // Python: `field.join(table, only_ids=True).id`
                let rel_table = crate::models_search::field_join_only_ids(field, &table, "LEFT JOIN").await?;
                sql_expr = rel_table.id()?;
            } else if field.ty == FieldType::Datetime || field.ty == FieldType::Date {
                let Some(gran) = granularity.clone() else {
                    return Err(OdooError::internal(format!(
                        "Granularity not set on a date(time) field: {groupby_spec:?}"
                    )));
                };
                let fname_field_sql = field_to_sql_of(field, &table).await?;
                let field_sql = FieldSQL::new(table.clone(), field, fname_field_sql);
                sql_expr = crate::models_search::property_to_sql(field, &field_sql, &gran).await?;
                granularity = None;
            } else if field.ty == FieldType::Boolean {
                let sql_field = field_to_sql_of(field, &table).await?;
                sql_expr = SQL::format("COALESCE(%s, FALSE)", [SqlArg::Sql(sql_field)])?;
            } else {
                sql_expr = field_to_sql_of(field, &table).await?;
            }

            if let Some(granularity) = granularity {
                return Err(OdooError::internal(format!(
                    "Granularity set on a no-datetime field or property: {groupby_spec:?} (granularity \
                     {granularity:?})"
                )));
            }
            Ok(sql_expr)
        }
    }

    /// `_read_group_having(table, having_domain)` (models.py:2173): the SQL
    /// expression corresponding to the having domain.
    pub async fn _read_group_having(&self, table: &TableSQL, having_domain: &[Value]) -> OdooResult<SQL> {
        if having_domain.is_empty() {
            return SQL::new("");
        }

        let mut stack: Vec<SQL> = Vec::new();
        const SUPPORTED: &[&str] = &["in", "not in", "<", ">", "<=", ">=", "=", "!="];
        for item in having_domain.iter().rev() {
            let item_str = item.as_str();
            if item_str == Some("!") {
                let last = stack.pop().expect("a value for '!'");
                stack.push(SQL::format("(NOT %s)", [SqlArg::Sql(last)])?);
            } else if item_str == Some("&") {
                let (b, a) = (stack.pop().expect("a value for '&'"), stack.pop().expect("a value for '&'"));
                stack.push(SQL::format("(%s AND %s)", [SqlArg::Sql(a), SqlArg::Sql(b)])?);
            } else if item_str == Some("|") {
                let (b, a) = (stack.pop().expect("a value for '|'"), stack.pop().expect("a value for '|'"));
                stack.push(SQL::format("(%s OR %s)", [SqlArg::Sql(a), SqlArg::Sql(b)])?);
            } else {
                let parts = item.as_slice().filter(|parts| parts.len() == 3);
                if let Some(parts) = parts {
                    let (left, operator, right) = (&parts[0], &parts[1], &parts[2]);
                    let operator = operator.to_string();
                    if !SUPPORTED.contains(&operator.as_str()) {
                        return Err(OdooError::internal(format!(
                            "Invalid having clause {}: supported comparators are {SUPPORTED:?}",
                            item.py_repr()
                        )));
                    }
                    let left = left.to_string();
                    let sql_left = self._read_group_select(table, &left).await?;
                    stack.push(SQL::format(
                        "%s%s%s",
                        [
                            SqlArg::Sql(sql_left),
                            SqlArg::Sql(SQL_OPERATORS.get(operator.as_str()).cloned().ok_or_else(|| {
                                OdooError::internal(format!("invalid operator {operator:?}"))
                            })?),
                            SqlArg::Value(right.clone()),
                        ],
                    )?);
                } else {
                    return Err(OdooError::internal(format!(
                        "Invalid having clause {}: it should be a domain-like clause",
                        item.py_repr()
                    )));
                }
            }
        }

        while stack.len() > 1 {
            let (b, a) = (stack.pop().expect("non-empty"), stack.pop().expect("non-empty"));
            stack.push(SQL::format("(%s AND %s)", [SqlArg::Sql(a), SqlArg::Sql(b)])?);
        }

        Ok(stack.into_iter().next().unwrap_or_else(|| SQL::new("").expect("empty SQL")))
    }

    /// `_read_group_orderby(table, order, groupby_terms)` (models.py:2202):
    /// the SQL expression corresponding to the given order and groupby terms.
    /// This method may change `groupby_terms`.
    pub async fn _read_group_orderby(
        &self,
        table: &TableSQL,
        order: Option<&str>,
        groupby_terms: &mut IndexMap<String, SQL>,
    ) -> OdooResult<SQL> {
        let traverse_many2one = order.is_some();
        let order = match order {
            Some(order) => order.to_string(),
            None => groupby_terms.keys().cloned().collect::<Vec<_>>().join(","),
        };

        if order.is_empty() {
            return SQL::new("");
        }

        let mut orderby_terms: Vec<SQL> = Vec::new();

        for order_part in order.split(',') {
            let Some(match_) = REGEX_ORDER_PART_READ_GROUP.captures(order_part) else {
                return Err(OdooError::internal(format!("Invalid order {order:?} for _read_group()")));
            };
            let term = match_.name("term").expect("regex has a term group").as_str().to_string();
            let direction =
                match_.name("direction").map(|m| m.as_str().to_uppercase()).unwrap_or_else(|| "ASC".into());
            let nulls = match_.name("nulls").map(|m| m.as_str().to_uppercase()).unwrap_or_default();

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

            if !groupby_terms.contains_key(&term) {
                let sql_expr = match self._read_group_select(table, &term).await {
                    Ok(sql_expr) => sql_expr,
                    Err(err) => {
                        return Err(OdooError::internal(format!(
                            "Order term {order_part:?} is not a valid aggregate nor valid groupby: {err}"
                        )));
                    }
                };
                orderby_terms.push(SQL::format(
                    "%s %s %s",
                    [SqlArg::Sql(sql_expr), SqlArg::Sql(sql_direction), SqlArg::Sql(sql_nulls)],
                )?);
                continue;
            }

            let field = self.class().field(&term);
            let (_, _, granularity) = parse_read_group_spec(&term)?;
            let order_by_key = field
                .as_ref()
                .map(|field| matches!(&field.args, FieldArgs::Selection { order_by_key: Some(true), .. }))
                .unwrap_or(false);
            let is_m2o_with_coorder = traverse_many2one
                && field.as_ref().is_some_and(|field| field.ty == FieldType::Many2one)
                && field
                    .as_ref()
                    .and_then(|field| field.comodel())
                    .map(|comodel| self.model(comodel).class().order() != "id")
                    .unwrap_or(false);
            if is_m2o_with_coorder {
                let order_str = format!("{term} {direction} {nulls}");
                if let Ok(sql_order) = self._order_to_sql(table, &order_str, false).await {
                    if sql_order.is_truthy() {
                        orderby_terms.push(sql_order);
                        // Python (models.py:2258-2262): the order terms that
                        // the traversed many2one pushed on the query's
                        // `_order_groupby` become the groupby term of the
                        // field (the first one, prefixed with the term itself)
                        let query = table.query();
                        let mut order_groupby = query.order_groupby();
                        if !order_groupby.is_empty() {
                            order_groupby.insert(0, groupby_terms.get(&term).cloned().unwrap_or_default());
                            let joined = SQL::new(", ")?
                                .join(order_groupby.into_iter().map(SqlArg::Sql))?;
                            groupby_terms.insert(term.clone(), joined);
                            query.clear_order_groupby();
                        }
                    }
                }
            } else if field.as_ref().is_some_and(|field| field.ty == FieldType::Selection) && !order_by_key {
                let field = field.expect("checked above");
                let sql_keys: Vec<Value> = crate::fields_selection::selection_get_values(field, self)
                    .await?
                    .into_iter()
                    .map(Value::from)
                    .collect();
                let sql_expr = SQL::format(
                    "array_position(%s::text[], %s::text)",
                    [
                        SqlArg::Value(Value::from_vec(sql_keys)),
                        SqlArg::Sql(groupby_terms.get(&term).cloned().expect("term in groupby_terms")),
                    ],
                )?;
                orderby_terms.push(SQL::format(
                    "%s %s %s",
                    [SqlArg::Sql(sql_expr), SqlArg::Sql(sql_direction), SqlArg::Sql(sql_nulls)],
                )?);
            } else if granularity.as_deref() == Some("day_of_week") {
                // Day offset relative to the first day of week in the user
                // lang: ((7 - first_week_day) + day_in_SQL) % 7.
                // Python: first_week_day = int(get_lang(self.env).week_start)
                // — `get_lang` reads the `res.lang` records (the base addon,
                // not ported yet).
                todo!("TODO(port): models.py:2284 day_of_week ordering uses get_lang(self.env).week_start (base addon res.lang)")
            } else {
                let sql_expr = groupby_terms.get(&term).cloned().expect("term in groupby_terms");
                orderby_terms.push(SQL::format(
                    "%s %s %s",
                    [SqlArg::Sql(sql_expr), SqlArg::Sql(sql_direction), SqlArg::Sql(sql_nulls)],
                )?);
            }
        }

        SQL::new(", ")?.join(orderby_terms.into_iter().map(SqlArg::Sql))
    }

    //
    // The empty values and the post-processing (models.py:2294-2372).
    //

    /// `_read_group_empty_value(spec)` (models.py:2294): the empty value
    /// corresponding to the given groupby spec or aggregate spec. The empty
    /// recordset of the relational fields is `False` in the port (contract
    /// §13 — a recordset cannot travel in a `Value`).
    pub async fn _read_group_empty_value(&self, spec: &str) -> OdooResult<Value> {
        if spec == "__count" {
            return Ok(v!(0));
        }
        let (fname, chain_fnames, func) = parse_read_group_spec(spec)?; // func is None, a granularity or an aggregate
        if func.as_deref() == Some("count") || func.as_deref() == Some("count_distinct") {
            return Ok(v!(0));
        }
        if func.as_deref() == Some("array_agg") || func.as_deref() == Some("array_agg_distinct") {
            return Ok(v!([]));
        }
        let Some(field) = self.class().field(&fname) else {
            return Err(OdooError::internal(format!(
                "Invalid field {fname:?} on model {:?}",
                self.model_name()
            )));
        };
        if (func.is_none() || func.as_deref() == Some("recordset")) && (field.ty.is_relational() || fname == "id") {
            if let (Some(chain_fnames), true) = (&chain_fnames, field.ty == FieldType::Many2one) {
                let groupby_seq = match func {
                    Some(func) => format!("{chain_fnames}:{func}"),
                    None => chain_fnames.clone(),
                };
                let model = self.model(field.comodel().unwrap_or_default());
                // the recursion needs boxing (an async fn cannot recurse)
                return Box::pin(model._read_group_empty_value(&groupby_seq)).await;
            }
            // Python: self.env[field.comodel_name] if field.relational else
            // self.env[self._name] — an empty recordset, `False` in the port.
            return Ok(Value::Bool(false));
        }
        Ok(Value::Bool(false))
    }

    /// `_read_group_postprocess_groupby(groupby_spec, raw_values)`
    /// (models.py:2312): convert the values of ``groupby_spec`` from
    /// PostgreSQL to the format returned by `_read_group`. The groupby
    /// values of the relational fields are ids in the port (Python:
    /// recordsets, contract §13); NULL values are converted to the empty
    /// value of the spec.
    pub async fn _read_group_postprocess_groupby(
        &self,
        groupby_spec: &str,
        raw_values: Vec<Value>,
    ) -> OdooResult<Vec<Value>> {
        let empty_value = self._read_group_empty_value(groupby_spec).await?;

        let (fname, chain_fnames, granularity) = parse_read_group_spec(groupby_spec)?;
        let Some(field) = self.class().field(&fname) else {
            return Err(OdooError::internal(format!(
                "Invalid field {fname:?} on model {:?}",
                self.model_name()
            )));
        };

        if field.ty.is_relational() || fname == "id" {
            if chain_fnames.is_some() && field.ty.is_relational() {
                let chain_fnames = chain_fnames.expect("checked above");
                let groupby_seq = match &granularity {
                    Some(granularity) => format!("{chain_fnames}:{granularity}"),
                    None => chain_fnames,
                };
                let model = self.model(field.comodel().unwrap_or_default());
                // the recursion needs boxing (an async fn cannot recurse)
                return Box::pin(model._read_group_postprocess_groupby(&groupby_seq, raw_values)).await;
            }

            // Python: Model(self.env, (value,), prefetch_ids) if value else
            // empty_value — the port keeps the id, `False` for the empty
            // recordset (contract §13).
            return Ok(raw_values
                .into_iter()
                .map(|value| if value.is_truthy() { value } else { empty_value.clone() })
                .collect());
        }

        Ok(raw_values
            .into_iter()
            .map(|value| if value.is_null() { empty_value.clone() } else { value })
            .collect())
    }

    /// `_read_group_postprocess_aggregate(aggregate_spec, raw_values)`
    /// (models.py:2341): convert the values of ``aggregate_spec`` from
    /// PostgreSQL to the format returned by `_read_group`. The 'recordset'
    /// aggregates are arrays of deduplicated ids in the port (Python:
    /// recordsets, contract §13); NULL values are converted to the empty
    /// value of the aggregate.
    pub async fn _read_group_postprocess_aggregate(
        &self,
        aggregate_spec: &str,
        raw_values: Vec<Value>,
    ) -> OdooResult<Vec<Value>> {
        let empty_value = self._read_group_empty_value(aggregate_spec).await?;

        if aggregate_spec == "__count" {
            return Ok(raw_values
                .into_iter()
                .map(|value| if value.is_null() { empty_value.clone() } else { value })
                .collect());
        }

        let (fname, _, func) = parse_read_group_spec(aggregate_spec)?;
        if func.as_deref() == Some("recordset") {
            let Some(field) = self.class().field(&fname) else {
                return Err(OdooError::internal(format!(
                    "Invalid field {fname:?} on model {:?}",
                    self.model_name()
                )));
            };
            let _ = field;
            // Python: Model(self.env, ids, prefetch_ids) — the port keeps the
            // deduplicated array of ids, `False` for the empty recordset
            // (contract §13). The dedup keeps the first occurrences, like
            // Python's `unique` over the ids.
            return Ok(raw_values
                .into_iter()
                .map(|array_value| {
                    if !array_value.is_truthy() {
                        return empty_value.clone();
                    }
                    let ids: Vec<Value> = crate::domains::value::OrderedSet::new(
                        array_value
                            .as_slice()
                            .unwrap_or_default()
                            .iter()
                            .filter(|id_| id_.is_truthy())
                            .cloned(),
                    )
                    .iter()
                    .cloned()
                    .collect();
                    Value::from_vec(ids)
                })
                .collect());
        }

        Ok(raw_values
            .into_iter()
            .map(|value| if value.is_null() { empty_value.clone() } else { value })
            .collect())
    }

    /// `_read_group_expand_full(groups, domain)` (models.py:2375): extend the
    /// group to include all target records by default.
    pub async fn _read_group_expand_full(&self, groups: &Records, domain: &Value) -> OdooResult<Records> {
        let _ = domain;
        groups.search(&v!([]), 0, None, None).await
    }

    /// The `_search(domain)` of the read-group helpers.
    async fn _search_domain(&self, domain: &Value) -> OdooResult<Query> {
        self._search(&Domain::new(domain)?, 0, None, None, true, false).await
    }
}

/// The `table[fname]` of the groupby/select helpers (Python
/// `TableSQL.__getitem__`): the field SQL of a field of the model.
async fn field_to_sql_of(field: &FieldDef, table: &TableSQL) -> OdooResult<SQL> {
    crate::models_search::field_to_sql(field, table).await
}

/// `regex_order_part_read_group` (models.py:100): one term of a read-group
/// order string, fullmatched per comma-separated part.
static REGEX_ORDER_PART_READ_GROUP: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^\s*(?P<term>(?P<field>[a-z0-9_]+)(\.(?P<property>[\w\.]+))?(:(?P<func>[a-z_]+))?)(\s+(?P<direction>desc|asc))?(\s+(?P<nulls>nulls[ ]first|nulls[ ]last))?\s*$")
        .expect("regex_order_part_read_group compiles")
});

/// `might_duplicate_rows(model, spec)` (models.py:1744): whether grouping by
/// the spec may produce duplicated rows (a many2many, or a property of a
/// 'tags'/'many2many' type).
async fn might_duplicate_rows(model: &Records, spec: &str) -> OdooResult<bool> {
    let (fname, property_name, _) = parse_read_group_spec(spec)?;
    let Some(field) = model.class().field(&fname) else {
        return Err(OdooError::internal(format!(
            "Invalid field {fname:?} on model {:?}",
            model.model_name()
        )));
    };
    if field.ty == FieldType::Properties {
        // Python: definition = self.get_property_definition(
        //     f"{fname}.{property_name}")
        let full_name = format!("{fname}.{}", property_name.unwrap_or_default());
        let ret = model.call("get_property_definition", &[Value::from(full_name)], &Object::new()).await?;
        let Ret::Value(definition) = ret else {
            return Err(OdooError::internal("get_property_definition did not return a value"));
        };
        let property_type = definition.get("type").cloned().unwrap_or(Value::Null);
        return Ok(property_type == v!("tags") || property_type == v!("many2many"));
    }

    if let Some(property_name) = &property_name {
        debug_assert!(field.ty == FieldType::Many2one, "a many2one path");
        let comodel = model.model(field.comodel().unwrap_or_default());
        // the recursion needs boxing (an async fn cannot recurse)
        return Box::pin(might_duplicate_rows(&comodel, property_name)).await;
    }

    Ok(field.ty == FieldType::Many2many)
}

/// `itertools.combinations(specs, i) for i in range(len(specs), -1, -1)`:
/// every combination of the specs, by decreasing size.
fn combinations_of_all_sizes(specs: &[String]) -> Vec<Vec<String>> {
    let mut result = Vec::new();
    for size in (0..=specs.len()).rev() {
        result.extend(combinations(specs, size));
    }
    result
}

/// `itertools.combinations(specs, size)`.
fn combinations(specs: &[String], size: usize) -> Vec<Vec<String>> {
    fn recurse(specs: &[String], size: usize, start: usize, current: &mut Vec<String>, result: &mut Vec<Vec<String>>) {
        if current.len() == size {
            result.push(current.clone());
            return;
        }
        for i in start..specs.len() {
            current.push(specs[i].clone());
            recurse(specs, size, i + 1, current, result);
            current.pop();
        }
    }
    let mut result = Vec::new();
    let mut current = Vec::with_capacity(size);
    recurse(specs, size, 0, &mut current, &mut result);
    result
}

/// `field.get_currency_field(model)` (fields_numeric.py:197): the name of the
/// currency field of a monetary field, `'currency_id'` by default.
fn currency_field_of(field: &FieldDef) -> String {
    match &field.args {
        FieldArgs::Monetary { currency_field: Some(currency_field) } => currency_field.clone(),
        _ => "currency_id".to_string(),
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `read_group(domain, groupby=(), aggregates=(), having=(), offset=0,
    /// limit=None, order=None)` (models.py:1932).
    pub async fn read_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let having: Vec<Value> = p.get("having", Vec::new())?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        let groups = recs
            .read_group(
                &domain,
                &groupby,
                &aggregates,
                &having,
                offset,
                crate::models_search::rpc_limit(limit.as_ref()),
                order.as_deref(),
            )
            .await?;
        Ok(Ret::Value(Value::from_vec(groups)))
    }

    /// `_read_group(domain, groupby=(), aggregates=(), having=(), offset=0,
    /// limit=None, order=None)` (models.py:1996).
    pub async fn _read_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let groupby: Vec<String> = p.get("groupby", Vec::new())?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let having: Vec<Value> = p.get("having", Vec::new())?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        let groups = recs
            ._read_group(
                &domain,
                &groupby,
                &aggregates,
                &having,
                offset,
                crate::models_search::rpc_limit(limit.as_ref()),
                order.as_deref(),
            )
            .await?;
        Ok(Ret::Value(Value::from_vec(groups)))
    }

    /// `_read_grouping_sets(domain, grouping_sets, aggregates=(), order=None)`
    /// (models.py:1677): one list of rows per grouping set.
    pub async fn _read_grouping_sets(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let grouping_sets_value: Value = p.get("grouping_sets", v!([]))?;
        let aggregates: Vec<String> = p.get("aggregates", Vec::new())?;
        let order: Option<String> = p.opt("order")?;
        p.done()?;
        let mut grouping_sets: Vec<Vec<String>> = Vec::new();
        for groupby in grouping_sets_value.as_slice().unwrap_or_default() {
            let specs = groupby
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|spec| spec.to_string())
                .collect::<Vec<_>>();
            grouping_sets.push(specs);
        }
        let results = recs._read_grouping_sets(&domain, &grouping_sets, &aggregates, order.as_deref()).await?;
        Ok(Ret::Value(Value::from_vec(
            results.into_iter().map(|rows| Value::from_vec(rows)).collect::<Vec<_>>(),
        )))
    }

    /// `_read_group_select(table, aggregate_spec)` (models.py:2087): the SQL
    /// cannot travel in a `Ret`; the registered form returns its code.
    pub async fn _read_group_select(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aggregate_spec: String = p.get("aggregate_spec", String::new())?;
        p.done()?;
        let table = crate::models_search::table_of(recs)?;
        let sql = recs._read_group_select(&table, &aggregate_spec).await?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }

    /// `_read_group_groupby(table, groupby_spec)` (models.py:2124).
    pub async fn _read_group_groupby(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groupby_spec: String = p.get("groupby_spec", String::new())?;
        p.done()?;
        let table = crate::models_search::table_of(recs)?;
        let sql = Box::pin(recs._read_group_groupby(&table, &groupby_spec)).await?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }

    /// `_read_group_having(table, having_domain)` (models.py:2173).
    pub async fn _read_group_having(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let having_domain: Vec<Value> = p.get("having_domain", Vec::new())?;
        p.done()?;
        let table = crate::models_search::table_of(recs)?;
        let sql = recs._read_group_having(&table, &having_domain).await?;
        Ok(Ret::Value(Value::from(sql.sql_tuple().0)))
    }

    /// `_read_group_empty_value(spec)` (models.py:2294).
    pub async fn _read_group_empty_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let spec: String = p.get("spec", String::new())?;
        p.done()?;
        let value = recs._read_group_empty_value(&spec).await?;
        Ok(Ret::Value(value))
    }

    /// `_read_group_postprocess_groupby(groupby_spec, raw_values)`
    /// (models.py:2312).
    pub async fn _read_group_postprocess_groupby(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groupby_spec: String = p.get("groupby_spec", String::new())?;
        let raw_values: Vec<Value> = p.get("raw_values", Vec::new())?;
        p.done()?;
        let values = recs._read_group_postprocess_groupby(&groupby_spec, raw_values).await?;
        Ok(Ret::Value(Value::from_vec(values)))
    }

    /// `_read_group_postprocess_aggregate(aggregate_spec, raw_values)`
    /// (models.py:2341).
    pub async fn _read_group_postprocess_aggregate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aggregate_spec: String = p.get("aggregate_spec", String::new())?;
        let raw_values: Vec<Value> = p.get("raw_values", Vec::new())?;
        p.done()?;
        let values = recs._read_group_postprocess_aggregate(&aggregate_spec, raw_values).await?;
        Ok(Ret::Value(Value::from_vec(values)))
    }

    /// `_read_group_expand_full(groups, domain)` (models.py:2375): the
    /// ``groups`` recordset cannot travel through `call` (contract §13) —
    /// call [`Records::_read_group_expand_full`] directly.
    pub async fn _read_group_expand_full(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): models.py:2375 _read_group_expand_full takes a recordset argument which cannot travel through call (contract §13); use Records::_read_group_expand_full")
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("read_group", read_group).model(),
        Method::new("_read_group", _read_group).model(),
        Method::new("_read_grouping_sets", _read_grouping_sets),
        Method::new("_read_group_select", _read_group_select),
        Method::new("_read_group_groupby", _read_group_groupby),
        Method::new("_read_group_having", _read_group_having),
        Method::new("_read_group_empty_value", _read_group_empty_value).model(),
        Method::new("_read_group_postprocess_groupby", _read_group_postprocess_groupby),
        Method::new("_read_group_postprocess_aggregate", _read_group_postprocess_aggregate),
        Method::new("_read_group_expand_full", _read_group_expand_full).model(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with `res.partner(name, active, amount, state, company_id)`
    /// and `res.company(name)`.
    fn test_env() -> (Environment, Arc<ModelClass>) {
        use crate::fields::SelectionSpec;
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        class.fields
            .insert("active".into(), defined("res.partner", FieldDef::boolean("active").store(true)));
        class.fields.insert("amount".into(), defined("res.partner", FieldDef::integer("amount").store(true)));
        class.fields.insert(
            "state".into(),
            defined(
                "res.partner",
                FieldDef::selection(
                    "state",
                    SelectionSpec::Static(vec![("draft".into(), "Draft".into()), ("done".into(), "Done".into())]),
                )
                .store(true),
            ),
        );
        class.fields.insert(
            "company_id".into(),
            defined("res.partner", FieldDef::many2one("company_id", "res.company").store(true)),
        );
        let mut companies = ModelClass::new("res.company", ModelMeta::new("res.company").order("name"));
        companies.fields.insert("id".into(), defined("res.company", FieldDef::id()));
        companies.fields.insert("name".into(), defined("res.company", FieldDef::char("name")));
        let mut registry = Registry::init("read_group_test_db", Vec::new());
        let class = Arc::new(install_base_methods(class));
        registry.set_model("res.partner", Arc::clone(&class));
        registry.set_model("res.company", Arc::new(install_base_methods(companies)));
        (Environment::detached(Arc::new(registry)), class)
    }

    /// Install the base method chains on a class.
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
    fn test_parse_read_group_spec() {
        // a plain field
        assert_eq!(parse_read_group_spec("amount").unwrap(), ("amount".to_string(), None, None));
        // an aggregate
        assert_eq!(
            parse_read_group_spec("amount:sum").unwrap(),
            ("amount".to_string(), None, Some("sum".to_string()))
        );
        // a many2one path
        assert_eq!(
            parse_read_group_spec("company_id.name").unwrap(),
            ("company_id".to_string(), Some("name".to_string()), None)
        );
        // a path with a granularity
        assert_eq!(
            parse_read_group_spec("company_id.name:month").unwrap(),
            ("company_id".to_string(), Some("name".to_string()), Some("month".to_string()))
        );
        // invalid forms (\w accepts any case, like Python's regex)
        for spec in ["", "amount:", ":sum", "a b"] {
            assert!(parse_read_group_spec(spec).is_err(), "{spec}");
        }
        // uppercase field names and aggregates match \w
        assert_eq!(
            parse_read_group_spec("Amount:SUM").unwrap(),
            ("Amount".to_string(), None, Some("SUM".to_string()))
        );
    }

    #[tokio::test]
    async fn test_read_group_aggregate_sql() {
        // a model-less table, so that `table.id()` is a plain identifier (the
        // model-bound one needs the query.rs field SQL, wired by the
        // integrator)
        let table = Query::from_table("res_partner", SQL::identifier("res_partner").unwrap())
            .unwrap()
            .table();
        let expr = SQL::identifier_sub(table.alias(), "amount").unwrap();
        // the field expression is spliced into the aggregation
        assert_eq!(
            read_group_aggregate("sum", &table, expr.clone()).unwrap().sql_tuple().0,
            "SUM(\"res_partner\".\"amount\")"
        );
        assert_eq!(
            read_group_aggregate("avg", &table, expr.clone()).unwrap().sql_tuple().0,
            "AVG(\"res_partner\".\"amount\")"
        );
        let (code, _) = read_group_aggregate("array_agg", &table, expr.clone()).unwrap().sql_tuple();
        assert!(code.starts_with("ARRAY_AGG(\"res_partner\".\"amount\" ORDER BY "), "{code}");
        assert_eq!(
            read_group_aggregate("count", &table, expr.clone()).unwrap().sql_tuple().0,
            "COUNT(\"res_partner\".\"amount\")"
        );
        assert_eq!(
            read_group_aggregate("count_distinct", &table, expr.clone()).unwrap().sql_tuple().0,
            "COUNT(DISTINCT \"res_partner\".\"amount\")"
        );
        // an invalid function
        assert!(read_group_aggregate("median", &table, expr).is_err());
    }

    #[tokio::test]
    async fn test_read_group_select() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let sql = recs._read_group_select(&table, "__count").await.unwrap();
        assert_eq!(sql.sql_tuple().0, "COUNT(*)");
        let sql = recs._read_group_select(&table, "amount:sum").await.unwrap();
        assert_eq!(sql.sql_tuple().0, "SUM(\"res_partner\".\"amount\")");
        // a dot notation is refused
        let err = recs._read_group_select(&table, "company_id.name:sum").await.unwrap_err();
        assert!(err.to_string().contains("this dot notation is not supported"), "{err}");
        // an unknown field is refused
        let err = recs._read_group_select(&table, "nope:sum").await.unwrap_err();
        assert!(err.to_string().contains("Invalid field \"nope\" on model"), "{err}");
        // a missing aggregate function is refused
        let err = recs._read_group_select(&table, "amount").await.unwrap_err();
        assert!(err.to_string().contains("Aggregate method is mandatory"), "{err}");
        // an unknown aggregate function is refused
        let err = recs._read_group_select(&table, "amount:median").await.unwrap_err();
        assert!(err.to_string().contains("Invalid aggregate method"), "{err}");
        // a recordset aggregate on a non-relational field is refused
        let err = recs._read_group_select(&table, "amount:recordset").await.unwrap_err();
        assert!(err.to_string().contains("can be only used on relational field"), "{err}");
    }

    #[tokio::test]
    async fn test_read_group_groupby_sql() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        // a plain field
        let sql = Box::pin(recs._read_group_groupby(&table, "amount")).await.unwrap();
        assert_eq!(sql.sql_tuple().0, "\"res_partner\".\"amount\"");
        // a boolean is COALESCEd
        let sql = Box::pin(recs._read_group_groupby(&table, "active")).await.unwrap();
        assert_eq!(sql.sql_tuple().0, "COALESCE(\"res_partner\".\"active\", FALSE)");
        // an unknown field is refused
        let err = Box::pin(recs._read_group_groupby(&table, "nope")).await.unwrap_err();
        assert!(err.to_string().contains("Invalid field \"nope\" on model"), "{err}");
        // a granularity on a non-date field is refused
        let err = Box::pin(recs._read_group_groupby(&table, "amount:month")).await.unwrap_err();
        assert!(err.to_string().contains("Granularity set on a no-datetime field"), "{err}");
        // a path on a non-many2one is refused
        let err = Box::pin(recs._read_group_groupby(&table, "name.foo")).await.unwrap_err();
        assert!(err.to_string().contains("Only many2one path is accepted"), "{err}");
        // a date field without granularity is refused
        let mut registry = Registry::init("read_group_test_db3", Vec::new());
        let mut class3 = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class3.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class3.fields.insert("date".into(), defined("res.partner", FieldDef::date("date").store(true)));
        registry.set_model("res.partner", Arc::new(install_base_methods(class3)));
        let env3 = Environment::detached(Arc::new(registry));
        let recs3 = env3.model("res.partner");
        let table3 = Query::new(Some(&recs3), None, None).unwrap().table();
        let err = Box::pin(recs3._read_group_groupby(&table3, "date")).await.unwrap_err();
        assert!(err.to_string().contains("Granularity not set on a date(time) field"), "{err}");
        // a month granularity goes through the date property SQL
        let sql = Box::pin(recs3._read_group_groupby(&table3, "date:month")).await.unwrap();
        assert_eq!(sql.sql_tuple().0, "date_trunc(%s, \"res_partner\".\"date\"::timestamp)::date");
        assert_eq!(sql.sql_tuple().1, vec![v!("month")]);
    }

    /// The many2many groupby joins the relation table (`field.join(table,
    /// only_ids=True).id`): the groupby expression is the id column of the
    /// relation table, LEFT JOINed to the query.
    #[tokio::test]
    async fn test_read_group_groupby_m2m() {
        let mut registry = Registry::init("read_group_test_db2", Vec::new());
        let mut class2 = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class2.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class2.fields.insert(
            "tag_ids".into(),
            defined(
                "res.partner",
                FieldDef::many2many("tag_ids", "res.tag", "res_partner_tag_rel", "partner_id", "tag_id")
                    .store(true),
            ),
        );
        let mut tag = ModelClass::new("res.tag", ModelMeta::new("res.tag"));
        tag.fields.insert("id".into(), defined("res.tag", FieldDef::id()));
        tag.fields.insert("name".into(), defined("res.tag", FieldDef::char("name").store(true)));
        registry.set_model("res.partner", Arc::new(install_base_methods(class2)));
        registry.set_model("res.tag", Arc::new(install_base_methods(tag)));
        let env = Environment::detached(Arc::new(registry));
        let recs = env.model("res.partner");
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let sql = Box::pin(recs._read_group_groupby(&table, "tag_ids")).await.unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(code, "\"res_partner__tag_ids__rel\".\"tag_id\"");
        assert!(params.is_empty(), "{params:?}");
        let from = table.query().from_clause().unwrap().sql_tuple().0;
        assert!(from.contains("res_partner_tag_rel"), "{from}");
    }

    /// One having-domain leaf as a `Value`.
    fn leaf(field: &str, operator: &str, value: Value) -> Value {
        Value::from_vec([Value::from(field), Value::from(operator), value])
    }

    #[tokio::test]
    async fn test_read_group_having_sql() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        // an empty domain is an empty SQL
        let sql = recs._read_group_having(&table, &[]).await.unwrap();
        assert!(!sql.is_truthy());
        // a single leaf: SUM(...) > 5 (the aggregate splices the field)
        let sql = recs._read_group_having(&table, &[leaf("amount:sum", ">", v!(5))]).await.unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(code, "SUM(\"res_partner\".\"amount\") > %s");
        assert_eq!(params.last(), Some(&v!(5)));
        // a polish-notation conjunction
        let sql = recs
            ._read_group_having(
                &table,
                &[v!("&"), leaf("amount:sum", ">", v!(5)), leaf("amount:count", "!=", v!(0))],
            )
            .await
            .unwrap();
        let code = sql.sql_tuple().0;
        assert!(code.contains(" AND "), "{code}");
        assert!(code.starts_with('('), "{code}");
        // a negation
        let sql = recs._read_group_having(&table, &[v!("!"), leaf("amount:sum", ">", v!(5))]).await.unwrap();
        assert!(sql.sql_tuple().0.starts_with("(NOT "), "{}", sql.sql_tuple().0);
        // an unsupported comparator
        let err = recs._read_group_having(&table, &[leaf("amount:sum", "like", v!(5))]).await.unwrap_err();
        assert!(err.to_string().contains("supported comparators"), "{err}");
        // a malformed clause
        let err = recs._read_group_having(&table, &[v!(["amount:sum"])]).await.unwrap_err();
        assert!(err.to_string().contains("domain-like clause"), "{err}");
    }

    #[tokio::test]
    async fn test_read_group_orderby_terms() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        // no order: the groupby terms in insertion order, ASC (an integer
        // field, so the plain-term branch applies). The empty NULLS SQL of
        // Python leaves a trailing space after the direction.
        let mut groupby_terms = IndexMap::new();
        groupby_terms.insert("amount".to_string(), SQL::identifier_sub(table.alias(), "amount").unwrap());
        let sql = recs._read_group_orderby(&table, None, &mut groupby_terms).await.unwrap();
        assert_eq!(sql.sql_tuple().0, "\"res_partner\".\"amount\" ASC ");
        // an explicit order over a groupby term
        let sql = recs
            ._read_group_orderby(&table, Some("amount desc nulls last"), &mut groupby_terms)
            .await
            .unwrap();
        assert_eq!(sql.sql_tuple().0, "\"res_partner\".\"amount\" DESC NULLS LAST");
        // an order over an aggregate term
        let sql = recs
            ._read_group_orderby(&table, Some("amount:sum desc"), &mut groupby_terms)
            .await
            .unwrap();
        assert_eq!(sql.sql_tuple().0, "SUM(\"res_partner\".\"amount\") DESC ");
        // an invalid order term
        let err = recs._read_group_orderby(&table, Some("nope asc"), &mut groupby_terms).await.unwrap_err();
        assert!(err.to_string().contains("not a valid aggregate nor valid groupby"), "{err}");
        // a malformed order part
        let err = recs._read_group_orderby(&table, Some("amount up"), &mut groupby_terms).await.unwrap_err();
        assert!(err.to_string().contains("Invalid order"), "{err}");
    }

    /// The m2o order of `_read_group_orderby` delegates to `_order_to_sql`,
    /// whose m2o field SQL goes through `Many2one.to_sql` (the base
    /// `Field.to_sql` of fields_relational/sql.rs): with a comodel ordered
    /// by another field, the order term is that field on the joined table
    /// (models.py:2252-2262), and the groupby term gains the order terms
    /// pushed on the query's `_order_groupby`.
    #[tokio::test]
    async fn test_read_group_orderby_m2o() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let mut groupby_terms = IndexMap::new();
        groupby_terms.insert("company_id".to_string(), SQL::identifier_sub(table.alias(), "company_id").unwrap());
        let sql = recs
            ._read_group_orderby(&table, Some("company_id desc"), &mut groupby_terms)
            .await
            .unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(code, "\"res_partner__company_id\".\"name\" DESC ");
        assert!(params.is_empty(), "{params:?}");
        // `query._order_groupby` held the comodel order fields: prefixed with
        // the groupby term itself, and cleared
        let term = groupby_terms.get("company_id").unwrap().sql_tuple().0;
        assert!(
            term.starts_with("\"res_partner\".\"company_id\", ") && term.contains("\"res_partner__company_id\".\"name\""),
            "{term}"
        );
        assert!(table.query().order_groupby().is_empty());
    }

    /// The selection order goes through `array_position` (the selection keys
    /// are a parameter, the groupby expression is spliced).
    #[tokio::test]
    async fn test_read_group_orderby_selection_array_position() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let table = Query::new(Some(&recs), None, None).unwrap().table();
        let mut groupby_terms = IndexMap::new();
        groupby_terms.insert("state".to_string(), SQL::identifier_sub(table.alias(), "state").unwrap());
        let sql = recs._read_group_orderby(&table, Some("state"), &mut groupby_terms).await.unwrap();
        let (code, params) = sql.sql_tuple();
        assert_eq!(code, "array_position(%s::text[], \"res_partner\".\"state\"::text) ASC ");
        assert_eq!(params, vec![v!(["draft", "done"])]);
    }

    #[tokio::test]
    async fn test_read_group_empty_value() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        assert_eq!(recs._read_group_empty_value("__count").await.unwrap(), v!(0));
        assert_eq!(recs._read_group_empty_value("amount:count").await.unwrap(), v!(0));
        assert_eq!(recs._read_group_empty_value("name:count_distinct").await.unwrap(), v!(0));
        assert_eq!(recs._read_group_empty_value("name:array_agg").await.unwrap(), v!([]));
        // a relational groupby: `False` for the empty recordset (contract §13)
        assert_eq!(recs._read_group_empty_value("company_id").await.unwrap(), v!(false));
        assert_eq!(recs._read_group_empty_value("id").await.unwrap(), v!(false));
        // a plain groupby or aggregate: False
        assert_eq!(recs._read_group_empty_value("active").await.unwrap(), v!(false));
        assert_eq!(recs._read_group_empty_value("amount:sum").await.unwrap(), v!(false));
        // an unknown field
        assert!(recs._read_group_empty_value("nope").await.is_err());
    }

    #[tokio::test]
    async fn test_read_group_postprocess() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        // groupby of a plain field: NULL becomes the empty value
        let values = recs
            ._read_group_postprocess_groupby("active", vec![v!(true), Value::Null, v!(false)])
            .await
            .unwrap();
        assert_eq!(values, vec![v!(true), v!(false), v!(false)]);
        // groupby of a relational field: the ids are kept, falsy ones become
        // the empty value
        let values = recs
            ._read_group_postprocess_groupby("company_id", vec![v!(7), Value::Null, v!(0)])
            .await
            .unwrap();
        assert_eq!(values, vec![v!(7), v!(false), v!(false)]);
        // aggregate: NULL becomes the empty value of the aggregate
        let values = recs
            ._read_group_postprocess_aggregate("amount:sum", vec![v!(12), Value::Null])
            .await
            .unwrap();
        assert_eq!(values, vec![v!(12), v!(false)]);
        // __count: NULL becomes 0
        let values = recs
            ._read_group_postprocess_aggregate("__count", vec![v!(3), Value::Null])
            .await
            .unwrap();
        assert_eq!(values, vec![v!(3), v!(0)]);
        // a recordset aggregate: deduplicated arrays of ids
        let values = recs
            ._read_group_postprocess_aggregate("company_id:recordset", vec![v!([7, 7, 8]), Value::Null, v!([])])
            .await
            .unwrap();
        assert_eq!(values, vec![v!([7, 8]), v!(false), v!(false)]);
    }

    #[test]
    fn test_combinations_of_all_sizes() {
        // ['A', 'B'] => [('A', 'B'), ('A'), ('B'), ()]
        let combos = combinations_of_all_sizes(&["A".to_string(), "B".to_string()]);
        assert_eq!(
            combos,
            vec![
                vec!["A".to_string(), "B".to_string()],
                vec!["A".to_string()],
                vec!["B".to_string()],
                vec![],
            ]
        );
    }

    #[test]
    fn test_currency_field_of() {
        let field = FieldDef::monetary("total", "currency_two_id");
        assert_eq!(currency_field_of(&field), "currency_two_id");
        let field = FieldDef::monetary("total", "currency_id");
        assert_eq!(currency_field_of(&field), "currency_id");
    }

    /// `read_group` / `_read_group` / `_read_grouping_sets` run `_search` and
    /// then SQL end to end — they need PostgreSQL.
    #[tokio::test]
    #[ignore = "needs PostgreSQL"]
    async fn test_read_group_end_to_end() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let groups = recs
            .read_group(&v!([]), &["state".to_string()], &["amount:sum".to_string()], &[], 0, None, None)
            .await
            .unwrap();
        let _ = groups;
        let results = recs
            ._read_grouping_sets(&v!([]), &[vec!["state".to_string()]], &["__count".to_string()], None)
            .await
            .unwrap();
        let _ = results;
    }

    /// The registered form of `_read_group_select`.
    #[tokio::test]
    async fn test_read_group_registered_select() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let ret = recs.call("_read_group_select", &[v!("__count")], &Object::new()).await.unwrap();
        let Ret::Value(code) = ret else { panic!("expected a value") };
        assert_eq!(code, v!("COUNT(*)"));
    }
}
