//! The SQL generation of the relational fields
//! (`odoo/orm/fields_relational.py`): `to_sql`, `property_to_sql`,
//! `condition_to_sql` and `join` of `Many2one`, `One2many` and `Many2many`,
//! plus the `TableSQLId` helper.
//!
//! The base `Field.to_sql` (fields.py:1357) — access check, compute SQL,
//! related traversal, company-dependent expansion — belongs to the search
//! machinery (units orm-fields-1 / orm-search); the per-type functions below
//! build on it and are `todo!()` where the base SQL or a comodel search is
//! needed.

use odoo::prelude::*;

use odoo_tools::sql::{SqlArg, SQL};

use crate::domains::{CondValue, Domain};
use crate::fields::{field_key, FieldArgs, FieldDef, FieldType};
use crate::query::{Query, TableOrName, TableSQL};
use crate::records::ContextReplace;

/// The base field SQL (`Field.to_sql`, fields.py:1357) — the shared starting
/// point of every per-type `to_sql`.
fn base_to_sql(field: &FieldDef, table: &TableSQL) -> OdooResult<SQL> {
    let _ = (field, table);
    todo!("TODO(port): fields.py:1357 Field.to_sql base (units orm-fields-1/orm-search)")
}

/// The base condition SQL (`Field.condition_to_sql`) — unit orm-search.
fn base_condition_to_sql(field: &FieldDef, table: &TableSQL, field_expr: &str, operator: &str, value: &CondValue) -> OdooResult<SQL> {
    let _ = (field, table, field_expr, operator, value);
    todo!("TODO(port): fields.py Field.condition_to_sql base (unit orm-search)")
}

/// `comodel._search(domain, active_test=..., bypass_access=...)` — the comodel
/// search belongs to unit orm-search; the port only keeps the shape here.
async fn comodel_search(
    _comodel_name: &str,
    _domain: &Domain,
    _active_test: bool,
    _bypass_access: bool,
) -> OdooResult<Query> {
    todo!("TODO(port): fields_relational.py:532 uses comodel._search (unit orm-search)")
}

// ---------------------------------------------------------------------------
// Many2one
// ---------------------------------------------------------------------------

/// `Many2one.to_sql(table)` (fields_relational.py:465).
pub fn many2one_to_sql(field: &FieldDef, table: &TableSQL) -> OdooResult<SQL> {
    let sql_field = base_to_sql(field, table)?;
    if !field.company_dependent {
        return Ok(sql_field);
    }
    // company-dependent many2one: the column holds a comodel id, select the
    // comodel row for it
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot generate SQL for {} without a model", field.display_name()))
    })?;
    let comodel_table = model.env().registry().get_model(field.comodel().unwrap_or_default())?.table();
    let alias = Query::make_alias(&comodel_table, "exists");
    SQL::format(
        "(SELECT %s.id FROM %s AS %s WHERE %s.id = %s)",
        [
            SqlArg::Sql(SQL::identifier(&alias)?),
            SqlArg::Sql(SQL::identifier(&comodel_table)?),
            SqlArg::Sql(SQL::identifier(&alias)?),
            SqlArg::Sql(SQL::identifier(&alias)?),
            SqlArg::Sql(sql_field),
        ],
    )
}

/// `Many2one.property_to_sql(field_sql, property_name)`
/// (fields_relational.py:479): accessing a property on a many2one traverses
/// the model — we can do this because it keeps the cardinality of the query
/// the same.
///
/// Deviation: the function is `async` (the `join` it performs resolves the
/// comodel's search domain); `FieldSQL::property` must await it.
pub async fn many2one_property_to_sql(field: &FieldDef, field_sql: &crate::query::FieldSQL, property_name: &str) -> OdooResult<SQL> {
    let cotable = many2one_join(field, field_sql.table(), "LEFT JOIN").await?;
    // `cotable[property_name]` — the field SQL of the joined table is unit
    // orm-search
    cotable.get(property_name)
}

