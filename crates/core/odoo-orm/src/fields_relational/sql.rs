//! The SQL generation of the relational fields
//! (`odoo/orm/fields_relational.py`): `to_sql`, `property_to_sql`,
//! `condition_to_sql` and `join` of `Many2one`, `One2many` and `Many2many`,
//! plus the `TableSQLId` helper.
//!
//! The base `Field.to_sql` (fields.py:1357) is ported here as
//! [`base_to_sql`] (the `super().to_sql(table)` of the per-type overrides;
//! the search unit's `field_to_sql` dispatches to the functions below); the
//! comodel searches go through `Records::_search` of the search unit.

use odoo::prelude::*;

use odoo_tools::sql::{SqlArg, SQL};

use crate::domains::{CondValue, Domain};
use crate::fields::{field_key, FieldArgs, FieldDef, FieldType};
use crate::identifiers::Id;
use crate::query::{Query, TableOrName, TableSQL};
use crate::records::Records;

/// The base field SQL (`super().to_sql(table)` of the per-type overrides —
/// fields.py:1357-1409 without the per-type dispatch): the access check, the
/// compute-SQL related traversal, and the stored column identifier.
///
/// The explicit `compute_sql=` parameter is not part of `FieldDef` (the port
/// derives the related-not-stored case, like `field_to_sql` does); the
/// company-dependent expansion waits for the base addon `ir.default` (the
/// same gap as the search unit's `field_to_sql`).
async fn base_to_sql(field: &FieldDef, table: &TableSQL) -> OdooResult<SQL> {
    let Some(model) = table.model() else {
        return Err(OdooError::internal(format!(
            "cannot generate SQL for {} without a model",
            field.display_name()
        )));
    };
    // Python: model.check_field_access(self, 'read') — a no-op in superuser
    // mode
    if !model.env().su() {
        model
            .call(
                "check_field_access",
                &[Value::from(field.name.as_str()), Value::from("read")],
                &Object::new(),
            )
            .await?;
    }
    // Python: `if self.compute_sql:` — the explicit `compute_sql=` parameter
    if let Some(compute_sql) = &field.compute_sql {
        let table = if field.compute_sudo == Some(true) { table.sudo(true) } else { table.clone() };
        let model = table.model().cloned().unwrap_or_else(|| model.clone());
        return crate::models_search::field_sql::compute_sql_of(compute_sql, &model, &table).await;
    }
    let compute_sql = field.related.is_some() && field.store != Some(true);
    if compute_sql {
        let table = if field.compute_sudo == Some(true) { table.sudo(true) } else { table.clone() };
        let model = table.model().cloned().unwrap_or_else(|| model.clone());
        return crate::models_search::field_sql::compute_sql_related(field, &model, &table).await;
    }
    if field.store != Some(true) || field.column_type().is_none() {
        if field.related.is_some() {
            // Python: traverse_related
            return crate::models_search::field_sql::compute_sql_related(field, model, table).await;
        }
        return Err(OdooError::internal(format!(
            "Cannot convert {} to SQL because it is not stored",
            field.display_name()
        )));
    }
    // Python: SQL.identifier(table._alias, self.name, to_flush=self) — the
    // port's SQL carries no to_flush metadata.
    let sql_field = SQL::identifier_sub(table.alias(), &field.name)?;
    if field.company_dependent {
        todo!("TODO(port): fields.py:1378 company-dependent to_sql uses ir.default._search and get_company_dependent_fallback (unit base-res-config/orm-crud)")
    }
    Ok(sql_field)
}

/// The base condition SQL (`Field._condition_to_sql`, fields.py:1432) — the
/// search unit's implementation (the like family, the in/not-in null
/// rewrites, inequalities, `any!` over a query).
async fn base_condition_to_sql(
    field: &FieldDef,
    table: &TableSQL,
    field_expr: &str,
    operator: &str,
    value: &CondValue,
) -> OdooResult<SQL> {
    crate::models_search::base_condition_to_sql(field, table, field_expr, operator, value).await
}

/// `comodel._search(domain, active_test=..., bypass_access=...)`: the comodel
/// of the field, with the field's context (Python:
/// `model.env[self.comodel_name].with_context(**self.context)`).
async fn comodel_search(
    model: &Records,
    field: &FieldDef,
    domain: &Domain,
    active_test: bool,
    bypass_access: bool,
) -> OdooResult<Query> {
    let comodel = match super::context_of(field) {
        Some(context) => model.model(field.comodel().unwrap_or_default()).with_context(context),
        None => model.model(field.comodel().unwrap_or_default()),
    };
    // Box::pin cuts the async cycle: the search builds its order SQL, which
    // joins relations again through the functions of this module
    Box::pin(comodel._search(domain, 0, None, None, active_test, bypass_access)).await
}

