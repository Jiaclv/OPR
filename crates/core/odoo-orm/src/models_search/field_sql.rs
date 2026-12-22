//! The field-SQL generation of `odoo/orm/fields.py` and `fields_relational.py`
//! that the first-wave units left as `todo!()` for this unit: `Field.to_sql`
//! (fields.py:1357), `Field.property_to_sql` (`:1411`, the per-type versions
//! of `fields_temporal.py:82` / `fields_relational.py:479`),
//! `Field.condition_to_sql` (`:1419`, `_condition_to_sql` `:1432`, the Boolean
//! override of `fields_misc.py:36`), `Field._compute_sql_related`
//! (`fields.py:776`), `Field.filter_function` (`fields.py:1570`) and the
//! `join` dispatch of the relational fields (`fields_relational.py:551`,
//! `:1187`, `:1710`).
//!
//! These are `pub` free functions so that the integrator can wire the call
//! sites of the landed units to them (see the status file, "For the
//! integrator"):
//!
//! - `query.rs` `TableSQL::get` / `TableSQL::join_field` / `FieldSQL::property`
//!   ← [`field_to_sql`] / [`field_join`] / [`property_to_sql`]
//! - `fields_relational/sql.rs` `base_to_sql`, `base_condition_to_sql`,
//!   `comodel_search` ← [`field_to_sql`], [`base_condition_to_sql`],
//!   `Records::_search` (models_search.rs)
//! - `domains/condition.rs` `DomainCondition::to_sql` / `_as_predicate`
//!   ← [`condition_to_sql`] / [`filter_function`]

use std::sync::Arc;

use odoo::prelude::*;

use once_cell::sync::Lazy;
use regex::Regex;

use odoo_tools::misc::remove_accents;
use odoo_tools::sql::{SqlArg, SQL};

use crate::domains::operators::NEGATIVE_CONDITION_OPERATORS;
use crate::domains::value::CondValue;
use crate::fields::{field_key, ExpressionGetter, FieldDef, FieldType, IndexSpec};
use crate::method::Ret;
use crate::query::{FieldSQL, TableSQL};
use crate::records::Records;
use crate::utils::{READ_GROUP_NUMBER_GRANULARITY, READ_GROUP_TIME_GRANULARITY, SQL_OPERATORS};

/// The `falsy_value` of a field (fields.py:265 and the class attributes of
/// the subclasses: Boolean `False`, the integer family `0`, the float family
/// `0.0`, the string family `''`; everything else `None`).
pub fn falsy_value(field: &FieldDef) -> Option<Value> {
    match field.ty {
        FieldType::Boolean => Some(Value::Bool(false)),
        FieldType::Integer | FieldType::Id | FieldType::Many2oneReference => Some(Value::Int(0)),
        FieldType::Float | FieldType::Monetary => Some(Value::Float(0.0)),
        FieldType::Char | FieldType::Text | FieldType::Html => Some(Value::from("")),
        _ => None,
    }
}

/// Whether the field is a text type in the database (`is_text`,
/// fields.py:265; `True` on the `_String` fields, fields_textual.py:31).
fn is_text(field: &FieldDef) -> bool {
    matches!(field.ty, FieldType::Char | FieldType::Text | FieldType::Html)
}

/// The `SQL_OPERATORS` entry of an operator.
fn sql_operator(operator: &str) -> OdooResult<SQL> {
    SQL_OPERATORS
        .get(operator)
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("invalid operator {operator:?}")))
}

/// The debug form of a condition value, for the error messages.
fn value_debug(value: &CondValue) -> String {
    format!("{value:?}")
}

// ---------------------------------------------------------------------------
// Field.to_sql (fields.py:1357)
// ---------------------------------------------------------------------------

/// `Field.to_sql(table)` (fields.py:1357): an SQL object that represents the
/// value of the field from the given table alias. The per-type overrides
/// (`Many2one.to_sql`, the x2many refusal) are dispatched by type, like
/// Python's method resolution did.
pub async fn field_to_sql(field: &FieldDef, table: &TableSQL) -> OdooResult<SQL> {
    match field.ty {
        FieldType::Many2one => return crate::fields_relational::sql::many2one_to_sql(field, table).await,
        FieldType::One2many | FieldType::Many2many => {
            return crate::fields_relational::sql::multi_to_sql(field);
        }
        _ => {}
    }
    let Some(model) = table.model() else {
        return Err(OdooError::internal(format!(
            "cannot generate SQL for {} without a model",
            field.display_name()
        )));
    };
    // Python: model.check_field_access(self, 'read') — a no-op in superuser
    // mode, so the port skips it there; otherwise it goes through the method
    // chain (unit orm-access).
    if !model.env().su() {
        model
            .call(
                "check_field_access",
                &[Value::from(field.name.as_str()), Value::from("read")],
                &Object::new(),
            )
            .await?;
    }
    // Python: `if self.compute_sql:` (fields.py:1365) — the explicit
    // `compute_sql=` parameter; the SQL of a related field that is not
    // stored is set automatically (fields.py:689) and produced below
    if let Some(compute_sql) = &field.compute_sql {
        let table = if field.compute_sudo == Some(true) { table.sudo(true) } else { table.clone() };
        let model = table
            .model()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("cannot compute the SQL of {} without a model", field.display_name())))?;
        return compute_sql_of(compute_sql, &model, &table).await;
    }
    let compute_sql = field.related.is_some() && field.store != Some(true);
    if compute_sql {
        let table = if field.compute_sudo == Some(true) { table.sudo(true) } else { table.clone() };
        let model = table.model().cloned().unwrap_or_else(|| model.clone());
        return compute_sql_related(field, &model, &table).await;
    }
    if field.store != Some(true) || field.column_type().is_none() {
        if field.related.is_some() {
            // Python: traverse_related
            return compute_sql_related(field, model, table).await;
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
        // Python: company_id = model.env.context.get('sql_company_id') — an
        // SQL object in the context, compared against the company of each
        // default in an `ir.default._search` with a `Domain.custom`: no Value
        // carries that yet.
        if model.env().context().contains_key("sql_company_id") {
            todo!("TODO(port): fields.py:1380 the 'sql_company_id' context holds an SQL object (ir.default._search with a Domain.custom), which has no Value form");
        }
        // Python: company_id = str(model.env.company.id)
        //        fallback = self.get_company_dependent_fallback(model)
        //        fallback = self.convert_to_column(self.convert_to_write(fallback, model), model)
        let company_id = model.env().company().await?.id()?.as_i64().unwrap_or_default().to_string();
        let fallback = field.get_company_dependent_fallback(model).await?;
        let fallback = field.convert_to_write(&fallback, model).await?;
        let fallback = field.convert_to_column(&fallback, model, false).await?;
        let column_type = field.sql_column_type()?;
        let sql_field = SQL::format(
            r#"COALESCE(%s->(%s::"varchar"),to_jsonb(%s::%s))"#,
            [
                SqlArg::Sql(sql_field),
                SqlArg::Value(Value::from(company_id)),
                SqlArg::Value(fallback),
                SqlArg::Sql(column_type.clone()),
            ],
        )?;
        if matches!(field.ty, FieldType::Boolean | FieldType::Integer | FieldType::Float | FieldType::Monetary) {
            return SQL::format("(%s)::%s", [SqlArg::Sql(sql_field), SqlArg::Sql(column_type)]);
        }
        // here the specified value for a company might be NULL e.g. '{"1": null}'::jsonb
        return SQL::format("(%s->>0)::%s", [SqlArg::Sql(sql_field), SqlArg::Sql(column_type)]);
    }
    Ok(sql_field)
}