/// `Many2one.condition_to_sql(table, field_expr, operator, value)`
/// (fields_relational.py:485).
pub async fn many2one_condition_to_sql(
    field: &FieldDef,
    table: &TableSQL,
    field_expr: &str,
    operator: &str,
    value: &CondValue,
) -> OdooResult<SQL> {
    if !matches!(operator, "any" | "not any" | "any!" | "not any!") || field_expr != field.name {
        // for other operators than 'any', just generate condition based on column type
        return base_condition_to_sql(field, table, field_expr, operator, value);
    }
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot generate SQL for {} without a model", field.display_name()))
    })?;
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let comodel_class = model.env().registry().get_model(&comodel_name)?;
    let sql_field = table.get(field_expr)?;
    let can_be_null =
        !model.env().registry().not_null_fields.contains(&field_key(&field.model_name, &field.name));
    let bypass_access = matches!(operator, "any!" | "not any!") || super::bypass_search_access(field);
    let positive = matches!(operator, "any" | "any!");

    // Decide whether to use a LEFT JOIN or JOIN
    let domain = match value {
        CondValue::Domain(domain) => Some((**domain).clone()),
        _ => None,
    };
    let mut use_join = bypass_access && domain.is_some();
    if use_join && !positive {
        // For 'not any!', we get a better query with a NOT IN when we have a
        // lot of positive conditions which have a better chance to use
        // indexes: `field NOT IN (SELECT ... WHERE z = y)` better than
        // `LEFT JOIN ... ON field = id WHERE z <> y`. There are some
        // exceptions: we filter on 'id'.
        let domain = domain.clone().unwrap_or_else(Domain::true_);
        let negative_bias = domain
            .iter_conditions()
            .into_iter()
            .map(|cond| {
                let operator = cond.to_legacy_value().idx(1).and_then(Value::as_str).unwrap_or_default().to_string();
                if crate::domains::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) { -1 } else { 1 }
            })
            .sum::<i64>();
        let filters_on_id = domain.iter_conditions().into_iter().any(|cond| {
            let legacy = cond.to_legacy_value();
            legacy.idx(0).and_then(Value::as_str) == Some("id")
                && !crate::domains::NEGATIVE_CONDITION_OPERATORS
                    .contains_key(legacy.idx(1).and_then(Value::as_str).unwrap_or_default())
        });
        use_join = negative_bias < 0 || filters_on_id;
    }

    if use_join {
        let domain = domain.unwrap_or_else(Domain::true_);
        let cotable = many2one_join(field, &table.sudo(true), "LEFT JOIN").await?;
        let cotable = cotable.with_model(model.model(&comodel_class.name));
        let codomain = if positive {
            domain
        } else {
            domain.not().optimize_full(&cotable.model().cloned().ok_or_else(|| {
                OdooError::internal("the joined table has no model")
            })?, None).await?
        };
        let mut sql = codomain.to_sql(&cotable)?;
        if field.company_dependent {
            todo!("TODO(port): fields_relational.py:521 uses Field._condition_to_sql_company (units orm-fields-1/orm-search)");
        }
        if can_be_null {
            if positive {
                // PERF: Explicitly rejecting NULLs on the joined primary key
                // allows PostgreSQL to reduce the LEFT JOIN to an INNER JOIN
                // and potentially choose a better plan.
                sql = SQL::format(
                    "(%s IS NOT NULL AND %s IS NOT NULL AND %s)",
                    [SqlArg::Sql(sql_field.clone()), SqlArg::Sql(cotable.id()?), SqlArg::Sql(sql)],
                )?;
            } else {
                sql = SQL::format("(%s IS NULL OR %s)", [SqlArg::Sql(sql_field), SqlArg::Sql(sql)])?;
            }
        }
        return Ok(sql);
    }

    let subselect = match value {
        CondValue::Domain(domain) => comodel_search(&comodel_name, domain, false, bypass_access).await?.subselect(&[]),
        CondValue::Query(query) => query.subselect(&[]),
        CondValue::Sql(sql) => SQL::format("(%s)", [SqlArg::Sql(sql.clone())]),
        _ => {
            return Err(OdooError::internal(
                "condition_to_sql() 'any' operator accepts Domain, SQL or Query",
            ))
        }
    }?;
    let mut sql = SQL::format(
        "%s%s%s",
        [
            SqlArg::Sql(sql_field.clone()),
            SqlArg::Sql(if positive { SQL::new(" IN ")? } else { SQL::new(" NOT IN ")? }),
            SqlArg::Sql(subselect),
        ],
    )?;
    if can_be_null && !positive {
        sql = SQL::format("(%s IS NULL OR %s)", [SqlArg::Sql(sql_field), SqlArg::Sql(sql)])?;
    }
    if field.company_dependent {
        todo!("TODO(port): fields_relational.py:548 uses Field._condition_to_sql_company (units orm-fields-1/orm-search)");
    }
    Ok(sql)
}

