//! Port of `odoo/orm/fields_reference.py` (unit: orm-fields-1).
//!
//! The classes `Reference` (a pseudo-relational field extending `Selection`,
//! whose value is stored as the string `"res_model,res_id"`) and
//! `Many2oneReference` (extending `Integer`, whose model is held in another
//! field). Each Python class method becomes a free function taking the
//! [`FieldDef`] as first argument (`self`).
//!
//! Deviation: Python's `Reference.convert_to_cache` / `convert_to_record`
//! accept and return recordsets; the port's `Value` cannot hold a recordset,
//! so the write format of a `Reference` is the `"res_model,res_id"` string
//! and the record format keeps that string (see `reference_parse`).

use indexmap::IndexMap;
use odoo::prelude::*;

use crate::fields::{base_convert_to_column, base_convert_to_read, FieldArgs, FieldDef};
use crate::identifiers::Id;
use crate::method::Ret;
use crate::records::Records;
use odoo_tools::misc::OrderedSet;

//
// Reference (fields_reference.py:13)
//

/// Split a `"res_model,res_id"` cache value; `None` when the value is falsy.
pub fn reference_parse(value: &Value) -> Option<(String, i64)> {
    let s = value.as_str()?;
    let (res_model, res_id) = s.split_once(',')?;
    let res_id = res_id.parse::<i64>().ok()?;
    Some((res_model.to_string(), res_id))
}

/// `Reference.convert_to_column(value, record, values=None, validate=True)`:
/// Python calls the *base* `Field.convert_to_column`, deliberately skipping
/// the `Selection` one.
pub async fn reference_convert_to_column(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    base_convert_to_column(field, value, recs).await
}

/// `Reference.convert_to_cache(value, records, validate=True)`: cache format:
/// str `"model,id"` or None.
///
/// Python also accepts a recordset value; the port's `Value` cannot hold one,
/// so recordsets are written as their `"model,id"` string.
pub async fn reference_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    if let Some(s) = value.as_str() {
        let (res_model, res_id) = s.split_once(',').ok_or_else(|| {
            OdooError::internal(format!("Wrong value for {}: {}", field.display_name(), value.py_repr()))
        })?;
        let res_id = res_id.trim().parse::<i64>().map_err(|_| {
            OdooError::internal(format!("Wrong value for {}: {}", field.display_name(), value.py_repr()))
        })?;
        if !validate || reference_get_values(field, recs).await?.iter().any(|model| model == res_model) {
            // Python: `records.env[res_model].browse(int(res_id)).exists()`
            let target = recs.env().model(res_model).browse(vec![Id::Db(res_id)]);
            let exists = match target.call("exists", &[], &Object::new()).await? {
                Ret::Records(records) => !records.is_empty(),
                _ => return Err(OdooError::internal("exists did not return a recordset")),
            };
            if exists {
                return Ok(value.clone());
            }
            return Ok(Value::Null);
        }
        // validate and a model outside the selection: Python falls through to
        // the ValueError below
        return Err(OdooError::internal(format!(
            "Wrong value for {}: {}",
            field.display_name(),
            value.py_repr()
        )));
    } else if !value.is_truthy() {
        return Ok(Value::Null);
    }
    Err(OdooError::internal(format!(
        "Wrong value for {}: {} (the port only accepts a \"model,id\" string; recordset values cannot travel in a Value)",
        field.display_name(),
        value.py_repr()
    )))
}

/// `Selection.get_values(env)`, inherited by `Reference`: the possible model
/// names of the selection.
pub async fn reference_get_values(field: &FieldDef, recs: &Records) -> OdooResult<Vec<String>> {
    crate::fields_selection::selection_get_values(field, recs).await
}

/// `Reference.convert_to_record(value, record)`.
///
/// Deviation: Python returns a recordset; the port keeps the cache string
/// (use [`reference_parse`] and `env.model(res_model).browse([res_id])`).
/// `None` stays `None` (`Value::Null`), as in Python.
pub async fn reference_convert_to_record(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_truthy() {
        Ok(value.clone())
    } else {
        Ok(Value::Null)
    }
}

/// `Reference.convert_to_read(value, record, use_display_name=True)`:
/// `"model,id"` — in the port the record format already holds the string, so
/// this is the base conversion (`False` for None).
pub async fn reference_convert_to_read(field: &FieldDef, value: &Value, recs: &Records, use_name_get: bool) -> OdooResult<Value> {
    base_convert_to_read(field, value, recs, use_name_get).await
}