/// `determine(self.compute_sql, model, table)` (fields.py:1369): run the SQL
/// producer of the field.
///
/// A method receives the table as a token ([`TableSQL::to_token`]) and takes
/// it back with [`TableSQL::from_token`], so that it can join tables through
/// the query (`TableSQL::get_path_sql`, `join_field`); it returns the SQL
/// text — a plain string, or the pair `[sql, params]` of a parameterised
/// statement (`SQL::sql_tuple`). A closure receives the records and the table
/// itself.
pub async fn compute_sql_of(
    compute_sql: &crate::fields::ComputeSqlSpec,
    model: &Records,
    table: &TableSQL,
) -> OdooResult<SQL> {
    use crate::fields::ComputeSqlSpec;
    use odoo_tools::sql::SqlArg;
    match compute_sql {
        ComputeSqlSpec::Name(name) => {
            let token = table.to_token()?;
            let result = model.call(name, &[token.clone()], &Object::new()).await;
            TableSQL::release_token(&token);
            let Ret::Value(value) = result? else {
                return Err(OdooError::internal(format!(
                    "{} did not return SQL for {}",
                    name,
                    model.model_name()
                )));
            };
            match &value {
                Value::Str(sql) => SQL::new(sql.as_str()),
                Value::Array(parts) if parts.len() == 2 => {
                    let Value::Str(sql) = &parts[0] else {
                        return Err(OdooError::internal(format!(
                            "{name} returned an invalid [sql, params] pair for {}",
                            model.model_name()
                        )));
                    };
                    let Value::Array(params) = &parts[1] else {
                        return Err(OdooError::internal(format!(
                            "{name} returned an invalid [sql, params] pair for {}",
                            model.model_name()
                        )));
                    };
                    SQL::format(sql.as_str(), params.iter().map(|param| SqlArg::Value(param.clone())))
                }
                _ => Err(OdooError::internal(format!(
                    "{name} returned an invalid SQL value for {}",
                    model.model_name()
                ))),
            }
        }
        ComputeSqlSpec::Closure(closure) => closure(model, table).await,
    }
}

/// `Field._compute_sql_related(model, table)` (fields.py:776): traverse the
/// `related` path — each relational step joins the comodel (through the
/// many2one `property_to_sql`), the last step is the field itself.
pub async fn compute_sql_related(field: &FieldDef, model: &Records, table: &TableSQL) -> OdooResult<SQL> {
    debug_assert!(field.related.is_some() && field.store != Some(true));
    let related = field.related.as_deref().unwrap_or_default();
    let fnames: Vec<&str> = related.split('.').collect();
    // Python: `if self.compute_sudo and not env.su: table = table._sudo()` —
    // the final rebinding to the original environment changes no SQL text.
    let table = if field.compute_sudo == Some(true) && !model.env().su() { table.sudo(true) } else { table.clone() };
    let Some(current_model) = table.model().cloned() else {
        return Err(OdooError::internal(format!(
            "cannot traverse the related field {} without a model",
            field.display_name()
        )));
    };
    // The traversal: `sql = table[fname]` per name, where an m2o property
    // access joins the comodel and returns the comodel field's SQL
    // (fields_relational.py:479).
    let mut current_model = current_model;
    let mut current_field = current_model.class().get_field(fnames[0])?.clone();
    let mut current_table = table.clone();
    // Box::pin cuts the field_to_sql ↔ compute_sql_related recursion: a
    // related field may traverse through another related field.
    let mut sql_expr = Box::pin(field_to_sql(&current_field, &current_table)).await?;
    for fname in &fnames[1..] {
        // Python: `sql = sql[fname]` — FieldSQL.__getitem__ → property_to_sql.
        // A many2one traverses the model; the other types have no property.
        if current_field.ty != FieldType::Many2one {
            return Err(OdooError::internal(format!(
                "Invalid field property {fname:?} on {}",
                current_field.display_name()
            )));
        }
        let cotable = crate::fields_relational::sql::many2one_join(&current_field, &current_table, "LEFT JOIN").await?;
        current_model = current_model.model(current_field.comodel().unwrap_or_default());
        current_table = cotable.with_model(current_model.clone());
        current_field = current_model.class().get_field(fname)?.clone();
        sql_expr = Box::pin(field_to_sql(&current_field, &current_table)).await?;
    }
    Ok(sql_expr)
}

