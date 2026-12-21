//! Port of `odoo/orm/fields_misc.py` (unit: orm-fields-1).
//!
//! The classes `Boolean`, `Json` and `Id`: the per-type conversion functions.
//! There is no subclassing in the port: each Python class method becomes a
//! free function taking the [`FieldDef`] as first argument (`self`), named
//! `<type>_<method>` (`boolean_convert_to_cache(field, ...)` is
//! `Boolean.convert_to_cache(self, ...)`). The methods the Python classes
//! inherit from the base `Field` are dispatched by `fields.rs` to its own
//! base implementations (`base_convert_*`).
//!
//! Value conventions shared by all the `fields_*.rs` modules:
//! - the *cache* format holds `Value::Null` where Python holds `None`;
//! - the *record* and *read* formats hold `Value::Bool(false)` where Python
//!   holds `False`;
//! - `PsycopgJson(x)` (a JSON column parameter) is passed as the `Value`
//!   itself, which the SQL layer renders as its JSON text.

use odoo::prelude::*;

use crate::fields::{base_convert_to_record, FieldDef};
use crate::query::{FieldSQL, TableSQL};
use crate::records::Records;
use odoo_tools::sql::{SQL, SqlArg};

//
// Boolean (fields_misc.py:21)
//

/// `Boolean.convert_to_column(value, record, values=None, validate=True)`:
/// `bool(value)`.
pub async fn boolean_convert_to_column(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    Ok(Value::Bool(value.is_truthy()))
}

/// `Boolean.convert_to_cache(value, records, validate=True)`: `bool(value)`.
pub async fn boolean_convert_to_cache(_field: &FieldDef, value: &Value, _recs: &Records, _validate: bool) -> OdooResult<Value> {
    Ok(Value::Bool(value.is_truthy()))
}

/// `Boolean.convert_to_export(value, record)`: `bool(value)`.
pub async fn boolean_convert_to_export(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    Ok(Value::Bool(value.is_truthy()))
}

/// `Boolean._condition_to_sql(table, field_expr, operator, value)`
/// (fields_misc.py:36): a faster SQL for `in` / `not in` on booleans,
/// expressed as `IS TRUE` / `IS NOT TRUE`.
///
/// The `super()` fallthrough for the other operators is the base
/// `Field._condition_to_sql` (fields.py:1432), which belongs to the search
/// machinery; the caller must apply it when this returns `Ok` only through
/// the `in` / `not in` path.
pub async fn boolean_condition_to_sql(
    _field: &FieldDef,
    table: &TableSQL,
    field_expr: &str,
    operator: &str,
    value: &Value,
) -> OdooResult<SQL> {
    if operator != "in" && operator != "not in" {
        todo!("TODO(port): fields.py:1432 base Field._condition_to_sql (unit orm-search)")
    }

    // get field and check access: `sql_field = table[field_expr]`
    let sql_field = table.get(field_expr)?;

    // express all conditions as (field_expr, 'in', possible_values)
    let given: Vec<bool> = value
        .as_slice()
        .map(|items| items.iter().map(Value::is_truthy).collect())
        .unwrap_or_else(|| vec![value.is_truthy()]);
    let mut possible_values: Vec<bool> = Vec::new();
    if operator == "in" {
        for truthy in given {
            if !possible_values.contains(&truthy) {
                possible_values.push(truthy);
            }
        }
    } else {
        // operator == 'not in': `{True, False} - set(given)`
        if !given.contains(&true) {
            possible_values.push(true);
        }
        if !given.contains(&false) {
            possible_values.push(false);
        }
    }
    if possible_values.len() != 1 {
        return SQL::new(if !possible_values.is_empty() { "TRUE" } else { "FALSE" });
    }
    let is_true = possible_values[0];
    if is_true {
        SQL::format("%s IS TRUE", [SqlArg::from(sql_field)])
    } else {
        SQL::format("%s IS NOT TRUE", [SqlArg::from(sql_field)])
    }
}

