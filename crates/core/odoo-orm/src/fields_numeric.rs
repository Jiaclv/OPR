//! Port of `odoo/orm/fields_numeric.py` (unit: orm-fields-1).
//!
//! The classes `Integer`, `Float` and `Monetary`: the per-type conversion
//! functions. There is no subclassing in the port: each Python class method
//! becomes a free function taking the [`FieldDef`] as first argument
//! (`self`), named `<type>_<method>` (`float_convert_to_cache(field, ...)`
//! is `Float.convert_to_cache(self, ...)`). The methods the Python classes
//! inherit from the base `Field` are dispatched by `fields.rs` to its own
//! base implementations (`base_convert_*`).
//!
//! Value conventions: the cache format holds `Value::Null` where Python
//! holds `None`; the record/read formats hold `Value::Bool(false)` where
//! Python holds `False` (the numeric fields never do: their falsy value is
//! `0` / `0.0`).

use odoo::prelude::*;

use crate::fields::{FieldArgs, FieldDef, FloatDigits, MinDisplayDigits};
use crate::identifiers::Id;
use crate::method::Ret;
use crate::records::Records;

/// `xmlrpc.client.MAXINT` (fields_numeric.py:5): integer values greater than
/// this are exported as floats.
pub const MAXINT: i64 = 2147483647;

/// Python `int(value or 0)`: a falsy value gives 0, otherwise `int(value)`
/// (`ValueError` when the value is not an integer).
fn py_int_or_zero(value: &Value) -> OdooResult<i64> {
    if !value.is_truthy() {
        return Ok(0);
    }
    value.to_i64().ok_or_else(|| {
        OdooError::internal(format!("invalid literal for int() with value {}", value.py_repr()))
    })
}

//
// Integer (fields_numeric.py:17)
//

/// `Integer.convert_to_column(value, record, values=None, validate=True)`:
/// `int(value or 0)`.
pub async fn integer_convert_to_column(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let _ = (field, recs);
    Ok(Value::Int(py_int_or_zero(value)?))
}

/// `Integer.convert_to_cache(value, records, validate=True)`: `int(value or
/// 0)`, with the special case of a dict, when the integer field is used as
/// inverse for a one2many: the `id` key is taken as is.
pub async fn integer_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, _validate: bool) -> OdooResult<Value> {
    let _ = (field, recs);
    if let Some(dict) = value.as_object() {
        // special case, when an integer field is used as inverse for a one2many
        return Ok(dict.get("id").cloned().unwrap_or(Value::Null));
    }
    Ok(Value::Int(py_int_or_zero(value)?))
}

/// `Integer.convert_to_record(value, record)`: `value or 0`.
pub async fn integer_convert_to_record(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_truthy() {
        Ok(value.clone())
    } else {
        Ok(Value::Int(0))
    }
}

/// `Integer.convert_to_read(value, record, use_display_name=True)`: integer
/// values greater than `MAXINT` are not supported in pure XMLRPC, so they are
/// passed as floats.
pub async fn integer_convert_to_read(_field: &FieldDef, value: &Value, _recs: &Records, _use_name_get: bool) -> OdooResult<Value> {
    if let Some(int_value) = value.as_i64() {
        if int_value != 0 && int_value > MAXINT {
            return Ok(Value::Float(int_value as f64));
        }
    }
    Ok(value.clone())
}

/// `Integer._update_inverse(records, value)`: update the cache of ``records``
/// with ``value.id or 0`` (fields_numeric.py:51); ``value`` is the recordset
/// the one2many inverse assigned.
pub async fn integer_update_inverse(field: &FieldDef, records: &Records, value: &Records) -> OdooResult<()> {
    let id = match value.len() {
        0 => 0,
        1 => match &value.ids()[0] {
            // Python `value.id or 0`: a new id is falsy
            Id::Db(db_id) => *db_id,
            Id::New(_) => 0,
        },
        _ => return Err(OdooError::internal(format!("Expected singleton: {value}"))),
    };
    // Python: `self._update_cache(records, value.id or 0)` — not dirty.
    let values = vec![Value::Int(id); records.len()];
    records.env().cache().update(records, field, values, false).await
}