// ---------------------------------------------------------------------------
// Field.property_to_sql (fields.py:1411 and the per-type overrides)
// ---------------------------------------------------------------------------

/// `Field.property_to_sql(field_sql, property_name)` (fields.py:1411): the
/// base implementation refuses any property; the date/datetime and many2one
/// subclasses give it a meaning (dispatched by type below).
pub async fn property_to_sql(field: &FieldDef, field_sql: &FieldSQL, property_name: &str) -> OdooResult<SQL> {
    match field.ty {
        FieldType::Many2one => {
            crate::fields_relational::sql::many2one_property_to_sql(field, field_sql, property_name).await
        }
        FieldType::Date | FieldType::Datetime => {
            let Some(model) = field_sql.table().model() else {
                return Err(OdooError::internal(format!(
                    "cannot generate SQL for {} without a model",
                    field.display_name()
                )));
            };
            generic_property_to_sql(field.ty.python_name(), field_sql.sql(), property_name, model)
        }
        FieldType::Properties => {
            // Python: the JOIN on the JSON array of the property
            // (fields_properties.py:686); `get_property_definition` is landed
            // (models_schema.rs) and called through the chain
            crate::fields_properties::property_to_sql(field, field_sql, property_name).await
        }
        _ => Err(OdooError::internal(format!(
            "Invalid field property {property_name:?} on {}",
            field.display_name()
        ))),
    }
}

/// `Date/Datetime._generic_property_to_sql(ftype, sql_expr, property_name,
/// model)` (fields_temporal.py:86): a granularity applied to a date/datetime
/// expression. `pub(crate)` so the Properties branches (`fields_properties.
/// py:772/783`, unit orm-fields-2) can call it through
/// `SQLWithProperty.property_func`.
pub(crate) fn generic_property_to_sql(ftype: &str, mut sql_expr: SQL, property_name: &str, model: &Records) -> OdooResult<SQL> {
    if ftype == "datetime" {
        if let Some(timezone) = model.env().context().get("tz").and_then(Value::as_str) {
            // only use the timezone from the context
            if timezone.parse::<chrono_tz::Tz>().is_ok() {
                sql_expr = SQL::format(
                    "timezone(%s, timezone('UTC', %s))",
                    [SqlArg::Value(Value::from(timezone)), SqlArg::Sql(sql_expr)],
                )?;
            } else {
                log::warn!("Grouping in unknown / legacy timezone {timezone:?}");
            }
        }
    }
    if property_name == "tz" {
        // set only the timezone
        return Ok(sql_expr);
    }
    if let Some(granularity) = READ_GROUP_NUMBER_GRANULARITY.get(property_name) {
        return SQL::format(
            "date_part(%s, %s)",
            [SqlArg::Value(Value::from(*granularity)), SqlArg::Sql(sql_expr)],
        );
    }
    if property_name == "week" {
        // Python: first_week_day = int(get_lang(model.env).week_start) - 1 —
        // `get_lang` reads the `res.lang` records (the base addon, not ported
        // yet).
        let _ = model;
        todo!("TODO(port): fields_temporal.py:102 week granularity uses get_lang(model.env).week_start (base addon res.lang)")
    }
    if READ_GROUP_TIME_GRANULARITY.contains_key(property_name) {
        sql_expr = SQL::format(
            "date_trunc(%s, %s::timestamp)",
            [SqlArg::Value(Value::from(property_name)), SqlArg::Sql(sql_expr)],
        )?;
    } else {
        let all = READ_GROUP_ALL_TIME_GRANULARITY_KEYS.join(", ");
        return Err(OdooError::internal(format!(
            "Error when processing the granularity {property_name} is not supported. Only {all} are supported"
        )));
    }
    if ftype == "date" {
        // If the granularity uses date_trunc, we need to convert the
        // timestamp back to a date.
        sql_expr = SQL::format("%s::date", [SqlArg::Sql(sql_expr)])?;
    }
    Ok(sql_expr)
}

/// The keys of `READ_GROUP_ALL_TIME_GRANULARITY`, time granularities first,
/// for the error messages of [`generic_property_to_sql`].
static READ_GROUP_ALL_TIME_GRANULARITY_KEYS: Lazy<Vec<&'static str>> = Lazy::new(|| {
    READ_GROUP_TIME_GRANULARITY
        .keys()
        .copied()
        .chain(READ_GROUP_NUMBER_GRANULARITY.keys().copied())
        .collect()
});

// ---------------------------------------------------------------------------
// Field.condition_to_sql (fields.py:1419) and _condition_to_sql (:1432)
// ---------------------------------------------------------------------------

/// `Field.condition_to_sql(table, field_expr, operator, value)`
/// (fields.py:1419): the per-type dispatch (the relational fields and
/// Boolean override it), then the company-dependent wrapper.
pub async fn condition_to_sql(
    field: &FieldDef,
    table: &TableSQL,
    field_expr: &str,
    operator: &str,
    value: &CondValue,
) -> OdooResult<SQL> {
    let sql_expr = match field.ty {
        FieldType::Many2one => {
            crate::fields_relational::sql::many2one_condition_to_sql(field, table, field_expr, operator, value).await?
        }
        FieldType::One2many | FieldType::Many2many => {
            crate::fields_relational::sql::multi_condition_to_sql(field, table, field_expr, operator, value).await?
        }
        FieldType::Boolean => {
            if operator == "in" || operator == "not in" {
                boolean_condition_to_sql(field, table, field_expr, operator, value).await?
            } else {
                base_condition_to_sql(field, table, field_expr, operator, value).await?
            }
        }
        _ => base_condition_to_sql(field, table, field_expr, operator, value).await?,
    };
    if field.company_dependent {
        return condition_to_sql_company(field, table, sql_expr, field_expr, operator, value).await;
    }
    Ok(sql_expr)
}