/// `Many2one.join(table, kind='LEFT JOIN')` (fields_relational.py:551): add a
/// LEFT JOIN to ``query`` by following field ``self``, and return the joined
/// table.
pub async fn many2one_join(field: &FieldDef, table: &TableSQL, kind: &str) -> OdooResult<TableSQL> {
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot join {} without a model", field.display_name()))
    })?;
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let _comodel_class = model.env().registry().get_model(&comodel_name)?;
    let can_be_null =
        !model.env().registry().not_null_fields.contains(&field_key(&field.model_name, &field.name));

    let mut kind = kind.to_string();
    let coalias;
    let cotable_sql: Option<SQL>;
    if super::is_delegate(field) || model.env().su() {
        coalias = table.make_alias(&field.name);
        cotable_sql = None;
    } else {
        // coquery = comodel._search(Domain.TRUE, active_test=False) — the
        // joined table is restricted to the comodel records the user can see
        todo!("TODO(port): fields_relational.py:561 uses comodel._search to restrict the joined table (unit orm-search)");
    }
    if kind == "LEFT JOIN" && can_be_null && cotable_sql.is_none() {
        // [PERF]: 'JOIN' has better performance than 'LEFT JOIN' when the
        // field is NOT NULL and the left table is the main query table or
        // already connected via JOIN
        kind = "JOIN".to_string();
    }
    table.query().add_join(
        &kind,
        coalias.alias().to_string(),
        cotable_sql.map(TableOrName::Sql),
        SQL::format("%s = %s", [SqlArg::Sql(table.get(&field.name)?), SqlArg::Sql(coalias.id()?)])?,
    )?;
    Ok(coalias)
}

// ---------------------------------------------------------------------------
// _RelationalMulti (One2many / Many2many)
// ---------------------------------------------------------------------------

/// `_RelationalMulti.to_sql(table)` (fields_relational.py:842): not allowed,
/// since using it changes the cardinality of the query.
pub fn multi_to_sql(field: &FieldDef) -> OdooResult<SQL> {
    Err(OdooError::internal(format!(
        "Cannot generate SQL for multi-relational field {}",
        field.display_name()
    )))
}

/// `_RelationalMulti.condition_to_sql(table, field_expr, operator, value)`
/// (fields_relational.py:846; `_condition_to_sql_relational` is `:1209` for
/// One2many and `:1770` for Many2many).
pub async fn multi_condition_to_sql(
    field: &FieldDef,
    table: &TableSQL,
    field_expr: &str,
    operator: &str,
    value: &CondValue,
) -> OdooResult<SQL> {
    if field_expr != field.name {
        return Err(OdooError::internal("Supporting condition only to field"));
    }
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot generate SQL for {} without a model", field.display_name()))
    })?;
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let mut context = Object::new();
    if let Some(field_context) = super::context_of(field) {
        for (key, value) in field_context {
            context.insert(key.clone(), value.clone());
        }
    }
    let _comodel = model.model(&comodel_name).with_context(ContextReplace(context));
    if field.store != Some(true) {
        return Err(OdooError::internal(format!(
            "Cannot convert {} to SQL because it is not stored",
            field.display_name()
        )));
    }

    if !matches!(operator, "any" | "not any" | "any!" | "not any!") {
        return Err(OdooError::internal(format!(
            "Relational field {} expects 'any' operator",
            field.display_name()
        )));
    }
    let exists = matches!(operator, "any" | "any!");

    let field_domain = super::get_comodel_domain_full(field, model).await?;
    let query = match value {
        CondValue::Domain(domain) => {
            let mut domain = field_domain.and_((**domain).clone());
            let bypass_access = super::bypass_search_access(field) || matches!(operator, "any!" | "not any!");
            // if the inverse is a column, already make sure it's set (this is
            // usually the case for one2many)
            for invf in inverse_fields(field) {
                if invf.column_type().is_some() {
                    domain = domain.and_(Domain::condition(invf.name.as_str(), "!=", Value::Bool(false)));
                }
            }
            comodel_search(&comodel_name, &domain, true, bypass_access).await?
        }
        CondValue::Query(query) => query.clone(),
        CondValue::Sql(sql) => {
            let domain = field_domain.and_(Domain::condition("id", "any!", CondValue::Sql(sql.clone())));
            comodel_search(&comodel_name, &domain, false, true).await?
        }
        _ => {
            return Err(OdooError::internal(format!(
                "Unimplemented condition on {} for {}",
                field.display_name(),
                match value {
                    CondValue::Domain(_) => "Domain",
                    CondValue::Query(_) => "Query",
                    CondValue::Sql(_) => "SQL",
                    CondValue::Set(_) => "Set",
                    CondValue::Value(value) => value.type_name(),
                }
            )))
        }
    };

    if query.is_empty() {
        return Ok(Domain::Bool(!exists).to_sql(table)?);
    }
    condition_to_sql_relational(field, table, exists, &query)
}