/// `Integer.convert_to_export(value, record)`: the value itself, or `''`.
pub async fn integer_convert_to_export(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_truthy() || value.as_i64() == Some(0) {
        return Ok(value.clone());
    }
    Ok(Value::Str(String::new()))
}

//
// Float (fields_numeric.py:60)
//

/// `Float.get_digits(env)`: the `(total, decimal)` pair of the field, after
/// resolving a `decimal.precision` record name; `None` for the falsy forms
/// (`0`, `False`) and for `digits=None`.
pub async fn float_get_digits(field: &FieldDef, env: &crate::environments::Environment) -> OdooResult<Option<(i64, i64)>> {
    let digits = match &field.args {
        FieldArgs::Float { digits, .. } => digits.clone(),
        _ => None,
    };
    match digits {
        Some(FloatDigits::PrecisionName(name)) => {
            let precision = env
                .model("decimal.precision")
                .call("precision_get", &[Value::Str(name)], &Object::new())
                .await?;
            let precision = match precision {
                Ret::Value(value) => value.to_i64().ok_or_else(|| {
                    OdooError::internal(format!("decimal.precision.precision_get() returned {}", value.py_repr()))
                })?,
                _ => return Err(OdooError::internal("decimal.precision.precision_get() did not return a value")),
            };
            Ok(Some((16, precision)))
        }
        Some(FloatDigits::Pair(total, decimal)) => Ok(Some((total, decimal))),
        // the falsy forms (`0`, `False`) and no digits at all: no precision
        Some(FloatDigits::NoPrecision) | None => Ok(None),
    }
}

/// `Float.get_min_display_digits(env)`: the minimum number of decimal digits
/// to display in the UI, after resolving a `decimal.precision` record name.
pub async fn float_get_min_display_digits(field: &FieldDef, env: &crate::environments::Environment) -> OdooResult<Option<i64>> {
    let digits = match &field.args {
        FieldArgs::Float { min_display_digits, .. } => min_display_digits.clone(),
        _ => None,
    };
    match digits {
        Some(MinDisplayDigits::PrecisionName(name)) => {
            let precision = env
                .model("decimal.precision")
                .call("precision_get", &[Value::Str(name)], &Object::new())
                .await?;
            match precision {
                Ret::Value(value) => Ok(value.to_i64()),
                _ => Err(OdooError::internal("decimal.precision.precision_get() did not return a value")),
            }
        }
        Some(MinDisplayDigits::Int(digits)) => Ok(Some(digits)),
        None => Ok(None),
    }
}

/// `Float._description_digits(env)`.
pub async fn float_description_digits(field: &FieldDef, env: &crate::environments::Environment) -> OdooResult<Option<(i64, i64)>> {
    float_get_digits(field, env).await
}

/// `Float._description_min_display_digits(env)`.
pub async fn float_description_min_display_digits(
    field: &FieldDef,
    env: &crate::environments::Environment,
) -> OdooResult<Option<i64>> {
    float_get_min_display_digits(field, env).await
}

/// `Float.convert_to_column(value, record, values=None, validate=True)`:
/// rounded with the digits precision and rendered with `float_repr`, except
/// for company-dependent fields which keep the float.
pub async fn float_convert_to_column(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let value_float = py_float_or_zero(value)?;
    let mut value = Value::Float(value_float);
    if let Some((_precision, scale)) = float_get_digits(field, recs.env()).await? {
        let rounded = odoo_tools::float_utils::float_round(value_float, Some(scale), None, odoo_tools::float_utils::RoundingMethod::HalfUp)?;
        value = Value::Str(odoo_tools::float_utils::float_repr(rounded, scale)?);
    }
    if field.company_dependent {
        return Ok(Value::Float(value_float));
    }
    Ok(value)
}

/// `Float.convert_to_cache(value, records, validate=True)`: rounding is
/// applied here, otherwise the value in cache may be wrong.
pub async fn float_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, _validate: bool) -> OdooResult<Value> {
    let value = py_float_or_zero(value)?;
    if let Some((_total, scale)) = float_get_digits(field, recs.env()).await? {
        let rounded = odoo_tools::float_utils::float_round(value, Some(scale), None, odoo_tools::float_utils::RoundingMethod::HalfUp)?;
        return Ok(Value::Float(rounded));
    }
    Ok(Value::Float(value))
}