/// `Boolean._condition_to_sql` (fields_misc.py:36): express the conditions as
/// `(field_expr, 'in', possible_values)`.
async fn boolean_condition_to_sql(
    field: &FieldDef,
    table: &TableSQL,
    field_expr: &str,
    operator: &str,
    value: &CondValue,
) -> OdooResult<SQL> {
    // Python: `sql_field = table[field_expr]` — the field must exist on the
    // model (TableSQL.__getitem__ raises otherwise); the port generates the
    // expression through `field_to_sql`.
    let sql_field = if let Some(model) = table.model() {
        let expr_field = model.class().get_field(field_expr)?;
        field_to_sql(expr_field, table).await?
    } else {
        table.get(field_expr)?
    };
    let _ = field;
    let in_values: Vec<bool> = value.as_value_list().iter().map(Value::to_bool).collect();
    // express all conditions as (field_expr, 'in', possible_values)
    let possible_values: Vec<bool> = if operator == "in" {
        in_values
    } else {
        // operator == 'not in'
        [true, false].into_iter().filter(|v| !in_values.contains(v)).collect()
    };
    let mut unique = possible_values.clone();
    unique.sort();
    unique.dedup();
    if unique.len() != 1 {
        // Python: `SQL("TRUE") if possible_values else SQL("FALSE")`
        return if possible_values.is_empty() { SQL::new("FALSE") } else { SQL::new("TRUE") };
    }
    if unique.contains(&true) {
        SQL::format("%s IS TRUE", [SqlArg::Sql(sql_field)])
    } else {
        SQL::format("%s IS NOT TRUE", [SqlArg::Sql(sql_field)])
    }
}