// ---------------------------------------------------------------------------
// Many2one
// ---------------------------------------------------------------------------

/// `Many2one.to_sql(table)` (fields_relational.py:465).
pub async fn many2one_to_sql(field: &FieldDef, table: &TableSQL) -> OdooResult<SQL> {
    let sql_field = base_to_sql(field, table).await?;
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
    // Python: `cotable[property_name]` — the FieldSQL expression of the
    // field `property_name` on the joined table (`Field.to_sql`)
    cotable.get_field_sql(property_name).await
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
        return base_condition_to_sql(field, table, field_expr, operator, value).await;
    }
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot generate SQL for {} without a model", field.display_name()))
    })?;
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let comodel_class = model.env().registry().get_model(&comodel_name)?;
    // Python: `sql_field = table[field_expr]` — the column expression of the
    // field (`Field.to_sql`)
    let sql_field = crate::models_search::field_to_sql(
        model.class().get_field(field_expr)?,
        table,
    )
    .await?;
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
        // Python: `sql = codomain._to_sql(cotable)`; the company-dependent
        // wrapper (`_condition_to_sql_company`) is applied by the caller
        // (`condition_to_sql`, fields.py:1427-1430), like on the base path
        let mut sql = codomain.to_sql(&cotable).await?;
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
        // Python: `comodel._search(value, active_test=False,
        // bypass_access=bypass_access)`
        CondValue::Domain(domain) => comodel_search(model, field, domain, false, bypass_access).await?.subselect(&[]),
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
        // Python: `coquery = comodel._search(Domain.TRUE, active_test=False)`
        // — the joined table is restricted to the comodel records the user
        // can see. Box::pin cuts the async cycle: the comodel search builds
        // its order SQL, which joins relations again through this function
        let comodel = model
            .model(&comodel_name)
            .with_context(vals! {"_generating_sql_for_fields": true});
        let coquery = Box::pin(comodel._search(&Domain::true_(), 0, None, None, false, false)).await?;
        if coquery.where_clause()?.is_truthy() {
            // Python: coalias = table._make_alias(f'{self.name}__{model.env.uid}')
            coalias = table.make_alias(&format!("{}__{}", field.name, model.env().uid()));
            let select = SQL::format("%s.*", [SqlArg::Sql(coquery.table().sql()?)])?;
            cotable_sql = Some(coquery.subselect(&[select])?);
        } else {
            coalias = table.make_alias(&field.name);
            cotable_sql = None;
        }
    }
    if kind == "LEFT JOIN" && !can_be_null && cotable_sql.is_none() {
        // [PERF]: 'JOIN' has better performance than 'LEFT JOIN' when the
        // field is NOT NULL and the left table is the main query table or
        // already connected via JOIN (fields_relational.py:570-578)
        let join_sql = SQL::new("JOIN")?;
        let table_kind = table.query().join_kind(table.alias())?;
        if table_kind.is_none() || table_kind.is_some_and(|kind| kind == join_sql) {
            kind = "JOIN".to_string();
        }
    }
    // Python binds the comodel on the alias (`table._make_alias(link,
    // comodel)`), so `add_join` derives the joined table from it — the
    // comodel's table, or the subselect when the join is restricted
    let coalias = coalias.with_model(model.model(&comodel_name));
    table.query().add_join(
        &kind,
        coalias.clone(),
        cotable_sql.map(TableOrName::Sql),
        SQL::format(
            "%s = %s",
            [
                SqlArg::Sql(table.get(&field.name)?),
                SqlArg::Sql(coalias.id()?),
            ],
        )?,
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
    // Python: `comodel = table._model.env[self.comodel_name].with_context(**self.context)`
    // — built by [`comodel_search`] on use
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
            // usually the case for one2many) — fields_relational.py:873-877
            for invf in inverse_fields(model, field)? {
                if invf.column_type().is_some()
                    && !model.env().registry().not_null_fields.contains(&field_key(&invf.model_name, &invf.name))
                {
                    domain = domain.and_(Domain::condition(invf.name.as_str(), "!=", Value::Bool(false)));
                }
            }
            comodel_search(model, field, &domain, true, bypass_access).await?
        }
        CondValue::Query(query) => query.clone(),
        CondValue::Sql(sql) => {
            let domain = field_domain.and_(Domain::condition("id", "any!", CondValue::Sql(sql.clone())));
            comodel_search(model, field, &domain, false, true).await?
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
        return Ok(Domain::Bool(!exists).to_sql(table).await?);
    }
    condition_to_sql_relational(field, table, exists, &query).await
}