/// `Float.convert_to_record(value, record)`: `value or 0.0`.
pub async fn float_convert_to_record(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_truthy() {
        Ok(value.clone())
    } else {
        Ok(Value::Float(0.0))
    }
}

/// `Float.convert_to_export(value, record)`: the value itself, or `''`.
pub async fn float_convert_to_export(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_truthy() || value.as_f64() == Some(0.0) {
        return Ok(value.clone());
    }
    Ok(Value::Str(String::new()))
}

/// Python `float(value or 0.0)` (`ValueError` when the value is not a
/// number).
fn py_float_or_zero(value: &Value) -> OdooResult<f64> {
    if !value.is_truthy() {
        return Ok(0.0);
    }
    value.to_f64().ok_or_else(|| {
        OdooError::internal(format!("float() argument {} is not a number", value.py_repr()))
    })
}

/// `Float.round` (a staticmethod of `float_round`).
pub fn round(value: f64, precision_digits: Option<i64>, precision_rounding: Option<f64>) -> OdooResult<f64> {
    odoo_tools::float_utils::float_round(value, precision_digits, precision_rounding, odoo_tools::float_utils::RoundingMethod::HalfUp)
}

/// `Float.is_zero` (a staticmethod of `float_is_zero`).
pub fn is_zero(value: f64, precision_digits: Option<i64>, precision_rounding: Option<f64>) -> OdooResult<bool> {
    odoo_tools::float_utils::float_is_zero(value, precision_digits, precision_rounding)
}

/// `Float.compare` (a staticmethod of `float_compare`): -1, 0 or 1.
pub fn compare(value1: f64, value2: f64, precision_digits: Option<i64>, precision_rounding: Option<f64>) -> OdooResult<i32> {
    odoo_tools::float_utils::float_compare(value1, value2, precision_digits, precision_rounding)
}

//
// Monetary (fields_numeric.py:188)
//

/// `Monetary.get_currency_field(model)`: the name of the currency field — the
/// `currency_field` parameter, or `'currency_id'` / `'x_currency_id'` when
/// the model has such a field.
pub fn monetary_get_currency_field(field: &FieldDef, recs: &Records) -> Option<String> {
    if let FieldArgs::Monetary { currency_field: Some(name) } = &field.args {
        return Some(name.clone());
    }
    if recs.class().field("currency_id").is_some() {
        return Some("currency_id".to_string());
    }
    if recs.class().field("x_currency_id").is_some() {
        return Some("x_currency_id".to_string());
    }
    None
}

/// The assertion of `Monetary.setup_nonrelated` / `setup_related`
/// (fields_numeric.py:235, fields_numeric.py:240): the currency field must
/// exist on the model. The port's field setup is `FieldDef::setup_attrs` plus
/// the registry composition (unit orm-registry), which may call this.
pub fn monetary_assert_currency_field(field: &FieldDef, recs: &Records) -> OdooResult<()> {
    let currency_field = monetary_get_currency_field(field, recs);
    if currency_field.as_ref().is_some_and(|name| recs.class().field(name).is_some()) {
        return Ok(());
    }
    Err(OdooError::internal(format!(
        "Field {} with unknown currency_field {:?}",
        field.display_name(),
        currency_field
    )))
}

/// `Monetary._description_currency_field(env)`.
pub fn monetary_description_currency_field(field: &FieldDef, recs: &Records) -> Option<String> {
    monetary_get_currency_field(field, recs)
}

/// `Monetary._description_aggregator(env)`: the currency field needs to be
/// aggregable too; this needs the read-group machinery (`_as_query`,
/// `_read_group_select`, unit orm-search).
pub async fn monetary_description_aggregator(_field: &FieldDef, _recs: &Records) -> OdooResult<Option<String>> {
    todo!("TODO(port): fields_numeric.py:213 uses model._as_query/_read_group_select (unit orm-search)")
}