/// `Field._condition_to_sql(table, field_expr, operator, value)`
/// (fields.py:1432): the base implementation — 'in', the like family,
/// inequalities, 'any!' over a query, and the null-comparison rewrites.
pub async fn base_condition_to_sql(
    field: &FieldDef,
    table: &TableSQL,
    field_expr: &str,
    operator: &str,
    value: &CondValue,
) -> OdooResult<SQL> {
    let Some(model) = table.model() else {
        return Err(OdooError::internal(format!(
            "cannot generate SQL for {} without a model",
            field.display_name()
        )));
    };
    let Some((fname, property_name)) = crate::utils::parse_field_expr(field_expr) else {
        return Err(OdooError::internal(format!("Invalid field expression {field_expr:?}")));
    };
    // Python: `sql_field = table[fname]` — the field must exist on the model.
    let fname_field = model.class().field(&fname).ok_or_else(|| {
        OdooError::internal(format!("Invalid field {fname:?} on model {:?}", model.model_name()))
    })?;
    let mut sql_field = field_to_sql(&fname_field, table).await?;
    // reading a property keeps the value as-is
    let is_property = property_name.is_some();
    if let Some(property_name) = &property_name {
        let field_sql = FieldSQL::new(table.clone(), &fname_field, sql_field.clone());
        sql_field = property_to_sql(&fname_field, &field_sql, property_name).await?;
    }

    // support for SQL value
    if SQL_OPERATORS.contains_key(operator) && matches!(value, CondValue::Sql(_)) {
        return Err(OdooError::internal(format!(
            "Unexpected SQL in condition ({field_expr:?}, {operator:?}, <SQL>), use Domain.custom() instead"
        )));
    }

    // nullability
    let can_be_null = !model
        .env()
        .registry()
        .not_null_fields
        .contains(&field_key(&field.model_name, &field.name));

    // operator: in (equality)
    if operator == "in" || operator == "not in" {
        let items = value.as_value_list();
        let mut params: Vec<Value> = Vec::new();
        for item in &items {
            // Python: `for v in value if v is not False and v is not None`
            if !matches!(item, Value::Bool(false)) && !item.is_null() {
                params.push(value_to_column(&fname_field, item, model, is_property).await?);
            }
        }
        let mut null_in_condition = params.len() < items.len();
        // if we have a value treated as null
        if let Some(null_value) = falsy_value(field) {
            let null_value = value_to_column(&fname_field, &null_value, model, is_property).await?;
            if params.iter().any(|p| p.py_eq(&null_value)) {
                null_in_condition = true;
            } else if null_in_condition {
                params.push(null_value);
            }
        }
        let sql = if params.is_empty() {
            None
        } else {
            Some(SQL::format(
                "%s%s%s",
                [
                    SqlArg::Sql(sql_field.clone()),
                    SqlArg::Sql(sql_operator(operator)?),
                    SqlArg::Value(Value::Tuple(params)),
                ],
            )?)
        };
        if (operator == "in") == null_in_condition {
            // field in {val, False} => field IN vals OR field IS NULL
            // field not in {val} => field NOT IN vals OR field IS NULL
            if !can_be_null {
                return Ok(sql.unwrap_or_else(|| SQL::new("FALSE").expect("FALSE")));
            }
            let sql_null = SQL::format("%s IS NULL", [SqlArg::Sql(sql_field)])?;
            return match sql {
                Some(sql) => SQL::format("(%s OR %s)", [SqlArg::Sql(sql), SqlArg::Sql(sql_null)]),
                None => Ok(sql_null),
            };
        } else if operator == "not in" && null_in_condition && sql.is_none() {
            // if we have a base query, null values are already excluded
            return if can_be_null {
                SQL::format("%s IS NOT NULL", [SqlArg::Sql(sql_field)])
            } else {
                SQL::new("TRUE")
            };
        }
        // Python: assert sql
        return sql.ok_or_else(|| {
            OdooError::internal(format!("Missing sql query for {operator} {}", value_debug(value)))
        });
    }

    // operator: like
    if operator.ends_with("like") {
        // cast value to text for any like comparison
        let sql_left = if is_text(field) {
            sql_field.clone()
        } else {
            SQL::format("%s::text", [SqlArg::Sql(sql_field.clone())])?
        };
        // add wildcard and unaccent depending on the operator
        let need_wildcard = !operator.contains('=');
        let raw_value = value.as_value().cloned().unwrap_or_else(|| Value::from(""));
        let sql_value = if need_wildcard {
            SQL::format("%s", [SqlArg::Value(Value::from(format!("%{}%", raw_value.to_string())))])?
        } else {
            SQL::format("%s", [SqlArg::Value(Value::from(raw_value.to_string()))])?
        };
        let (mut sql_left, mut sql_value) = (sql_left, sql_value);
        if operator.ends_with("ilike") {
            let registry = model.env().registry();
            sql_left = registry.unaccent(sql_left).into_sql()?;
            sql_value = registry.unaccent(sql_value).into_sql()?;
        }
        let mut sql = SQL::format(
            "%s%s%s",
            [SqlArg::Sql(sql_left), SqlArg::Sql(sql_operator(operator)?), SqlArg::Sql(sql_value)],
        )?;
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator) && can_be_null {
            sql = SQL::format("(%s OR %s IS NULL)", [SqlArg::Sql(sql), SqlArg::Sql(sql_field)])?;
        }
        return Ok(sql);
    }

    // operator: inequality
    if matches!(operator, ">" | "<" | ">=" | "<=") {
        let mut can_be_null_value = false;
        let mut value_v = value.to_legacy();
        if let Some(null_value) = falsy_value(field) {
            value_v = if value_v.is_truthy() { value_v } else { null_value.clone() };
            let converted = value_to_column(&fname_field, &value_v, model, is_property).await?;
            // Python: `null_value < value` etc., on the converted value
            let cmp = null_value.py_cmp(&converted);
            can_be_null_value = can_be_null
                && match operator {
                    "<" => cmp == Some(std::cmp::Ordering::Less),
                    ">" => cmp == Some(std::cmp::Ordering::Greater),
                    "<=" => matches!(cmp, Some(std::cmp::Ordering::Less) | Some(std::cmp::Ordering::Equal)),
                    // operator == '>='
                    _ => matches!(cmp, Some(std::cmp::Ordering::Greater) | Some(std::cmp::Ordering::Equal)),
                };
        }
        let sql_value = value_to_column(&fname_field, &value_v, model, is_property).await?;
        let mut sql = SQL::format(
            "%s%s%s",
            [
                SqlArg::Sql(sql_field.clone()),
                SqlArg::Sql(sql_operator(operator)?),
                SqlArg::Value(sql_value),
            ],
        )?;
        if can_be_null_value {
            sql = SQL::format("(%s OR %s IS NULL)", [SqlArg::Sql(sql), SqlArg::Sql(sql_field)])?;
        }
        return Ok(sql);
    }

    // operator: any (the relational fields override this function for a more
    // specific behaviour; here we check just the field against the subselect)
    if operator == "any!" || operator == "not any!" {
        let subselect = match value {
            CondValue::Query(query) => query.subselect(&[])?,
            CondValue::Sql(sql) => SQL::format("(%s)", [SqlArg::Sql(sql.clone())])?,
            _ => {
                return Err(OdooError::internal(
                    "condition_to_sql() operator 'any!' accepts SQL or Query",
                ))
            }
        };
        let sql_operator = if operator == "any!" { sql_operator("in")? } else { sql_operator("not in")? };
        return SQL::format("%s%s%s", [SqlArg::Sql(sql_field), SqlArg::Sql(sql_operator), SqlArg::Sql(subselect)]);
    }

    Err(OdooError::internal(format!(
        "Invalid operator {operator:?} for SQL in domain term ({field_expr:?}, {operator:?}, {})",
        value_debug(value)
    )))
}

/// The `_value_to_column` local of `_condition_to_sql` (fields.py:1438): the
/// value converted to its column format, kept as-is when reading a property.
async fn value_to_column(
    field: &FieldDef,
    value: &Value,
    model: &Records,
    is_property: bool,
) -> OdooResult<Value> {
    if is_property {
        return Ok(value.clone());
    }
    field.convert_to_column(value, model, false).await
}

/// `Field._condition_to_sql_company` (fields.py:1541): add a not-null
/// condition on company-dependent fields to use an existing index for better
/// performance.
async fn condition_to_sql_company(
    field: &FieldDef,
    table: &TableSQL,
    sql_expr: SQL,
    field_expr: &str,
    operator: &str,
    value: &CondValue,
) -> OdooResult<SQL> {
    let Some(model) = table.model() else {
        return Ok(sql_expr);
    };
    let date_shift = matches!(field.ty, FieldType::Datetime | FieldType::Date) && field_expr != field.name;
    let evaluation = model
        .env()
        .model("ir.default")
        .call(
            "_evaluate_condition_with_fallback",
            &[
                Value::from(model.model_name()),
                Value::from(field_expr),
                Value::from(operator),
                value.to_legacy(),
            ],
            &Object::new(),
        )
        .await?;
    if field.company_dependent
        && field.index == Some(IndexSpec::BTreeNotNull)
        && !date_shift
        && matches!(evaluation, Ret::Value(Value::Bool(false)))
    {
        return SQL::format(
            "(%s IS NOT NULL AND %s)",
            [SqlArg::Sql(SQL::identifier_sub(table.alias(), &field.name)?), SqlArg::Sql(sql_expr)],
        );
    }
    Ok(sql_expr)
}