/// The inverse fields of a relational field (Python:
/// `registry.field_inverses[self]`). The collector is filled at setup by unit
/// orm-registry and is not part of the `Registry` type yet, so the callers
/// work without inverses until it exists.
fn inverse_fields(field: &FieldDef) -> Vec<FieldDef> {
    let _ = field;
    Vec::new()
}

/// `One2many._condition_to_sql_relational` (fields_relational.py:1209) /
/// `Many2many._condition_to_sql_relational` (`:1770`).
pub fn condition_to_sql_relational(field: &FieldDef, table: &TableSQL, exists: bool, coquery: &Query) -> OdooResult<SQL> {
    match field.ty {
        FieldType::One2many => one2many_condition_to_sql_relational(field, table, exists, coquery),
        FieldType::Many2many => many2many_condition_to_sql_relational(field, table, exists, coquery),
        _ => Err(OdooError::internal(format!("{} is not an x2many field", field.display_name()))),
    }
}

/// `One2many._condition_to_sql_relational` (fields_relational.py:1209).
pub fn one2many_condition_to_sql_relational(field: &FieldDef, table: &TableSQL, exists: bool, coquery: &Query) -> OdooResult<SQL> {
    if coquery.is_empty() {
        return Err(OdooError::internal("expected a non-empty coquery"));
    }
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot generate SQL for {} without a model", field.display_name()))
    })?;
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let inverse_name = super::one2many_inverse_name(field).unwrap_or_default();

    let comodel_class = model.env().registry().get_model(&comodel_name)?;
    let inverse_field = comodel_class
        .field(&inverse_name)
        .ok_or_else(|| OdooError::internal(format!("{} has no field {:?}", comodel_name, inverse_name)))?;
    let compute_sql = false; // Python: inverse_field.compute_sql — unit orm-fields-1
    if !(inverse_field.store == Some(true) || compute_sql) {
        // determine ids1 in model related to ids2
        // TODO should we support this in the future?
        todo!("TODO(port): fields_relational.py:1215 inverses of a non-stored inverse field (needs recordset browsing + _as_query, units orm-records/orm-search)");
    }
    let subselect =
        coquery.subselect(&[SQL::format("%s AS __inverse", [SqlArg::Sql(coquery.table().get(&inverse_name)?)])?])?;
    Ok(SQL::format(
        "%sEXISTS(SELECT FROM %s AS __sub WHERE __inverse = %s)",
        [
            SqlArg::Sql(if exists { SQL::new("")? } else { SQL::new("NOT ")? }),
            SqlArg::Sql(subselect),
            SqlArg::Sql(table.id()?),
        ],
    )?)
}