/// The currency of ``record`` for a column insert, retrieved from ``values``
/// or from the record itself (fields_numeric.py:247).
async fn monetary_currency_for_insert(
    field: &FieldDef,
    record: &Records,
    values: Option<&Object>,
) -> OdooResult<Records> {
    let currency_field_name = monetary_get_currency_field(field, record).ok_or_else(|| {
        OdooError::internal(format!("Field {} has no currency field", field.display_name()))
    })?;
    let currency_field = record.class().get_field(&currency_field_name)?;
    if let Some(values) = values {
        if let Some(value) = values.get(&currency_field_name) {
            let mut vals = Object::new();
            vals.insert(currency_field_name.clone(), value.clone());
            let dummy = record.new_record(vals, None, None).await?;
            return dummy.recs(&currency_field_name).await;
        }
        if let Some(related) = &currency_field.related {
            let related_field_name = related.split('.').next().unwrap_or_default();
            if let Some(value) = values.get(related_field_name) {
                let mut vals = Object::new();
                vals.insert(related_field_name.to_string(), value.clone());
                let dummy = record.new_record(vals, None, None).await?;
                return dummy.recs(&currency_field_name).await;
            }
        }
    }
    // Note: this is wrong if 'record' is several records with different
    // currencies, which is functional nonsense and should not happen.
    // sudo and only fetch the currency record in case the user doesn't
    // have the read permission of the currency field.
    let first_id = record.ids().first().cloned();
    let slice = record.browse(first_id.into_iter().collect::<Vec<_>>());
    let currency = slice
        .sudo(true)
        .with_context(vals! {"prefetch_fields": false})
        .recs(&currency_field_name)
        .await?;
    Ok(currency.with_env(record.env().clone()))
}

/// `Monetary.convert_to_column_insert(value, record, values=None,
/// validate=True)`: retrieve the currency from the values or the record, and
/// render the value rounded to the currency's decimal places.
pub async fn monetary_convert_to_column_insert(
    field: &FieldDef,
    value: &Value,
    record: &Records,
    values: Option<&Object>,
) -> OdooResult<Value> {
    let currency = monetary_currency_for_insert(field, record, values).await?;
    let value = py_float_or_zero(value)?;
    if !currency.is_empty() {
        let rounded = monetary_round_with_currency(&currency, value).await?;
        let decimal_places = monetary_decimal_places(&currency).await?;
        return Ok(Value::Str(odoo_tools::float_utils::float_repr(rounded, decimal_places)?));
    }
    Ok(Value::Float(value))
}

/// `currency.round(value)` through the model method, then the
/// `float(float_repr(value, currency.decimal_places))` of the cache format.
async fn monetary_round_with_currency(currency: &Records, value: f64) -> OdooResult<f64> {
    let result = currency.call("round", &[Value::Float(value)], &Object::new()).await?;
    let rounded = match result {
        Ret::Value(value) => value.to_f64().ok_or_else(|| {
            OdooError::internal(format!("res.currency.round() returned {}", value.py_repr()))
        })?,
        _ => return Err(OdooError::internal("res.currency.round() did not return a value")),
    };
    let decimal_places = monetary_decimal_places(currency).await?;
    let repr = odoo_tools::float_utils::float_repr(rounded, decimal_places)?;
    // convert the rounded value to ``str`` and then to ``float`` to mimic the
    // data flow of flushing and fetching
    Ok(repr.parse::<f64>().unwrap_or(rounded))
}

/// `currency.decimal_places`, the field read of the currency record.
async fn monetary_decimal_places(currency: &Records) -> OdooResult<i64> {
    let value = currency.get("decimal_places").await?;
    Ok(value.to_i64().unwrap_or(2))
}

/// `Monetary.convert_to_cache(value, records, validate=True)`: cache format:
/// float, rounded to the currency's decimal places.
pub async fn monetary_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    let mut value = py_float_or_zero(value)?;
    if value != 0.0 && validate {
        // FIXME @rco-odoo: currency may not be already initialized if it is
        // a function or related field!
        let currency_field = monetary_get_currency_field(field, recs).ok_or_else(|| {
            OdooError::internal(format!("Field {} has no currency field", field.display_name()))
        })?;
        let currency = recs
            .sudo(true)
            .with_context(vals! {"prefetch_fields": false})
            .recs(&currency_field)
            .await?
            .with_env(recs.env().clone());
        if currency.len() > 1 {
            return Err(OdooError::internal(format!(
                "Got multiple currencies while assigning values of monetary field {}",
                field.display_name()
            )));
        } else if !currency.is_empty() {
            value = monetary_round_with_currency(&currency, value).await?;
        }
    }
    Ok(Value::Float(value))
}