// ---------------------------------------------------------------------------
// Field.filter_function (fields.py:1570)
// ---------------------------------------------------------------------------

/// `Field.filter_function(records, field_expr, operator, value)`
/// (fields.py:1570): return a predicate on one record implementing the
/// condition (only positive operators; the caller negates them, like
/// `domains.py:1169` does).
///
/// The Python annotation `-> Callable[[M], M]` is misleading: the body
/// returns boolean predicates, and `DomainCondition._as_predicate` uses them
/// as such (domains.py:1168-1169).
pub async fn filter_function(
    field: &FieldDef,
    records: &Records,
    field_expr: &str,
    operator: &str,
    value: &CondValue,
) -> OdooResult<crate::domains::CustomPredicate> {
    debug_assert!(
        !NEGATIVE_CONDITION_OPERATORS.contains_key(operator),
        "only positive operators are implemented"
    );
    let getter: ExpressionGetter = expression_getter(field, field_expr)?;

    // -------------------------------------------------
    // operator: in (equality)
    if operator == "in" {
        let items = value.as_value_list();
        if items.is_empty() || !value.is_collection() {
            return Err(OdooError::internal(format!(
                "filter_function() 'in' operator expects a collection, not a {}",
                value_debug(value)
            )));
        }
        // Python: `value = set(value)` — membership by equality
        let set: Vec<Value> = items;
        let falsy = falsy_value(field);
        let has_false = set.iter().any(|v| v.py_eq(&Value::Bool(false)));
        let has_falsy = falsy.as_ref().is_some_and(|falsy_value| set.iter().any(|v| v.py_eq(falsy_value)));
        if has_false || has_falsy {
            if set.len() == 1 {
                return Ok(Arc::new(move |rec: &Records| {
                    let getter = Arc::clone(&getter);
                    Box::pin(async move {
                        let val = getter(rec).await?;
                        Ok(!val.is_truthy())
                    })
                }));
            }
            return Ok(Arc::new(move |rec: &Records| {
                let getter = Arc::clone(&getter);
                let set = set.clone();
                Box::pin(async move {
                    let val = getter(rec).await?;
                    Ok(set.iter().any(|v| v.py_eq(&val)) || !val.is_truthy())
                })
            }));
        }
        return Ok(Arc::new(move |rec: &Records| {
            let getter = Arc::clone(&getter);
            let set = set.clone();
            Box::pin(async move {
                let val = getter(rec).await?;
                Ok(set.iter().any(|v| v.py_eq(&val)))
            })
        }));
    }

    // -------------------------------------------------
    // operator: like
    if operator.ends_with("like") {
        // we may get a value which is not a string
        let raw_value = value.as_value().cloned().unwrap_or_else(|| Value::from(""));
        let exact = operator.contains('=');
        let has_unaccent = records.env().registry().has_unaccent;
        let pattern = build_like_regex(
            &if has_unaccent { remove_accents(&raw_value.to_string()) } else { raw_value.to_string() },
            exact,
        );
        let like_regex = Regex::new(&format!("(?s)^{pattern}"))
            .map_err(|err| OdooError::internal(format!("invalid like pattern: {err}")))?;
        return Ok(Arc::new(move |rec: &Records| {
            let getter = Arc::clone(&getter);
            let like_regex = like_regex.clone();
            Box::pin(async move {
                let value = getter(rec).await?;
                let text = if value.is_truthy() { value.to_string() } else { String::new() };
                Ok(like_regex.is_match(&if has_unaccent { remove_accents(&text) } else { text }))
            })
        }));
    }

    // -------------------------------------------------
    // operator: inequality
    if matches!(operator, "<" | ">" | "<=" | ">=") {
        let mut can_be_null = false;
        let mut value_v = value.to_legacy();
        if let Some(null_value) = falsy_value(field) {
            value_v = if value_v.is_truthy() { value_v } else { null_value.clone() };
            let converted = field.convert_to_cache(&value_v, records, false).await?;
            // Python: `null_value < value` etc. on the cached value
            let cmp = null_value.py_cmp(&converted);
            can_be_null = match operator {
                "<" => cmp == Some(std::cmp::Ordering::Less),
                ">" => cmp == Some(std::cmp::Ordering::Greater),
                "<=" => matches!(cmp, Some(std::cmp::Ordering::Less) | Some(std::cmp::Ordering::Equal)),
                // operator == '>='
                _ => matches!(cmp, Some(std::cmp::Ordering::Greater) | Some(std::cmp::Ordering::Equal)),
            };
        }
        let operator = operator.to_string();
        return Ok(Arc::new(move |rec: &Records| {
            let getter = Arc::clone(&getter);
            let value_v = value_v.clone();
            let can_be_null = can_be_null;
            let operator = operator.clone();
            Box::pin(async move {
                let rec_value = getter(rec).await?;
                if matches!(rec_value, Value::Bool(false)) || rec_value.is_null() {
                    return Ok(can_be_null);
                }
                // Python: try/except ValueError/TypeError → False
                let ordering = rec_value.py_cmp(&value_v);
                Ok(match (operator.as_str(), ordering) {
                    ("<", Some(std::cmp::Ordering::Less)) => true,
                    (">", Some(std::cmp::Ordering::Greater)) => true,
                    ("<=", Some(std::cmp::Ordering::Less) | Some(std::cmp::Ordering::Equal)) => true,
                    (">=", Some(std::cmp::Ordering::Greater) | Some(std::cmp::Ordering::Equal)) => true,
                    _ => false,
                })
            })
        }));
    }

    Err(OdooError::internal(format!("Invalid simple operator {operator:?}")))
}