/// The inverse fields of a relational field (Python:
/// `registry.field_inverses[self]`): the keys of the collector resolved to
/// their composed fields.
fn inverse_fields(model: &Records, field: &FieldDef) -> OdooResult<Vec<FieldDef>> {
    let registry = model.env().registry();
    let inverses = registry.field_inverses()?;
    let mut result = Vec::new();
    for key in inverses.get(&field_key(&field.model_name, &field.name)) {
        let class = registry.get_model(&key.0)?;
        let invf = class
            .field(&key.1)
            .ok_or_else(|| OdooError::internal(format!("{} has no field {:?}", key.0, key.1)))?
            .clone();
        result.push(invf);
    }
    Ok(result)
}

/// `One2many._condition_to_sql_relational` (fields_relational.py:1209) /
/// `Many2many._condition_to_sql_relational` (`:1770`).
pub async fn condition_to_sql_relational(field: &FieldDef, table: &TableSQL, exists: bool, coquery: &Query) -> OdooResult<SQL> {
    match field.ty {
        FieldType::One2many => one2many_condition_to_sql_relational(field, table, exists, coquery).await,
        FieldType::Many2many => many2many_condition_to_sql_relational(field, table, exists, coquery),
        _ => Err(OdooError::internal(format!("{} is not an x2many field", field.display_name()))),
    }
}

/// `One2many._condition_to_sql_relational` (fields_relational.py:1209).
pub async fn one2many_condition_to_sql_relational(
    field: &FieldDef,
    table: &TableSQL,
    exists: bool,
    coquery: &Query,
) -> OdooResult<SQL> {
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
    // Python: `inverse_field.compute_sql` — set at setup on the related
    // fields that are not stored; the port derives it (see `base_to_sql`)
    let inverse_compute_sql = inverse_field.has_compute_sql();
    if !(inverse_field.store == Some(true) || inverse_compute_sql) {
        // determine ids1 in model related to ids2 (fields_relational.py:1215-
        // 1229): browse the comodel records the query selects, read the
        // inverse field on each, and select `model` over the resulting ids
        let ids = coquery.get_result_ids().await?;
        let recs = model
            .model(&comodel_name)
            .sudo(true)
            .browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>());
        let mut inverse_ids: Vec<Id> = Vec::new();
        for rec in recs.iter() {
            let value = rec.field_get(inverse_field).await?;
            match &value {
                Value::Null | Value::Bool(false) => {}
                Value::Array(items) => {
                    for item in items {
                        inverse_ids.push(Id::from_value(item)?);
                    }
                }
                _ => inverse_ids.push(Id::from_value(&value)?),
            }
        }
        let inverses = if inverse_field.ty.is_relational() {
            // Python: `inverse_field.__get__(recs)` — the related records
            let target = inverse_field.comodel().unwrap_or(&comodel_name).to_string();
            recs.env().model(&target).browse(inverse_ids)
        } else {
            // int values, map them
            model.browse(inverse_ids)
        };
        let subselect = inverses._as_query(false)?.subselect(&[])?;
        let operator = crate::utils::SQL_OPERATORS
            .get(if exists { "in" } else { "not in" })
            .cloned()
            .ok_or_else(|| OdooError::internal("invalid SQL operator"))?;
        return SQL::format(
            "%s%s%s",
            [SqlArg::Sql(table.id()?), SqlArg::Sql(operator), SqlArg::Sql(subselect)],
        );
    }
    let subselect = coquery.subselect(&[SQL::format(
        "%s AS __inverse",
        [SqlArg::Sql(coquery.table().get_field_sql(&inverse_name).await?)],
    )?])?;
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
    let codomain = super::get_comodel_domain_full(field, model).await?;
    let coquery = comodel_search(model, field, &codomain, true, super::bypass_search_access(field)).await?;

    let inverse_name = super::one2many_inverse_name(field).unwrap_or_default();
    // Python binds the comodel on the alias, so `add_join` derives the joined
    // table from it
    let coalias = table.make_alias(&field.name).with_model(model.model(&comodel_name));
    let condition = SQL::format("%s = %s", [SqlArg::Sql(table.id()?), SqlArg::Sql(coalias.get(&inverse_name)?)])?;
    if coquery.where_clause()?.is_truthy() {
        let cotable_sql = coquery.subselect(&[SQL::format("%s.*", [SqlArg::Sql(coquery.table().sql()?)])?])?;
        table.query().add_join(kind, coalias.clone(), Some(TableOrName::Sql(cotable_sql)), condition)?;
    } else {
        table.query().add_join(kind, coalias.clone(), None, condition)?;
    }
    Ok(coalias)
}