/// `Reference.convert_to_export(value, record)`: the display name of the
/// referenced record, or `''`.
pub async fn reference_convert_to_export(_field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    if let Some((res_model, res_id)) = reference_parse(value) {
        let target = recs.env().model(&res_model).browse(vec![Id::Db(res_id)]);
        return target.get("display_name").await;
    }
    Ok(Value::Str(String::new()))
}

/// `Reference.convert_to_display_name(value, record)`: the display name of
/// the referenced record, or `False`.
pub async fn reference_convert_to_display_name(_field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    if let Some((res_model, res_id)) = reference_parse(value) {
        let target = recs.env().model(&res_model).browse(vec![Id::Db(res_id)]);
        return target.get("display_name").await;
    }
    Ok(Value::Bool(false))
}

//
// Many2oneReference (fields_reference.py:58)
//

/// The `model_field` parameter of a `Many2oneReference`, as
/// `Many2oneReference.setup_nonrelated` / `setup_related` assert it.
pub fn many2one_reference_model_field(field: &FieldDef) -> OdooResult<&str> {
    match &field.args {
        FieldArgs::Many2oneReference { model_field: Some(name) } => Ok(name),
        _ => Err(OdooError::internal(format!(
            "Field {} with unknown model_field",
            field.display_name()
        ))),
    }
}

/// The assertion of `Many2oneReference.setup_nonrelated` /
/// `setup_related` (fields_reference.py:78, fields_reference.py:83): the
/// model field must exist on the model. The port's field setup is
/// `FieldDef::setup_attrs` plus the registry composition (unit orm-registry),
/// which may call this.
pub fn many2one_reference_assert_model_field(field: &FieldDef, recs: &Records) -> OdooResult<()> {
    let model_field = many2one_reference_model_field(field)?;
    if recs.class().field(model_field).is_some() {
        return Ok(());
    }
    Err(OdooError::internal(format!(
        "Field {} with unknown model_field {:?}",
        field.display_name(),
        model_field
    )))
}

/// `Many2oneReference.convert_to_cache(value, records, validate=True)`:
/// cache format: id or 0. Python accepts a recordset value and takes its
/// first id; the port's `Value` cannot hold a recordset, so ids are written
/// directly, and the rest goes through the `Integer` conversion (including
/// the one2many-inverse dict special case).
pub async fn many2one_reference_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    crate::fields_numeric::integer_convert_to_cache(field, value, recs, validate).await
}

/// `Many2oneReference._update_inverses(records, value)`: add `records` to the
/// cached values of the inverse fields of `self`; it needs the pool's
/// `field_inverses` and the comodel domains of the relational fields.
pub async fn many2one_reference_update_inverses(_field: &FieldDef, _records: &Records, _value: &Value) -> OdooResult<()> {
    todo!("TODO(port): fields_reference.py:94 needs pool.field_inverses + invf.get_comodel_domain (units orm-registry/orm-fields-2)")
}