/// `Field.expression_getter(field_expr)` (fields.py:1558): a function that
/// returns the field expression's value for a record. The `id.origin`
/// special case is the `Id` override (fields_misc.py:129).
pub fn expression_getter(field: &FieldDef, field_expr: &str) -> OdooResult<ExpressionGetter> {
    if field_expr == "id.origin" && field.ty == FieldType::Id {
        // fields_misc.py:129: `(id_ := record._ids[0]) or id_.origin or False`
        return Ok(Arc::new(move |record: &Records| {
            Box::pin(async move {
                match record.ids().first() {
                    Some(id) if id.is_truthy() => Ok(id.to_value()),
                    Some(id) => Ok(id.origin().map(Value::Int).unwrap_or(Value::Bool(false))),
                    None => Ok(Value::Bool(false)),
                }
            })
        }));
    }
    if field_expr != field.name {
        return Err(OdooError::internal(format!(
            "Expression not supported on {}: {field_expr:?}",
            field.display_name()
        )));
    }
    let name = field.name.clone();
    Ok(Arc::new(move |record: &Records| {
        let name = name.clone();
        Box::pin(async move { record.get(&name).await })
    }))
}

/// `build_like_regex(value, exact)` (fields.py:1604): build a regex matching
/// the SQL-like expression, where `\` escapes, `%` is `.*` and `_` is `.`.
fn build_like_regex(value: &str, exact: bool) -> String {
    let mut pattern = String::new();
    if exact {
        pattern.push('^');
    } else {
        pattern.push_str(".*");
    }
    let mut escaped = false;
    for char in value.chars() {
        if escaped {
            escaped = false;
            pattern.push_str(&regex::escape(&char.to_string()));
        } else if char == '\\' {
            escaped = true;
        } else if char == '%' {
            pattern.push_str(".*");
        } else if char == '_' {
            pattern.push('.');
        } else {
            pattern.push_str(&regex::escape(&char.to_string()));
        }
    }
    if exact {
        pattern.push('$');
    }
    pattern
}

// ---------------------------------------------------------------------------
// The `join` dispatch (fields_relational.py:551, :1187, :1710)
// ---------------------------------------------------------------------------

/// `Field.join(table, kind='LEFT JOIN')` — the dispatch to the per-type
/// `join` of the relational fields (Python's method resolution). The `kind`
/// defaults to `"LEFT JOIN"` like in Python.
pub async fn field_join(field: &FieldDef, table: &TableSQL, kind: &str) -> OdooResult<TableSQL> {
    match field.ty {
        FieldType::Many2one => crate::fields_relational::sql::many2one_join(field, table, kind).await,
        FieldType::One2many => crate::fields_relational::sql::one2many_join(field, table, kind).await,
        FieldType::Many2many => crate::fields_relational::sql::many2many_join(field, table, kind, false).await,
        _ => Err(OdooError::internal(format!(
            "Invalid field {}: join() not possible",
            field.display_name()
        ))),
    }
}