/// `Many2many.join(table, kind='LEFT JOIN', *, only_ids=False)`
/// (fields_relational.py:1710).
pub async fn many2many_join(field: &FieldDef, table: &TableSQL, kind: &str, only_ids: bool) -> OdooResult<TableSQL> {
    if field.store != Some(true) {
        // traverse_related, skip last one if not stored
        // (fields_relational.py:1714-1727): join the related m2m field on
        // the table the related path leads to
        let Some(related) = field.related.as_deref() else {
            return Err(OdooError::internal(format!(
                "Cannot join a non-stored many2many field: {}",
                field.display_name()
            )));
        };
        let mut traverse = table.clone();
        if field.compute_sudo == Some(true) {
            traverse = traverse.sudo(true);
        }
        // Python: `for fname in self.related.split('.')[:-1]: traverse =
        // traverse[fname]` — each m2o step joins the comodel (the property
        // access), the last step is the m2m field itself
        let mut current_model = traverse.model().cloned().ok_or_else(|| OdooError::internal("cannot join without a model"))?;
        let fnames: Vec<&str> = related.split('.').collect();
        let mut related_field = current_model.class().get_field(fnames[0])?.clone();
        for fname in &fnames[1..] {
            if !matches!(related_field.ty, FieldType::Many2one) {
                return Err(OdooError::internal(format!(
                    "Invalid field property {fname} on {}",
                    related_field.display_name()
                )));
            }
            traverse = many2one_join(&related_field, &traverse, "LEFT JOIN").await?;
            current_model = current_model.model(related_field.comodel().unwrap_or_default());
            related_field = current_model.class().get_field(fname)?.clone();
        }
        // Box::pin: an async fn cannot recurse (the related field may itself
        // be related, in principle)
        return Box::pin(many2many_join(&related_field, &traverse, kind, only_ids)).await;
    }

    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot join {} without a model", field.display_name()))
    })?;
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let codomain = super::get_comodel_domain_full(field, model).await?;
    let coquery = comodel_search(model, field, &codomain, true, super::bypass_search_access(field)).await?;

    let FieldArgs::Many2many { relation: Some(rel_table), column1: Some(rel_id1), column2: Some(rel_id2), .. } =
        &field.args
    else {
        return Err(OdooError::internal(format!("{} has no relation table", field.display_name())));
    };
    let rel_alias = table.make_alias(&format!("{}__rel", field.name));
    let rel_alias_name = rel_alias.alias().to_string();
    let condition = SQL::format(
        "%s = %s",
        [
            SqlArg::Sql(table.id()?),
            SqlArg::Sql(SQL::identifier_sub(&rel_alias_name, rel_id1)?),
        ],
    )?;
    if only_ids {
        // Python: `result_id = TableSQLId(rel_alias._alias, rel_id2,
        // table._query)` — the returned table resolves `id` to the relation
        // column `column2`
        let result_id = SQL::identifier_sub(&rel_alias_name, rel_id2)?;
        let condition = if coquery.where_clause()?.is_truthy() {
            SQL::format(
                "%s AND %s IN %s",
                [SqlArg::Sql(condition), SqlArg::Sql(result_id.clone()), SqlArg::Sql(coquery.subselect(&[])?)],
            )?
        } else {
            condition
        };
        table
            .query()
            .add_join(kind, rel_alias, Some(TableOrName::Name(rel_table.to_string())), condition)?;
        return Ok(TableSQL::new(rel_alias_name, None, table.query().clone()).with_id_column(result_id));
    }
    table
        .query()
        .add_join(kind, rel_alias, Some(TableOrName::Name(rel_table.to_string())), condition)?;
    // the comodel side of the relation
    let comodel = model.model(&comodel_name);
    let coalias = table.make_alias(&field.name).with_model(comodel);
    let condition = SQL::format(
        "%s = %s",
        [
            SqlArg::Sql(SQL::identifier_sub(&rel_alias_name, rel_id2)?),
            SqlArg::Sql(coalias.id()?),
        ],
    )?;
    if coquery.where_clause()?.is_truthy() {
        let cotable_sql = coquery.subselect(&[SQL::format("%s.*", [SqlArg::Sql(coquery.table().sql()?)])?])?;
        table.query().add_join(kind, coalias.clone(), Some(TableOrName::Sql(cotable_sql)), condition)?;
    } else {
        table.query().add_join(kind, coalias.clone(), None, condition)?;
    }
    Ok(coalias)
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