/// `Many2many._condition_to_sql_relational` (fields_relational.py:1770).
pub fn many2many_condition_to_sql_relational(field: &FieldDef, table: &TableSQL, exists: bool, coquery: &Query) -> OdooResult<SQL> {
    if coquery.is_empty() {
        return Err(OdooError::internal("expected a non-empty coquery"));
    }
    let FieldArgs::Many2many { relation: Some(rel_table), column1: Some(rel_id1), column2: Some(rel_id2), .. } =
        &field.args
    else {
        return Err(OdooError::internal(format!("{} has no relation table", field.display_name())));
    };
    let rel_alias = table.make_alias(&field.name);
    if coquery.where_clause()?.is_truthy() {
        return Ok(SQL::format(
            "%sEXISTS (SELECT 1 FROM %s AS %s WHERE %s = %s AND %s IN %s)",
            [
                SqlArg::Sql(if exists { SQL::new("")? } else { SQL::new("NOT ")? }),
                SqlArg::Sql(SQL::identifier(rel_table)?),
                SqlArg::Sql(SQL::identifier(rel_alias.alias())?),
                SqlArg::Sql(SQL::identifier_sub(rel_alias.alias(), rel_id1)?),
                SqlArg::Sql(table.id()?),
                SqlArg::Sql(SQL::identifier_sub(rel_alias.alias(), rel_id2)?),
                SqlArg::Sql(coquery.subselect(&[])?),
            ],
        )?);
    }
    // case: no constraints on table and we have foreign keys
    // so we can inverse the operator and check existence
    let exists = !exists;
    Ok(SQL::format(
        "%sEXISTS (SELECT 1 FROM %s AS %s WHERE %s = %s)",
        [
            SqlArg::Sql(if exists { SQL::new("NOT ")? } else { SQL::new("")? }),
            SqlArg::Sql(SQL::identifier(rel_table)?),
            SqlArg::Sql(SQL::identifier(rel_alias.alias())?),
            SqlArg::Sql(SQL::identifier_sub(rel_alias.alias(), rel_id1)?),
            SqlArg::Sql(table.id()?),
        ],
    )?)
}

/// `One2many.join(table, kind='LEFT JOIN')` (fields_relational.py:1187).
pub async fn one2many_join(field: &FieldDef, table: &TableSQL, kind: &str) -> OdooResult<TableSQL> {
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot join {} without a model", field.display_name()))
    })?;
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let mut context = Object::new();
    if let Some(field_context) = super::context_of(field) {
        for (key, value) in field_context {
            context.insert(key.clone(), value.clone());
        }
    }
    let _comodel = model.model(&comodel_name).with_context(ContextReplace(context));
    let codomain = super::get_comodel_domain_full(field, model).await?;
    let coquery = comodel_search(&comodel_name, &codomain, true, super::bypass_search_access(field)).await?;

    let inverse_name = super::one2many_inverse_name(field).unwrap_or_default();
    let coalias = table.make_alias(&field.name);
    let condition = SQL::format("%s = %s", [SqlArg::Sql(table.id()?), SqlArg::Sql(coalias.get(&inverse_name)?)])?;
    if coquery.where_clause()?.is_truthy() {
        let cotable_sql = coquery.subselect(&[SQL::format("%s.*", [SqlArg::Sql(coquery.table().sql()?)])?])?;
        table.query().add_join(kind, coalias.alias().to_string(), Some(TableOrName::Sql(cotable_sql)), condition)?;
    } else {
        table.query().add_join(kind, coalias.alias().to_string(), None, condition)?;
    }
    Ok(coalias)
}

/// `Many2many.join(table, kind='LEFT JOIN', *, only_ids=False)`
/// (fields_relational.py:1710).
pub async fn many2many_join(field: &FieldDef, table: &TableSQL, kind: &str, only_ids: bool) -> OdooResult<TableSQL> {
    let _ = (field, table, kind, only_ids);
    todo!("TODO(port): fields_relational.py:1710 uses comodel._search (unit orm-search)")
}

// ---------------------------------------------------------------------------
// TableSQLId (fields_relational.py:1798)
// ---------------------------------------------------------------------------

/// `TableSQLId`: a [`TableSQL`] standing for the `column2` of a many2many
/// relation table; `['id']` is the relation column instead of a real `id`.
#[derive(Clone, Debug)]
pub struct TableSQLId {
    /// The wrapped table (the relation-table alias).
    pub table: TableSQL,
    /// `self._sql_field`.
    sql_field: SQL,
}

impl TableSQLId {
    /// `TableSQLId(alias, field_name, query)`.
    pub fn new(alias: &str, field_name: &str, query: &Query) -> OdooResult<TableSQLId> {
        Ok(TableSQLId {
            table: TableSQL::new(alias.to_string(), None, query.clone()),
            sql_field: SQL::identifier_sub(alias, field_name)?,
        })
    }

    /// `__getitem__('id')` — the wrapped column.
    pub fn id(&self) -> SQL {
        self.sql_field.clone()
    }

    /// `__getitem__(name)`: only `'id'` is supported.
    pub fn get(&self, name: &str) -> OdooResult<SQL> {
        if name == "id" {
            return Ok(self.id());
        }
        Err(OdooError::internal(format!(
            "Only 'id' is supported in TableSQLId({:?})",
            self.table.alias()
        )))
    }
}