/// `Many2oneReference._record_ids_per_res_model(records)`: the record ids of
/// ``records``, grouped by the value of the `model_field`.
pub async fn many2one_reference_record_ids_per_res_model(field: &FieldDef, records: &Records) -> OdooResult<IndexMap<String, OrderedSet<Id>>> {
    let model_field = many2one_reference_model_field(field)?;
    let mut model_ids: IndexMap<String, OrderedSet<Id>> = IndexMap::new();
    for record in records.iter() {
        let model = record.get(model_field).await?;
        if !model.is_truthy() {
            // fallback when the model field is computed :-/
            let computed = record.class().field(model_field).map(|f| f.compute.is_some()).unwrap_or(false);
            if computed {
                todo!("TODO(port): fields_reference.py:121 needs field.compute_value (unit orm-records)");
            }
            continue;
        }
        let model = model
            .as_str()
            .ok_or_else(|| OdooError::internal(format!("field {model_field} should hold a model name")))?;
        let id = record.ids().first().cloned().ok_or_else(|| OdooError::internal("Expected singleton: empty recordset"))?;
        model_ids.entry(model.to_string()).or_default().add(id);
    }
    Ok(model_ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::SelectionSpec;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    fn test_recs() -> Records {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        // a Reference field whose selection is a list of models
        let ref_field = FieldDef::reference(
            "ref_doc",
            SelectionSpec::Static(vec![("res.partner".into(), "Partner".into()), ("sale.order".into(), "Sale Order".into())]),
        );
        class.fields.insert("ref_doc".into(), ref_field);
        // a Many2oneReference with its model_field
        let m2oref = FieldDef::many2one_reference("doc_id").model_field("doc_model");
        class.fields.insert("doc_id".into(), m2oref);
        let doc_model = FieldDef::char("doc_model");
        class.fields.insert("doc_model".into(), doc_model);
        registry.set_model("res.partner", Arc::new(class));
        let registry = Arc::new(registry);
        let env = Environment::detached(registry.clone());
        let class = env.registry().get_model("res.partner").expect("model registered");
        Records::new(env, class, vec![1_i64])
    }

    #[tokio::test]
    async fn test_reference_parse_and_column() {
        let recs = test_recs();
        let field = recs.class().field("ref_doc").expect("ref_doc field").clone();
        // the cache/column format is the "model,id" string
        assert_eq!(reference_parse(&v!("res.partner,42")).unwrap(), ("res.partner".into(), 42));
        assert_eq!(reference_parse(&null), None);
        // convert_to_column: the base Field conversion (str stays str)
        assert_eq!(reference_convert_to_column(&field, &v!("res.partner,42"), &recs).await.unwrap(), Value::Str("res.partner,42".into()));
        assert_eq!(reference_convert_to_column(&field, &null, &recs).await.unwrap(), null);
    }

    #[tokio::test]
    async fn test_reference_convert_to_cache() {
        let recs = test_recs();
        let field = recs.class().field("ref_doc").expect("ref_doc field").clone();
        // falsy values: None
        assert_eq!(reference_convert_to_cache(&field, &null, &recs, true).await.unwrap(), null);
        assert_eq!(reference_convert_to_cache(&field, &v!(false), &recs, true).await.unwrap(), null);
        // an unknown model raises like Python's ValueError
        let err = reference_convert_to_cache(&field, &v!("res.users,1"), &recs, true).await.unwrap_err();
        assert!(err.to_string().contains("Wrong value for"), "{err}");
        // (the exists() check of the accepted models needs the database; it is
        // exercised by the integration tests)
        // a string without a comma raises
        let err = reference_convert_to_cache(&field, &v!("res.partner"), &recs, false).await.unwrap_err();
        assert!(err.to_string().contains("Wrong value for"), "{err}");
        // a non-string truthy value raises (recordsets cannot travel in a Value)
        let err = reference_convert_to_cache(&field, &Value::Int(1), &recs, false).await.unwrap_err();
        assert!(err.to_string().contains("Wrong value for"), "{err}");
    }

    #[tokio::test]
    async fn test_reference_record_and_read_formats() {
        let recs = test_recs();
        let field = recs.class().field("ref_doc").expect("ref_doc field").clone();
        // record format: the string as is, None for falsy (Python returns the
        // recordset; the port keeps the cache string)
        assert_eq!(
            reference_convert_to_record(&field, &v!("res.partner,42"), &recs).await.unwrap(),
            Value::Str("res.partner,42".into())
        );
        assert_eq!(reference_convert_to_record(&field, &null, &recs).await.unwrap(), null);
        // read format: the string, False for None
        assert_eq!(reference_convert_to_read(&field, &v!("res.partner,42"), &recs, true).await.unwrap(), Value::Str("res.partner,42".into()));
        assert_eq!(reference_convert_to_read(&field, &null, &recs, true).await.unwrap(), Value::Bool(false));
    }

    #[tokio::test]
    async fn test_many2one_reference() {
        let recs = test_recs();
        let field = recs.class().field("doc_id").expect("doc_id field").clone();
        // the model_field must exist on the model
        assert!(many2one_reference_assert_model_field(&field, &recs).is_ok());
        let broken = FieldDef::many2one_reference("x");
        assert!(many2one_reference_assert_model_field(&broken, &recs).is_err());
        // cache: the Integer conversion (`int(value or 0)`)
        assert_eq!(many2one_reference_convert_to_cache(&field, &Value::Int(7), &recs, true).await.unwrap(), Value::Int(7));
        assert_eq!(many2one_reference_convert_to_cache(&field, &null, &recs, true).await.unwrap(), Value::Int(0));
        assert_eq!(many2one_reference_convert_to_cache(&field, &v!(false), &recs, true).await.unwrap(), Value::Int(0));
    }
}