/// `Many2many.join(table, kind='LEFT JOIN', only_ids=True)` — the relation
/// table join used by `_read_group_groupby`.
pub async fn field_join_only_ids(field: &FieldDef, table: &TableSQL, kind: &str) -> OdooResult<TableSQL> {
    if field.ty != FieldType::Many2many {
        return Err(OdooError::internal(format!(
            "Invalid field {}: join(only_ids=True) not possible",
            field.display_name()
        )));
    }
    crate::fields_relational::sql::many2many_join(field, table, kind, true).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::Domain;
    use crate::domains::value::CondValue;
    use crate::fields::ComputeSqlFn;
    use crate::method::{Method, Params};
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    crate::method! {
        /// `_compute_sql_lower(table)`: the lower-cased `name` column — the
        /// method form of `compute_sql`, which receives the table as a token.
        async fn compute_sql_lower(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let table = TableSQL::from_token(&p.get::<Value>("table", Value::Null)?)?;
            p.done()?;
            Ok(Ret::Value(v!(format!("LOWER(\"{}\".\"name\")", table.alias()))))
        }
    }

    crate::method! {
        /// `_compute_sql_company_name(table)`: the name of the company, joined
        /// through the query (`table.company_id.name`).
        async fn compute_sql_company_name(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let table = TableSQL::from_token(&p.get::<Value>("table", Value::Null)?)?;
            p.done()?;
            let (sql, params) = table.get_path_sql("company_id.name").await?.sql_tuple();
            Ok(Ret::Value(v!([sql, v!(params)])))
        }
    }

    /// The closure form of `compute_sql`: it receives the table itself.
    fn label_sql<'a>(_model: &'a Records, table: &'a TableSQL) -> crate::fields::BoxedFieldFuture<'a, SQL> {
        Box::pin(async move { SQL::identifier_sub(table.alias(), "name") })
    }

    /// `res.partner` with a stored `name`, a `company_id` on `res.company`
    /// and the computed, not stored `label` / `company_name` whose SQL is
    /// produced by methods.
    fn recs() -> Records {
        let mut registry = Registry::init("compute_sql_db", Vec::new());
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), FieldDef::id());
        let mut name = FieldDef::char("name");
        name.setup_attrs("res.company", "name");
        company.fields.insert("name".into(), name);
        registry.set_model("res.company", Arc::new(company));

        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut name = FieldDef::char("name");
        name.setup_attrs("res.partner", "name");
        class.fields.insert("name".into(), name);
        let mut company_id = FieldDef::many2one("company_id", "res.company");
        company_id.setup_attrs("res.partner", "company_id");
        class.fields.insert("company_id".into(), company_id);
        let mut label = FieldDef::char("label")
            .compute("_compute_label")
            .compute_sudo(false)
            .compute_sql("_compute_sql_lower");
        label.setup_attrs("res.partner", "label");
        class.fields.insert("label".into(), label);
        let mut company_name = FieldDef::char("company_name")
            .compute("_compute_company_name")
            .compute_sudo(false)
            .compute_sql("_compute_sql_company_name");
        company_name.setup_attrs("res.partner", "company_name");
        class.fields.insert("company_name".into(), company_name);
        class.methods.insert(
            "_compute_sql_lower".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_compute_sql_lower", compute_sql_lower)])),
        );
        class.methods.insert(
            "_compute_sql_company_name".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_compute_sql_company_name", compute_sql_company_name)])),
        );
        registry.set_model("res.partner", Arc::new(class));
        crate::environments::Environment::detached(Arc::new(registry)).model("res.partner")
    }

    #[tokio::test]
    async fn compute_sql_method_produces_the_field_sql() {
        let recs = recs();
        let label = recs.class().get_field("label").unwrap();
        assert_eq!(label.store, Some(false));
        assert!(label.has_compute_sql());
        let query = crate::query::Query::new(Some(&recs), None, None).unwrap();
        let sql = field_to_sql(label, &query.table()).await.unwrap().sql_tuple().0;
        assert_eq!(sql, format!("LOWER(\"{}\".\"name\")", query.table().alias()));

        // the field is searchable through its SQL: a condition on it produces SQL
        let domain = Domain::condition("label", "=", CondValue::from_value(v!("x"))).optimize_full(&recs, None).await.unwrap();
        let sql = domain.to_sql(&query.table()).await.unwrap().sql_tuple().0;
        assert!(sql.starts_with("LOWER("), "{sql}");
    }

    /// `res.partner` with a company-dependent `property_x`, and the registry
    /// entries the company-dependent SQL reads: `res.company`, `res.users`
    /// (the superuser) and `ir.default` (the model defaults).
    fn company_dependent_recs() -> Records {
        let mut registry = Registry::init("company_dependent_db", Vec::new());
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), FieldDef::id());
        registry.set_model("res.company", Arc::new(company));
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        users.methods.insert(
            "_get_company_ids".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get_company_ids", user_company_ids)])),
        );
        registry.set_model("res.users", Arc::new(users));
        let mut default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        default.fields.insert("id".into(), FieldDef::id());
        default.methods.insert(
            "_get_model_defaults".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", model_defaults)])),
        );
        registry.set_model("ir.default", Arc::new(default));
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut property_x = FieldDef::char("property_x").company_dependent();
        property_x.setup_attrs("res.partner", "property_x");
        class.fields.insert("property_x".into(), property_x);
        registry.set_model("res.partner", Arc::new(class));
        let env = crate::environments::Environment::detached_as(Arc::new(registry), 1, true);
        env.derived(None, Some(vals! {"allowed_company_ids": v!([1])}), None)
            .expect("derived environment")
            .model("res.partner")
    }

    // `res.users._get_company_ids()` of the fixture user
    crate::method! {
        async fn user_company_ids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            Ok(Ret::Value(v!([1])))
        }
    }

    // `ir.default._get_model_defaults('res.partner')`
    crate::method! {
        async fn model_defaults(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            let mut p = Params::new(args, _kwargs);
            let model_name: String = p.get("model_name", String::new())?;
            p.done()?;
            assert_eq!(model_name, "res.partner");
            Ok(Ret::Value(v!({"property_x": "fallback"})))
        }
    }

    /// The SQL of a company-dependent field (fields.py:1378): the JSONB value
    /// of the current company, falling back on the model default of
    /// `ir.default` (`get_company_dependent_fallback`), cast to the column
    /// type.
    #[tokio::test]
    async fn company_dependent_field_sql_falls_back_on_the_default() {
        let recs = company_dependent_recs();
        let field = recs.class().get_field("property_x").unwrap();
        let fallback = field.get_company_dependent_fallback(&recs).await.unwrap();
        assert_eq!(fallback, v!("fallback"));
        let query = crate::query::Query::new(Some(&recs), None, None).unwrap();
        let (sql, params) = field_to_sql(field, &query.table()).await.unwrap().sql_tuple();
        // a Char column is jsonb (the translated texts)
        assert_eq!(
            sql,
            "(COALESCE(\"res_partner\".\"property_x\"->(%s::\"varchar\"),to_jsonb(%s::\"jsonb\"))->>0)::\"jsonb\""
        );
        assert_eq!(params, vec![v!("1"), v!("fallback")]);
    }

    #[tokio::test]
    async fn compute_sql_method_joins_through_the_query() {
        let recs = recs();
        let company_name = recs.class().get_field("company_name").unwrap();
        let query = crate::query::Query::new(Some(&recs), None, None).unwrap();
        let sql = field_to_sql(company_name, &query.table()).await.unwrap().sql_tuple().0;
        // `table.company_id.name`: the company table is joined, the column is qualified by it
        let company_alias = crate::query::_generate_table_alias(query.table().alias(), "company_id");
        assert_eq!(sql, format!("\"{company_alias}\".\"name\""));
        let from = query.from_clause().unwrap().sql_tuple().0;
        assert!(from.contains("LEFT JOIN") && from.contains("res_company"), "{from}");
        // the token of the call is released afterwards
        let mut stale = Object::new();
        stale.insert(crate::query::TABLE_TOKEN_KEY.to_string(), Value::Int(1));
        assert!(TableSQL::from_token(&Value::Object(stale)).is_err());
        assert!(TableSQL::from_token(&v!("alias")).is_err());
    }

    #[tokio::test]
    async fn compute_sql_closure_receives_the_table() {
        let recs = recs();
        let producer: ComputeSqlFn = Arc::new(label_sql);
        let mut label = recs.class().get_field("label").unwrap().clone();
        label.compute_sql = Some(producer.into());
        let query = crate::query::Query::new(Some(&recs), None, None).unwrap();
        let sql = field_to_sql(&label, &query.table()).await.unwrap().sql_tuple().0;
        assert_eq!(sql, format!("\"{}\".\"name\"", query.table().alias()));
    }
}