/// The `FieldSQL` variant of [`boolean_condition_to_sql`], for the callers
/// that already hold a `FieldSQL`.
pub async fn boolean_condition_to_sql_field_sql(
    field: &FieldDef,
    field_sql: &FieldSQL,
    operator: &str,
    value: &Value,
) -> OdooResult<SQL> {
    boolean_condition_to_sql(field, field_sql.table(), field_sql.field().name.as_str(), operator, value).await
}

//
// Json (fields_misc.py:54)
//

/// `Json.convert_to_record(value, record)`: return a copy of the value.
pub async fn json_convert_to_record(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    // Python: `False if value is None else copy.deepcopy(value)` — a `Value`
    // is immutable, so the deep copy is a clone.
    if value.is_null() {
        base_convert_to_record(field, value, recs).await
    } else {
        Ok(value.clone())
    }
}

/// `Json.convert_to_cache(value, records, validate=True)`: a JSON round-trip
/// normalizes the value (`json.loads(json.dumps(value, ensure_ascii=False,
/// default=json_default))`).
pub async fn json_convert_to_cache(_field: &FieldDef, value: &Value, _recs: &Records, _validate: bool) -> OdooResult<Value> {
    if !value.is_truthy() {
        return Ok(Value::Null);
    }
    Ok(Value::from_json(value.to_json()))
}

/// `Json.convert_to_column(value, record, values=None, validate=True)`.
pub async fn json_convert_to_column(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    // Python: `if validate: value = self.convert_to_cache(value, record)`
    let value = if validate { json_convert_to_cache(field, value, recs, validate).await? } else { value.clone() };
    if value.is_null() {
        return Ok(Value::Null);
    }
    // Python returns `PsycopgJson(value)`; the port passes the `Value` itself,
    // which the SQL layer renders as its JSON text.
    Ok(value)
}

/// `Json.convert_to_export(value, record)`.
pub async fn json_convert_to_export(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if !value.is_truthy() {
        return Ok(Value::Str(String::new()));
    }
    let json = value.to_json();
    let dumped = serde_json::to_string(&json)
        .map_err(|e| OdooError::internal(format!("cannot serialize json field value: {e}")))?;
    Ok(Value::Str(dumped))
}

//
// Id (fields_misc.py:88)
//

/// `Id.update_db(model, columns)`: nothing to do — this column is created with
/// the table.
pub async fn id_update_db(_field: &FieldDef, _model: &Records, _columns: &Object) -> OdooResult<bool> {
    Ok(false)
}

/// `Id.convert_to_column(value, record, values=None, validate=True)`: pass the
/// value through (`return value`).
pub async fn id_convert_to_column(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    Ok(value.clone())
}