/// `Monetary.convert_to_record(value, record)`: `value or 0.0`.
pub async fn monetary_convert_to_record(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_truthy() {
        Ok(value.clone())
    } else {
        Ok(Value::Float(0.0))
    }
}

/// `Monetary.convert_to_read(value, record, use_display_name=True)`.
pub async fn monetary_convert_to_read(_field: &FieldDef, value: &Value, _recs: &Records, _use_name_get: bool) -> OdooResult<Value> {
    Ok(value.clone())
}

/// `Monetary.convert_to_write(value, record)`.
pub async fn monetary_convert_to_write(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    Ok(value.clone())
}

/// `Monetary.convert_to_export(value, record)`: the value itself, or `''`.
pub async fn monetary_convert_to_export(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_truthy() || value.as_f64() == Some(0.0) {
        return Ok(value.clone());
    }
    Ok(Value::Str(String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// A registry with `res.partner(name, currency_id)`, and a recordset on it.
    fn test_recs() -> Records {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        class.fields.insert("currency_id".into(), FieldDef::many2one("currency_id", "res.currency"));
        class.fields.insert("amount".into(), FieldDef::monetary("amount", "currency_id"));
        registry.set_model("res.partner", Arc::new(class));
        let registry = Arc::new(registry);
        let env = Environment::detached(registry.clone());
        let class = env.registry().get_model("res.partner").expect("model registered");
        Records::new(env, class, vec![1_i64])
    }

    #[tokio::test]
    async fn test_integer_conversions() {
        let recs = test_recs();
        let field = FieldDef::integer("qty");
        // column / cache: int(value or 0)
        assert_eq!(integer_convert_to_column(&field, &null, &recs).await.unwrap(), Value::Int(0));
        assert_eq!(integer_convert_to_column(&field, &Value::from(5), &recs).await.unwrap(), Value::Int(5));
        assert_eq!(integer_convert_to_column(&field, &Value::from("7"), &recs).await.unwrap(), Value::Int(7));
        assert_eq!(integer_convert_to_column(&field, &Value::Bool(true), &recs).await.unwrap(), Value::Int(1));
        assert_eq!(integer_convert_to_cache(&field, &Value::from("42"), &recs, true).await.unwrap(), Value::Int(42));
        // cache: the dict special case of a one2many inverse
        assert_eq!(integer_convert_to_cache(&field, &v!({"id": 4}), &recs, true).await.unwrap(), Value::Int(4));
        assert_eq!(integer_convert_to_cache(&field, &v!({"name": "x"}), &recs, true).await.unwrap(), null);
        // record: value or 0
        assert_eq!(integer_convert_to_record(&field, &null, &recs).await.unwrap(), Value::Int(0));
        assert_eq!(integer_convert_to_record(&field, &Value::Int(0), &recs).await.unwrap(), Value::Int(0));
        assert_eq!(integer_convert_to_record(&field, &Value::Int(3), &recs).await.unwrap(), Value::Int(3));
        // read: values greater than MAXINT become floats
        assert_eq!(integer_convert_to_read(&field, &Value::Int(5), &recs, true).await.unwrap(), Value::Int(5));
        assert_eq!(
            integer_convert_to_read(&field, &Value::from(2147483647_i64 + 10), &recs, true).await.unwrap(),
            Value::Float(2147483657.0)
        );
        // export: '' only for values that are neither truthy nor zero
        assert_eq!(integer_convert_to_export(&field, &null, &recs).await.unwrap(), Value::Str("".into()));
        assert_eq!(integer_convert_to_export(&field, &Value::Int(0), &recs).await.unwrap(), Value::Int(0));
        assert_eq!(integer_convert_to_export(&field, &Value::Int(9), &recs).await.unwrap(), Value::Int(9));
    }

    #[tokio::test]
    async fn test_integer_update_inverse() {
        let recs = test_recs();
        let field = FieldDef::integer("partner_id");
        // Python: `self._update_cache(records, value.id or 0)`
        let value = recs.browse(vec![7_i64]);
        integer_update_inverse(&field, &recs, &value).await.unwrap();
        let cached = recs.env().cache().get(&recs, &field).await.unwrap();
        assert_eq!(cached, Value::Int(7));
        // a new id is falsy: the cache value is 0
        let new_value = recs.browse(vec![crate::identifiers::Id::New(crate::identifiers::NewId::with_origin(3))]);
        integer_update_inverse(&field, &recs, &new_value).await.unwrap();
        let cached = recs.env().cache().get(&recs, &field).await.unwrap();
        assert_eq!(cached, Value::Int(0));
    }

    #[tokio::test]
    async fn test_float_conversions() {
        let recs = test_recs();
        let field = FieldDef::float("rate");
        // no digits: the value passes through
        assert_eq!(float_convert_to_column(&field, &null, &recs).await.unwrap(), Value::Float(0.0));
        assert_eq!(float_convert_to_column(&field, &Value::from(2.5), &recs).await.unwrap(), Value::Float(2.5));
        assert_eq!(float_convert_to_cache(&field, &Value::from("3.25"), &recs, true).await.unwrap(), Value::Float(3.25));
        // record: value or 0.0
        assert_eq!(float_convert_to_record(&field, &null, &recs).await.unwrap(), Value::Float(0.0));
        assert_eq!(float_convert_to_record(&field, &Value::Float(1.5), &recs).await.unwrap(), Value::Float(1.5));
        // export: '' only for values that are neither truthy nor zero
        assert_eq!(float_convert_to_export(&field, &null, &recs).await.unwrap(), Value::Str("".into()));
        assert_eq!(float_convert_to_export(&field, &Value::Float(0.0), &recs).await.unwrap(), Value::Float(0.0));

        // with digits: the column value is the rounded string representation,
        // the cache value the rounded float
        let field = FieldDef::float("rate").digits((16, 2));
        assert_eq!(
            float_convert_to_column(&field, &Value::from(2.675), &recs).await.unwrap(),
            Value::Str("2.68".into())
        );
        assert_eq!(float_convert_to_cache(&field, &Value::from(2.675), &recs, true).await.unwrap(), Value::Float(2.68));
    }

    #[test]
    fn test_float_static_helpers() {
        // `Float.round`, `Float.is_zero`, `Float.compare`
        assert_eq!(round(0.125, Some(2), None).unwrap(), 0.13);
        assert_eq!(round(2.5, Some(0), None).unwrap(), 3.0);
        assert!(is_zero(0.0001, Some(2), None).unwrap());
        assert!(!is_zero(0.01, Some(2), None).unwrap());
        assert_eq!(compare(1.432, 1.431, Some(2), None).unwrap(), 0);
        assert_eq!(compare(0.006, 0.002, Some(2), None).unwrap(), 1);
        assert_eq!(compare(1.0, 2.0, Some(2), None).unwrap(), -1);
    }

    #[tokio::test]
    async fn test_monetary_conversions() {
        let recs = test_recs();
        let field = recs.class().field("amount").expect("amount field").clone();
        // get_currency_field: the explicit parameter wins
        assert_eq!(monetary_get_currency_field(&field, &recs).as_deref(), Some("currency_id"));
        // without a currency_field parameter: 'currency_id' on the model
        let mut implicit = FieldDef::float("amount_total");
        implicit.args = FieldArgs::Monetary { currency_field: None };
        assert_eq!(monetary_get_currency_field(&implicit, &recs).as_deref(), Some("currency_id"));
        // convert_to_cache without validate: the plain float
        assert_eq!(
            monetary_convert_to_cache(&field, &Value::from(10.555), &recs, false).await.unwrap(),
            Value::Float(10.555)
        );
        assert_eq!(monetary_convert_to_cache(&field, &null, &recs, true).await.unwrap(), Value::Float(0.0));
        // record / read / write: identity-ish
        assert_eq!(monetary_convert_to_record(&field, &null, &recs).await.unwrap(), Value::Float(0.0));
        assert_eq!(monetary_convert_to_read(&field, &Value::Float(1.5), &recs, true).await.unwrap(), Value::Float(1.5));
        assert_eq!(monetary_convert_to_write(&field, &Value::Float(1.5), &recs).await.unwrap(), Value::Float(1.5));
        // export
        assert_eq!(monetary_convert_to_export(&field, &null, &recs).await.unwrap(), Value::Str("".into()));
        assert_eq!(monetary_convert_to_export(&field, &Value::Float(0.0), &recs).await.unwrap(), Value::Float(0.0));
    }
}