/// `Id.expression_getter(field_expr)`: the `id.origin` getter used by the
/// search machinery (fields_misc.py:129); it belongs to the search unit.
pub fn id_expression_getter(_field: &FieldDef, _field_expr: &str) -> OdooResult<crate::fields::ExpressionGetter> {
    todo!("TODO(port): fields_misc.py:129 needs the search expression machinery (unit orm-search)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// A registry with `res.partner(name)`, and a recordset on it.
    fn test_recs() -> Records {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.set_model("res.partner", Arc::new(class));
        let registry = Arc::new(registry);
        let env = Environment::detached(registry.clone());
        let class = env.registry().get_model("res.partner").expect("model registered");
        Records::new(env, class, vec![1_i64])
    }

    #[tokio::test]
    async fn test_boolean_conversions() {
        let recs = test_recs();
        let field = FieldDef::boolean("active");
        // column/cache/export: bool(value)
        assert_eq!(boolean_convert_to_column(&field, &Value::Bool(true), &recs).await.unwrap(), Value::Bool(true));
        assert_eq!(boolean_convert_to_column(&field, &Value::Bool(false), &recs).await.unwrap(), Value::Bool(false));
        assert_eq!(boolean_convert_to_column(&field, &null, &recs).await.unwrap(), Value::Bool(false));
        assert_eq!(boolean_convert_to_column(&field, &Value::from(0), &recs).await.unwrap(), Value::Bool(false));
        assert_eq!(boolean_convert_to_cache(&field, &Value::from(1), &recs, true).await.unwrap(), Value::Bool(true));
        assert_eq!(boolean_convert_to_export(&field, &null, &recs).await.unwrap(), Value::Bool(false));
        // record/read: the base implementation (False for None)
        let record_value = base_convert_to_record(&field, &null, &recs).await.unwrap();
        assert_eq!(record_value, Value::Bool(false));
    }

    #[tokio::test]
    async fn test_boolean_condition_to_sql() {
        let recs = test_recs();
        let field = FieldDef::boolean("active");
        let query = crate::query::Query::new(Some(&recs), None, None).unwrap();
        let table = query.table();
        // (active, 'in', [True]) -> IS TRUE
        let sql = boolean_condition_to_sql(&field, &table, "active", "in", &v!([true])).await.unwrap();
        assert!(sql.to_string().contains("IS TRUE"), "{sql}");
        assert!(!sql.to_string().contains("IS NOT"), "{sql}");
        // (active, 'not in', [True]) -> IS NOT TRUE
        let sql = boolean_condition_to_sql(&field, &table, "active", "not in", &v!([true])).await.unwrap();
        assert!(sql.to_string().contains("IS NOT TRUE"), "{sql}");
        // (active, 'in', [True, False]) -> TRUE (both values: no condition)
        let sql = boolean_condition_to_sql(&field, &table, "active", "in", &v!([true, false])).await.unwrap();
        assert!(sql.to_string().contains("'TRUE'"), "{sql}");
        // (active, 'not in', [True, False]) -> FALSE (empty set)
        let sql = boolean_condition_to_sql(&field, &table, "active", "not in", &v!([true, false])).await.unwrap();
        assert!(sql.to_string().contains("'FALSE'"), "{sql}");
        // (active, 'in', [False]) -> IS NOT TRUE
        let sql = boolean_condition_to_sql(&field, &table, "active", "in", &v!([false])).await.unwrap();
        assert!(sql.to_string().contains("IS NOT TRUE"), "{sql}");
    }

    #[tokio::test]
    async fn test_json_conversions() {
        let recs = test_recs();
        let field = FieldDef::json("data");
        // cache: falsy -> None; a dict round-trips through JSON
        assert_eq!(json_convert_to_cache(&field, &null, &recs, true).await.unwrap(), null);
        assert_eq!(json_convert_to_cache(&field, &v!(false), &recs, true).await.unwrap(), null);
        assert_eq!(json_convert_to_cache(&field, &v!({}), &recs, true).await.unwrap(), null);
        let cached = json_convert_to_cache(&field, &v!({"a": 1, "b": v!([1, 2])}), &recs, true).await.unwrap();
        assert_eq!(cached, v!({"a": 1, "b": v!([1, 2])}));
        // record: None -> False, else a copy
        assert_eq!(json_convert_to_record(&field, &null, &recs).await.unwrap(), Value::Bool(false));
        assert_eq!(json_convert_to_record(&field, &cached, &recs).await.unwrap(), cached);
        // column: the object itself (rendered as JSON by the SQL layer)
        let column = json_convert_to_column(&field, &v!({"a": 1}), &recs, true).await.unwrap();
        assert_eq!(column, v!({"a": 1}));
        assert_eq!(json_convert_to_column(&field, &null, &recs, true).await.unwrap(), null);
        // export: '' when falsy, else the JSON text
        assert_eq!(json_convert_to_export(&field, &null, &recs).await.unwrap(), Value::Str(String::new()));
        assert_eq!(json_convert_to_export(&field, &v!({"a": 1}), &recs).await.unwrap(), Value::Str("{\"a\":1}".into()));
    }

    #[tokio::test]
    async fn test_id_conversions() {
        let recs = test_recs();
        let field = FieldDef::id();
        // update_db: nothing to do
        assert!(!id_update_db(&field, &recs, &Object::new()).await.unwrap());
        // convert_to_column: pass through
        assert_eq!(id_convert_to_column(&field, &Value::from(42), &recs).await.unwrap(), Value::from(42));
        assert_eq!(id_convert_to_column(&field, &null, &recs).await.unwrap(), null);
    }
}
