//! The `_str_to_*` converters of `ir_fields.py` and their dispatch
//! (`to_field`). A converter takes the converter recordset (`self`), the
//! target ``model``, the ``field``, the import ``value`` and the ``savepoint``
//! of `load()`, and returns `(value, warnings)` -- or raises: the
//! [`ConverterError::Exception`] variant carries the raised exception (a
//! `ValueError` is caught and logged by `for_model`, anything else
//! propagates), the [`ConverterError::Odoo`] variant is an error from below
//! (the database, the ORM) that aborts the import.

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo::sql_db::Savepoint;

use odoo_orm::fields_selection::selection_description_selection;
use odoo_orm::fields_temporal::{date_from_string, datetime_from_string, DATE_FORMAT, DATETIME_FORMAT};
use odoo_orm::prelude::*;

use odoo_tools::misc::is_list_of;

use super::errors::{format_import_error, ConverterError, ConverterResult, ImportError};
use super::field_ref::FakeField;
use super::field_ref::FieldRef;
use super::{exclude_ref_fields, only_ref_fields};

/// The boxed future of a converter call.
pub type BoxedConverter<'a> = Pin<Box<dyn Future<Output = ConverterResult> + Send + 'a>>;

/// The shape of every converter, as `to_field` dispatches them: the
/// `functools.partial(converter, model, field, savepoint=savepoint)` of the
/// Python source, with the bound arguments kept apart (the port binds them
/// at each call).
pub type ConverterFn = for<'a> fn(
    &'a Records,
    &'a Records,
    &'a FieldRef,
    &'a Value,
    Option<&'a mut Savepoint>,
) -> BoxedConverter<'a>;

/// `value.lower()`: the converters work on import values, which are strings;
/// another type raises `AttributeError` in Python (not caught by
/// `for_model`, so it aborts the import).
pub fn python_str(value: &Value) -> Result<&str, ConverterError> {
    value.as_str().ok_or_else(|| {
        ConverterError::Odoo(OdooError::internal(format!(
            "'{}' object has no attribute 'lower'",
            value.type_name()
        )))
    })
}

/// Python `int(value)`: a decimal string raises (`ValueError`), where the
/// port's `Value::to_i64` would truncate it; strings parse strictly.
pub fn py_int(value: &Value) -> Option<i64> {
    match value {
        Value::Str(s) => s.trim().parse::<i64>().ok(),
        other => other.to_i64(),
    }
}

/// `[record] = values`: unpack exactly one item, with Python's `ValueError`
/// messages (the converters' caller catches `ValueError`s).
pub fn unpack_single(value: &Value) -> Result<&Value, ConverterError> {
    let Some(items) = value.as_slice() else {
        return Err(ConverterError::Exception(ImportError::value_error(format!(
            "cannot unpack non-iterable {} object",
            value.type_name()
        ))));
    };
    match items.len() {
        1 => Ok(&items[0]),
        0 => Err(ConverterError::Exception(ImportError::value_error(
            "not enough values to unpack (expected 1, got 0)",
        ))),
        len => Err(ConverterError::Exception(ImportError::value_error(format!(
            "too many values to unpack (expected 1, got {len})"
        )))),
    }
}

/// `_str_to_boolean(model, field, value, savepoint)` (ir_fields.py:322): the
/// boolean literals, the translated variants, and `True` + a warning for an
/// unknown value (the caller decides).
pub fn str_to_boolean<'a>(
    self_: &'a Records,
    model: &'a Records,
    field: &'a FieldRef,
    value: &'a Value,
    savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let _ = (model, &savepoint);
        let lowered = python_str(value)?.to_lowercase();
        // all translatables used for booleans; the untranslated literals come
        // first ("don't use potentially translated values")
        let mut trues: Vec<String> = vec!["1".into(), "true".into(), "yes".into()];
        for word in super::records::get_boolean_translations(self_, "true").await? {
            trues.push(word.to_lowercase());
        }
        for word in super::records::get_boolean_translations(self_, "yes").await? {
            trues.push(word.to_lowercase());
        }
        if trues.iter().any(|word| *word == lowered) {
            return Ok((Value::Bool(true), Vec::new()));
        }
        let mut falses: Vec<String> = vec!["".into(), "0".into(), "false".into(), "no".into()];
        for word in super::records::get_boolean_translations(self_, "false").await? {
            falses.push(word.to_lowercase());
        }
        for word in super::records::get_boolean_translations(self_, "no").await? {
            falses.push(word.to_lowercase());
        }
        if falses.iter().any(|word| *word == lowered) {
            return Ok((Value::Bool(false), Vec::new()));
        }
        if super::records::context_has(self_, "import_skip_records", field.name()) {
            return Ok((Value::Null, Vec::new()));
        }
        let error = format_import_error(
            "ValueError",
            "Unknown value '%s' for boolean field '%%(field)s'",
            value,
            Some(v!({"moreinfo": "Use '1' for yes and '0' for no"})),
        )?;
        Ok((Value::Bool(true), vec![error]))
    })
}

/// `_str_to_integer(model, field, value, savepoint)` (ir_fields.py:353).
pub fn str_to_integer<'a>(
    _self_: &'a Records,
    _model: &'a Records,
    _field: &'a FieldRef,
    value: &'a Value,
    _savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        match py_int(value) {
            Some(int_value) => Ok((Value::Int(int_value), Vec::new())),
            None => {
                let error = format_import_error(
                    "ValueError",
                    "'%s' does not seem to be an integer for field '%%(field)s'",
                    value,
                    None,
                )?;
                Err(ConverterError::Exception(error))
            }
        }
    })
}

/// `_str_to_float(model, field, value, savepoint)` (ir_fields.py:364); also
/// registered as `_str_to_monetary` (`_str_to_monetary = _str_to_float`).
pub fn str_to_float<'a>(
    _self_: &'a Records,
    _model: &'a Records,
    _field: &'a FieldRef,
    value: &'a Value,
    _savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        match value.to_f64() {
            Some(float_value) => Ok((Value::Float(float_value), Vec::new())),
            None => {
                let error = format_import_error(
                    "ValueError",
                    "'%s' does not seem to be a number for field '%%(field)s'",
                    value,
                    None,
                )?;
                Err(ConverterError::Exception(error))
            }
        }
    })
}

/// `_str_id(model, field, value, savepoint)` (ir_fields.py:377); also
/// registered as `_str_to_reference` / `_str_to_char` / `_str_to_text` /
/// `_str_to_binary` / `_str_to_html`.
pub fn str_id<'a>(
    _self_: &'a Records,
    _model: &'a Records,
    _field: &'a FieldRef,
    value: &'a Value,
    _savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move { Ok((value.clone(), Vec::new())) })
}

/// `_str_to_json(model, field, value, savepoint)` (ir_fields.py:209).
pub fn str_to_json<'a>(
    _self_: &'a Records,
    _model: &'a Records,
    _field: &'a FieldRef,
    value: &'a Value,
    _savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let source = python_str(value)?;
        match serde_json::from_str::<serde_json::Value>(source) {
            Ok(json) => Ok((Value::from_json(json), Vec::new())),
            Err(_) => {
                let error = format_import_error(
                    "ValueError",
                    "'%s' does not seem to be a valid JSON for field '%%(field)s'",
                    value,
                    None,
                )?;
                Err(ConverterError::Exception(error))
            }
        }
    })
}

/// `_str_to_properties_definition(model, field, value, savepoint)`
/// (ir_fields.py:216): a JSON list of property definitions, validated with
/// the field's own `convert_to_cache`.
pub fn str_to_properties_definition<'a>(
    self_: &'a Records,
    model: &'a Records,
    field: &'a FieldRef,
    value: &'a Value,
    savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let (definition, warnings) = str_to_json(self_, model, field, value, savepoint).await?;
        if !is_list_of(&definition, |item| matches!(item, Value::Object(_))) {
            let error = format_import_error(
                "ValueError",
                "'%(value)s' does not seem to be a valid properties definition for field '%%(field)s': %(error)s",
                &v!({"value": value.clone(), "error": "Properties definitions must be dicts"}),
                None,
            )?;
            return Err(ConverterError::Exception(error));
        }
        if let Err(error) = field.field_def()?.convert_to_cache(&definition, model, true).await {
            let error = format_import_error(
                "ValueError",
                "'%(value)s' does not seem to be a valid properties definition for field '%%(field)s': %(error)s",
                &v!({"value": value.clone(), "error": Value::from(error.to_string())}),
                None,
            )?;
            return Err(ConverterError::Exception(error));
        }
        Ok((definition, warnings))
    })
}

/// `_str_to_properties(model, field, value, savepoint)` (ir_fields.py:227):
/// the values of the individual properties of a `properties` field, given as
/// the technical list of property dicts (or its JSON).
pub fn str_to_properties<'a>(
    self_: &'a Records,
    model: &'a Records,
    field: &'a FieldRef,
    value: &'a Value,
    savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let mut savepoint = savepoint;
        let mut value = value.clone();
        // If we want to import the all properties at once (with the technical value)
        if let Value::Str(source) = &value {
            match serde_json::from_str::<serde_json::Value>(source) {
                Ok(json) => value = Value::from_json(json),
                Err(_) => {
                    let error = format_import_error(
                        "ValueError",
                        "Unable to import'%%(field)s' Properties field as a whole, target individual property instead.",
                        &Value::Tuple(Vec::new()),
                        None,
                    )?;
                    return Err(ConverterError::Exception(error));
                }
            }
        }
        let mut properties = match &value {
            Value::Array(items) => items.clone(),
            _ => {
                let error = format_import_error(
                    "ValueError",
                    "Unable to import'%%(field)s' Properties field as a whole, target individual property instead.",
                    &v!({"value": value.clone()}),
                    None,
                )?;
                return Err(ConverterError::Exception(error));
            }
        };
        let mut warnings: Vec<ImportError> = Vec::new();
        for property_value in &mut properties {
            let Some(property_dict) = property_value.as_object_mut() else {
                return Err(ConverterError::Odoo(OdooError::internal(format!(
                    "'{}' object has no attribute 'keys'",
                    property_value.type_name()
                ))));
            };
            // `property_dict.keys() >= {'name', 'type', 'string'}`
            if ["name", "type", "string"].iter().any(|key| !property_dict.contains_key(*key)) {
                let error = format_import_error(
                    "ValueError",
                    "'%(value)s' does not seem to be a valid Property value for field '%%(field)s'. Each property need at least 'name', 'type' and 'string' attribute.",
                    &v!({"value": Value::Object(property_dict.clone())}),
                    None,
                )?;
                return Err(ConverterError::Exception(error));
            }
            let val = property_dict.get("value").cloned().unwrap_or(Value::Null);
            if !val.is_truthy() {
                continue;
            }
            let property_type = property_dict.get("type").and_then(Value::as_str).unwrap_or("").to_string();
            let label_property = property_dict.get("string").and_then(Value::as_str).unwrap_or("").to_string();
            if property_type == "selection" {
                // either label or the technical value
                let selection = property_dict.get("selection").cloned().unwrap_or(Value::Null);
                let mut new_val: Option<Value> = None;
                if let Some(pairs) = selection.as_slice() {
                    for pair in pairs {
                        let Some(pair) = pair.as_slice() else {
                            return Err(ConverterError::Exception(ImportError::value_error(format!(
                                "cannot unpack non-iterable {} object",
                                pair.type_name()
                            ))));
                        };
                        let sel_val = pair.first().cloned().unwrap_or(Value::Null);
                        let sel_label = pair.get(1).cloned().unwrap_or(Value::Null);
                        // `val in (sel_val, sel_label)`
                        if val.py_eq(&sel_val) || val.py_eq(&sel_label) {
                            new_val = Some(sel_val);
                            break;
                        }
                    }
                }
                match new_val.filter(|new_val| new_val.is_truthy()) {
                    Some(new_val) => {
                        property_dict.insert("value".to_string(), new_val);
                    }
                    None => {
                        let error = format_import_error(
                            "ValueError",
                            "'%(value)s' does not seem to be a valid Selection value for '%(label_property)s' (subfield of '%%(field)s' field).",
                            &v!({"value": val.clone(), "label_property": label_property.clone()}),
                            None,
                        )?;
                        return Err(ConverterError::Exception(error));
                    }
                }
            } else if property_type == "tags" {
                let tags = python_str(&val)?.split(',').map(str::to_string).collect::<Vec<String>>();
                let tags_definition = property_dict.get("tags").cloned().unwrap_or(Value::Null);
                let mut new_val: Vec<Value> = Vec::new();
                for tag in &tags {
                    let mut val_tag: Option<Value> = None;
                    if let Some(entries) = tags_definition.as_slice() {
                        for entry in entries {
                            let Some(triple) = entry.as_slice() else {
                                return Err(ConverterError::Exception(ImportError::value_error(format!(
                                    "cannot unpack non-iterable {} object",
                                    entry.type_name()
                                ))));
                            };
                            let tag_val = triple.first().cloned().unwrap_or(Value::Null);
                            let tag_label = triple.get(1).cloned().unwrap_or(Value::Null);
                            // `tag in (tag_val, tag_label)`
                            if Some(tag.as_str()) == tag_val.as_str() || Some(tag.as_str()) == tag_label.as_str() {
                                val_tag = Some(tag_val);
                                break;
                            }
                        }
                    }
                    match val_tag {
                        Some(val_tag) => new_val.push(val_tag),
                        None => {
                            let error = format_import_error(
                                "ValueError",
                                "'%(value)s' does not seem to be a valid Tag value for '%(label_property)s' (subfield of '%%(field)s' field).",
                                &v!({"value": Value::Str(tag.clone()), "label_property": label_property.clone()}),
                                None,
                            )?;
                            return Err(ConverterError::Exception(error));
                        }
                    }
                }
                property_dict.insert("value".to_string(), Value::Array(new_val));
            } else if property_type == "boolean" {
                // new_val, warnings = self._str_to_boolean(model, field, val, savepoint=savepoint)
                // -- the assignment rebinds `warnings`, like the Python source
                let (new_val, new_warnings) =
                    str_to_boolean(self_, model, field, &val, savepoint.as_deref_mut()).await?;
                warnings = new_warnings;
                if warnings.is_empty() {
                    property_dict.insert("value".to_string(), new_val);
                } else {
                    let error = format_import_error(
                        "ValueError",
                        "Unknown value '%(value)s' for boolean '%(label_property)s' property (subfield of '%%(field)s' field).",
                        &v!({"value": val.clone(), "label_property": label_property.clone()}),
                        None,
                    )?;
                    return Err(ConverterError::Exception(error));
                }
            } else if property_type == "many2one" || property_type == "many2many" {
                // [record] = property_dict['value']
                let record = unpack_single(&val)?.clone();
                let (subfield, w1) = super::records::referencing_subfield(self_, &record)?;
                warnings.extend(w1);
                let values = record
                    .get(&subfield)
                    .cloned()
                    .ok_or_else(|| ConverterError::Odoo(OdooError::internal(format!("KeyError: {subfield:?}"))))?;
                let references: Vec<String> = if property_type == "many2many" {
                    python_str(&values)?.split(',').map(str::to_string).collect()
                } else {
                    vec![python_str(&values)?.to_string()]
                };
                // fake_field = FakeField(comodel_name=property_dict['comodel'], name=property_dict['string'])
                let comodel = property_dict.get("comodel").and_then(Value::as_str).ok_or_else(|| {
                    ConverterError::Odoo(OdooError::internal("KeyError: 'comodel'"))
                })?;
                let fake_field = FieldRef::Fake(FakeField::new(comodel, label_property.clone()));
                let mut ids: Vec<Value> = Vec::new();
                for reference in &references {
                    let (id_, ws) = super::records::db_id_for(
                        self_,
                        model,
                        &fake_field,
                        &subfield,
                        &Value::Str(reference.clone()),
                        savepoint.as_deref_mut(),
                    )
                    .await?;
                    ids.push(id_);
                    warnings.extend(ws);
                }
                // property_dict['value'] = ids if many2many else ids[0]
                let new_value = if property_type == "many2many" {
                    Value::Array(ids)
                } else {
                    ids.into_iter().next().ok_or_else(|| {
                        ConverterError::Odoo(OdooError::internal("IndexError: list index out of range"))
                    })?
                };
                property_dict.insert("value".to_string(), new_value);
            } else if property_type == "integer" {
                match py_int(&val) {
                    Some(int_value) => {
                        property_dict.insert("value".to_string(), Value::Int(int_value));
                    }
                    None => {
                        let error = format_import_error(
                            "ValueError",
                            "'%(value)s' does not seem to be an integer for field '%(label_property)s' property (subfield of '%%(field)s' field).",
                            &v!({"value": val.clone(), "label_property": label_property.clone()}),
                            None,
                        )?;
                        return Err(ConverterError::Exception(error));
                    }
                }
            } else if property_type == "float" {
                match val.to_f64() {
                    Some(float_value) => {
                        property_dict.insert("value".to_string(), Value::Float(float_value));
                    }
                    None => {
                        let error = format_import_error(
                            "ValueError",
                            "'%(value)s' does not seem to be an float for field '%(label_property)s' property (subfield of '%%(field)s' field).",
                            &v!({"value": val.clone(), "label_property": label_property.clone()}),
                            None,
                        )?;
                        return Err(ConverterError::Exception(error));
                    }
                }
            }
            // an unknown property type falls through, like the Python source
        }
        Ok((Value::Array(properties), warnings))
    })
}

/// `_str_to_date(model, field, value, savepoint)` (ir_fields.py:383): parse
/// the value with `fields.Date.from_string` and reformat it for writing.
pub fn str_to_date<'a>(
    _self_: &'a Records,
    _model: &'a Records,
    _field: &'a FieldRef,
    value: &'a Value,
    _savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        match date_from_string(value) {
            Ok(parsed) => {
                // fields.Date.to_string(parsed_value): `False` for a falsy value
                let converted = match parsed {
                    Some(date) => Value::Str(date.format(DATE_FORMAT).to_string()),
                    None => Value::Bool(false),
                };
                Ok((converted, Vec::new()))
            }
            Err(_) => {
                let error = format_import_error(
                    "ValueError",
                    "'%s' does not seem to be a valid date for field '%%(field)s'",
                    value,
                    Some(v!({"moreinfo": "Use the format '2012-12-31'"})),
                )?;
                Err(ConverterError::Exception(error))
            }
        }
    })
}

/// `parsed.replace(tzinfo=tz, fold=1).astimezone(UTC)` -- the later instant
/// of an ambiguous local time (PEP 495 `fold=1`). A nonexistent local time
/// (a DST gap) has no mapping in chrono; Python's `fold=1` resolves it with
/// the offset in effect right after the transition, which the port obtains
/// by probing the offset with the value read as UTC (it lands after the
/// transition too).
fn local_to_utc_fold1<Tz: chrono::TimeZone>(tz: &Tz, parsed: chrono::NaiveDateTime) -> chrono::NaiveDateTime {
    use chrono::Offset;
    match tz.from_local_datetime(&parsed).latest() {
        Some(localized) => localized.naive_utc(),
        None => parsed - tz.offset_from_utc_datetime(&parsed).fix(),
    }
}

/// `_str_to_datetime(model, field, value, savepoint)` (ir_fields.py:400):
/// parse the value with `fields.Datetime.from_string`, apply the input
/// timezone and convert to UTC before reformatting for writing.
pub fn str_to_datetime<'a>(
    self_: &'a Records,
    _model: &'a Records,
    _field: &'a FieldRef,
    value: &'a Value,
    _savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let parsed = match datetime_from_string(value) {
            Ok(Some(parsed)) => parsed,
            Ok(None) => {
                // Python crashes on `None.replace(...)` (for_model never
                // hands over a falsy value)
                return Err(ConverterError::Odoo(OdooError::internal(
                    "'NoneType' object has no attribute 'replace'",
                )));
            }
            Err(_) => {
                let error = format_import_error(
                    "ValueError",
                    "'%s' does not seem to be a valid datetime for field '%%(field)s'",
                    value,
                    Some(v!({"moreinfo": "Use the format '2012-12-31 23:59:59'"})),
                )?;
                return Err(ConverterError::Exception(error));
            }
        };
        // input_tz = self._input_tz() -- apply input tz to the parsed naive
        // datetime, and convert to UTC before reformatting for writing
        let input_tz = super::records::input_tz(self_).await?;
        let dt_utc = local_to_utc_fold1(&input_tz, parsed);
        Ok((Value::Str(dt_utc.format(DATETIME_FORMAT).to_string()), Vec::new()))
    })
}

/// `_str_to_selection(model, field, value, savepoint)` (ir_fields.py:461):
/// match the value against the selection items and their translated labels,
/// case-insensitively.
pub fn str_to_selection<'a>(
    self_: &'a Records,
    model: &'a Records,
    field: &'a FieldRef,
    value: &'a Value,
    _savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let lowered = python_str(value)?.to_lowercase();
        // get untranslated values: `self.with_context(lang=None).env` and
        // `field.get_description(env)['selection']` (the description of a
        // selection is its `_description_selection`)
        let untranslated_model = model.with_context(vals!({"lang": null}));
        let field_def = field.field_def().map_err(ConverterError::from)?;
        let selection =
            selection_description_selection(field_def, &untranslated_model).await.map_err(ConverterError::from)?;
        for (item, label) in &selection {
            let mut labels = vec![label.to_lowercase()];
            if field.selection_is_callable() {
                // the labels of the method selection (`field._description_selection(self.env)`)
                let described =
                    selection_description_selection(field_def, model).await.map_err(ConverterError::from)?;
                for (item2, label2) in &described {
                    if item2 == item {
                        labels.push(label2.to_lowercase());
                        break;
                    }
                }
            } else {
                for translated in super::records::get_selection_translations(self_, field, label).await? {
                    labels.push(translated.to_lowercase());
                }
            }
            // case insensitive comparaison of string to allow to set the
            // value even if the given 'value' param is not exactly (case
            // sensitive) the same as one of the selection item.
            if lowered == item.to_lowercase() || labels.iter().any(|label| *label == lowered) {
                return Ok((Value::Str(item.clone()), Vec::new()));
            }
        }
        if super::records::context_has(self_, "import_skip_records", field.name()) {
            return Ok((Value::Null, Vec::new()));
        } else if super::records::context_has(self_, "import_set_empty_fields", field.name()) {
            return Ok((Value::Bool(false), Vec::new()));
        }
        // {'moreinfo': [_label or str(item) for item, _label in selection if _label or item]}
        let moreinfo = Value::from_vec(
            selection
                .iter()
                .filter(|(item, label)| !label.is_empty() || !item.is_empty())
                .map(|(item, label)| if label.is_empty() { Value::Str(item.clone()) } else { Value::Str(label.clone()) })
                .collect::<Vec<Value>>(),
        );
        let error = format_import_error(
            "ValueError",
            "Value '%s' not found in selection field '%%(field)s'",
            value,
            Some(v!({"moreinfo": moreinfo})),
        )?;
        Err(ConverterError::Exception(error))
    })
}

/// `_str_to_many2one(model, field, values, savepoint)` (ir_fields.py:659):
/// should only be one record, unpack it and resolve its reference.
pub fn str_to_many2one<'a>(
    self_: &'a Records,
    model: &'a Records,
    field: &'a FieldRef,
    value: &'a Value,
    savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let mut savepoint = savepoint;
        // Should only be one record, unpack
        let record = unpack_single(value)?.clone();
        let (subfield, w1) = super::records::referencing_subfield(self_, &record)?;
        let subfield_value = record.get(&subfield).cloned().ok_or_else(|| {
            ConverterError::Odoo(OdooError::internal(format!("KeyError: {subfield:?}")))
        })?;
        let (id, w2) =
            super::records::db_id_for(self_, model, field, &subfield, &subfield_value, savepoint.as_deref_mut())
                .await?;
        let mut warnings = w1;
        warnings.extend(w2);
        Ok((id, warnings))
    })
}

/// `_str_to_many2one_reference(model, field, value, savepoint)`
/// (ir_fields.py:669): an integer, like `_str_to_integer`.
pub fn str_to_many2one_reference<'a>(
    self_: &'a Records,
    model: &'a Records,
    field: &'a FieldRef,
    value: &'a Value,
    savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move { str_to_integer(self_, model, field, value, savepoint).await })
}

/// `_str_to_many2many(model, field, value, savepoint)` (ir_fields.py:673):
/// one record whose subfield holds comma-separated references.
pub fn str_to_many2many<'a>(
    self_: &'a Records,
    model: &'a Records,
    field: &'a FieldRef,
    value: &'a Value,
    savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let mut savepoint = savepoint;
        let record = unpack_single(value)?.clone();
        let (subfield, mut warnings) = super::records::referencing_subfield(self_, &record)?;
        let references_value = record.get(&subfield).cloned().ok_or_else(|| {
            ConverterError::Odoo(OdooError::internal(format!("KeyError: {subfield:?}")))
        })?;
        let references = python_str(&references_value)?.split(',').map(str::to_string);
        let mut ids: Vec<Value> = Vec::new();
        for reference in references {
            let (id, ws) = super::records::db_id_for(
                self_,
                model,
                field,
                &subfield,
                &Value::Str(reference),
                savepoint.as_deref_mut(),
            )
            .await?;
            ids.push(id);
            warnings.extend(ws);
        }
        if super::records::context_has(self_, "import_set_empty_fields", field.name())
            && ids.iter().any(Value::is_null)
        {
            ids.retain(|id| id.is_truthy());
        } else if super::records::context_has(self_, "import_skip_records", field.name())
            && ids.iter().any(Value::is_null)
        {
            return Ok((Value::Null, warnings));
        }
        // `[Command.link(id) for id in ids]` / `[Command.set(ids)]` -- the ids
        // may hold unresolved references (`None` in Python), kept as-is like
        // the Python source does
        let commands =
            if self_.env().context().get("update_many2many").is_some_and(Value::is_truthy) {
            Value::from_vec(ids.iter().map(|id| {
                Value::Tuple(vec![Value::Int(Command::Link.code()), id.clone(), Value::Int(0)])
            }))
        } else {
            Value::Tuple(vec![Value::Int(Command::Set.code()), Value::Int(0), Value::Array(ids)])
        };
        Ok((commands, warnings))
    })
}

/// The `log(f, exception)` closure of `_str_to_one2many` (ir_fields.py:716):
/// warnings are collected; the errors get the comodel field label appended
/// to their `%(field)s` template and are re-raised.
fn one2many_log(
    comodel: &Records,
    f: &str,
    mut exception: ImportError,
    warnings: &mut Vec<ImportError>,
) -> OdooResult<()> {
    if !exception.is_warning() {
        let current_field_name = comodel.class().get_field(f)?.string.clone().unwrap_or_default();
        let arg0 = exception
            .args
            .first()
            .map(Value::to_string)
            .unwrap_or_default()
            .replace("%(field)s", &format!("%(field)s/{current_field_name}"));
        if exception.args.is_empty() {
            exception.args.push(Value::Null);
        }
        exception.args[0] = Value::Str(arg0);
        return Err(ConverterError::Exception(exception).into_odoo_error());
    }
    warnings.push(exception);
    Ok(())
}

/// `_str_to_one2many(model, field, records, savepoint)` (ir_fields.py:695):
/// the records of the comodel, converted with `for_model`, plus their
/// referencing subfield when they have one.
pub fn str_to_one2many<'a>(
    self_: &'a Records,
    model: &'a Records,
    field: &'a FieldRef,
    value: &'a Value,
    savepoint: Option<&'a mut Savepoint>,
) -> BoxedConverter<'a> {
    Box::pin(async move {
        let mut savepoint = savepoint;
        let records_list = value.as_slice().ok_or_else(|| {
            ConverterError::Exception(ImportError::value_error(format!(
                "cannot unpack non-iterable {} object",
                value.type_name()
            )))
        })?;
        // name_create_enabled_fields of the comodel: the keys prefixed with
        // '<field.name>/'
        let prefix = format!("{}/", field.name());
        let name_create_enabled_fields = self_
            .env()
            .context()
            .get("name_create_enabled_fields")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut relative_name_create_enabled_fields = Object::new();
        for (key, value) in &name_create_enabled_fields {
            if let Some(rest) = key.strip_prefix(&prefix) {
                relative_name_create_enabled_fields.insert(rest.to_string(), value.clone());
            }
        }
        let mut warnings: Vec<ImportError> = Vec::new();
        let mut records: Vec<Value> = records_list.to_vec();
        if records.len() == 1 {
            let Some(first) = records[0].as_object() else {
                return Err(ConverterError::Odoo(OdooError::internal(
                    "a one2many record must be a dict",
                )));
            };
            if exclude_ref_fields(first).is_empty() {
                // only one row with only ref field, field=ref1,ref2,ref3 as in m2o/m2m
                let record = Value::Object(first.clone());
                let (subfield, ws) = super::records::referencing_subfield(self_, &record)?;
                warnings.extend(ws);
                // transform [{subfield:ref1,ref2,ref3}] into
                // [{subfield:ref1},{subfield:ref2},{subfield:ref3}]
                let references = record.get(&subfield).cloned().ok_or_else(|| {
                    ConverterError::Odoo(OdooError::internal(format!("KeyError: {subfield:?}")))
                })?;
                let references = python_str(&references)?.split(',').map(str::to_string);
                records = references
                    .map(|item| {
                        let mut entry = Object::new();
                        entry.insert(subfield.clone(), Value::Str(item));
                        Value::Object(entry)
                    })
                    .collect();
            }
        }
        // Complete the field hierarchy path
        // E.g. For "parent/child/subchild", field hierarchy path for "subchild" is ['parent', 'child']
        let mut parent_fields_hierarchy: Vec<Value> = self_
            .env()
            .context()
            .get("parent_fields_hierarchy")
            .and_then(Value::as_slice)
            .map(|items| items.to_vec())
            .unwrap_or_default();
        parent_fields_hierarchy.push(Value::Str(field.name().to_string()));
        // convert = self.with_context(...).for_model(self.env[field.comodel_name],
        // savepoint=savepoint)
        let comodel_name = field.comodel_name().ok_or_else(|| {
            ConverterError::Odoo(OdooError::internal(format!(
                "field {} has no attribute 'comodel_name'",
                field.name()
            )))
        })?;
        let comodel = self_.env().model(comodel_name);
        let converter_self = self_.with_context(vals!({
            "name_create_enabled_fields": Value::Object(relative_name_create_enabled_fields),
            "parent_fields_hierarchy": Value::Array(parent_fields_hierarchy),
        }));
        let mut commands: Vec<Value> = Vec::new();
        for record_value in &records {
            let Some(record) = record_value.as_object() else {
                return Err(ConverterError::Odoo(OdooError::internal(
                    "a one2many record must be a dict",
                )));
            };
            let refs = only_ref_fields(record);
            // writable = convert(exclude_ref_fields(record), log)
            let mut writable = super::records::for_model_convert(
                &converter_self,
                &comodel,
                &exclude_ref_fields(record),
                &mut |f, exception| one2many_log(&comodel, f, exception, &mut warnings),
                "str",
                savepoint.as_deref_mut(),
            )
            .await?;
            let mut id_value = Value::Null;
            if !refs.is_empty() {
                let refs_value = Value::Object(refs);
                let (subfield, w1) = super::records::referencing_subfield(self_, &refs_value)?;
                warnings.extend(w1);
                let subfield_value = record.get(&subfield).cloned().unwrap_or(Value::Null);
                match super::records::db_id_for(
                    self_,
                    model,
                    field,
                    &subfield,
                    &subfield_value,
                    savepoint.as_deref_mut(),
                )
                .await
                {
                    Ok((id_, w2)) => {
                        id_value = id_;
                        warnings.extend(w2);
                    }
                    // except ValueError: if subfield != 'id': raise
                    Err(ConverterError::Exception(exception))
                        if exception.is_value_error() && subfield == "id" =>
                    {
                        // writable['id'] = record['id']
                        let record_id = record.get("id").cloned().ok_or_else(|| {
                            ConverterError::Odoo(OdooError::internal("KeyError: 'id'"))
                        })?;
                        writable.insert("id".into(), record_id);
                    }
                    Err(error) => return Err(error),
                }
            }
            if id_value.is_truthy() {
                // commands.append(Command.link(id))
                // commands.append(Command.update(id, writable))
                let id = id_value.as_i64().ok_or_else(|| {
                    ConverterError::Odoo(OdooError::internal("the record id must be an integer"))
                })?;
                commands
                    .push(Value::Tuple(vec![Value::Int(Command::Link.code()), Value::Int(id), Value::Int(0)]));
                commands.push(Value::Tuple(vec![
                    Value::Int(Command::Update.code()),
                    Value::Int(id),
                    Value::Object(writable),
                ]));
            } else {
                // commands.append(Command.create(writable))
                commands.push(Value::Tuple(vec![
                    Value::Int(Command::Create.code()),
                    Value::Int(0),
                    Value::Object(writable),
                ]));
            }
        }
        Ok((Value::Array(commands), warnings))
    })
}

/// `to_field(model, field, fromtype=str, *, savepoint)` (ir_fields.py:161):
/// fetches a converter for the provided field object, from the specified
/// type -- `getattr(self, '_%s_to_%s' % (typename, field.type), None)`.
/// Python returns a `functools.partial` binding `(model, field,
/// savepoint)`; the port returns the Python method name and the converter
/// function, whose arguments are bound at each call. `None` when the field
/// type has no converter, or when ``fromtype`` is not `str` (the port only
/// ports the string converters -- the only ones the import machinery uses).
pub fn to_field_converter(
    _self_: &Records,
    _model: &Records,
    field: &FieldRef,
    fromtype: &str,
) -> Option<(&'static str, ConverterFn)> {
    // typename = fromtype.__name__ if isinstance(fromtype, type) else fromtype
    if fromtype != "str" {
        return None;
    }
    let type_name = field.type_name()?;
    let (name, converter): (&'static str, ConverterFn) = match type_name {
        "boolean" => ("_str_to_boolean", str_to_boolean),
        "integer" => ("_str_to_integer", str_to_integer),
        "float" => ("_str_to_float", str_to_float),
        // _str_to_monetary = _str_to_float
        "monetary" => ("_str_to_monetary", str_to_float),
        "json" => ("_str_to_json", str_to_json),
        "properties_definition" => ("_str_to_properties_definition", str_to_properties_definition),
        "properties" => ("_str_to_properties", str_to_properties),
        // _str_to_reference = _str_to_char = _str_to_text = _str_to_binary = _str_to_html = _str_id
        "char" => ("_str_to_char", str_id),
        "text" => ("_str_to_text", str_id),
        "binary" => ("_str_to_binary", str_id),
        "html" => ("_str_to_html", str_id),
        "reference" => ("_str_to_reference", str_id),
        "date" => ("_str_to_date", str_to_date),
        "datetime" => ("_str_to_datetime", str_to_datetime),
        "selection" => ("_str_to_selection", str_to_selection),
        "many2one" => ("_str_to_many2one", str_to_many2one),
        // _str_to_many2one_reference delegates to _str_to_integer
        "many2one_reference" => ("_str_to_many2one_reference", str_to_many2one_reference),
        "many2many" => ("_str_to_many2many", str_to_many2many),
        "one2many" => ("_str_to_one2many", str_to_one2many),
        _ => return None,
    };
    Some((name, converter))
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::{ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    // the sibling module, resolved through the parent (`ir_fields`)
    use super::super::records;

    // A minimal `block_on` for the async tests: the futures of the converters
    // complete on the first poll on the detached environment (no database
    // I/O), so a no-op waker is enough.
    fn block_on<F: Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        static VTABLE: RawWakerVTable = RawWakerVTable::new(|_| RawWaker::new(std::ptr::null(), &VTABLE), |_| {}, |_| {}, |_| {});
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                // never expected: nothing in the detached environment pends
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// A `res.partner`-like class with one field of every type the
    /// converters handle, and the stubs the converters call into
    /// (`res.lang`, `ir.model.fields`, `ir.model.fields.selection`).
    fn test_env() -> (Environment, Records, Records) {
        let mut registry = Registry::init("test_ir_fields_converters", Vec::new());

        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("name".into(), FieldDef::char("name"));
        partner.fields.insert(
            "state".into(),
            // a method selection: the labels come from the stub method below,
            // so no database query happens (the static-selection branch reads
            // the label translations from ir.model.fields.selection)
            FieldDef::selection(
                "state",
                odoo_orm::fields::SelectionSpec::Method("get_state_selection"),
            ),
        );
        partner.methods.insert(
            "get_state_selection".into(),
            Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![
                Method::new("get_state_selection", records::stub_get_state_selection),
            ])),
        );
        partner.fields.insert("active".into(), FieldDef::boolean("active"));
        partner.fields.insert("birthday".into(), FieldDef::date("birthday"));
        partner.fields.insert("created_on".into(), FieldDef::datetime("created_on"));
        partner.fields.insert("amount".into(), FieldDef::float("amount"));
        partner.fields.insert("quantity".into(), FieldDef::integer("quantity"));
        partner.fields.insert("notes".into(), FieldDef::text("notes"));
        partner.fields.insert("logo".into(), FieldDef::binary("logo"));
        partner.fields.insert("info".into(), FieldDef::html("info"));
        partner.fields.insert("reference".into(),
            FieldDef::reference("reference", odoo_orm::fields::SelectionSpec::Static(Vec::new())));
        partner.fields.insert("json_data".into(), FieldDef::json("json_data"));
        partner.fields.insert("parent_id".into(), FieldDef::many2one("parent_id", "res.partner"));
        partner.fields.insert("child_ids".into(), FieldDef::one2many("child_ids", "res.partner", "parent_id"));
        partner.fields.insert(
            "tag_ids".into(),
            FieldDef::many2many("tag_ids", "res.partner", "rel", "partner_id", "tag_id"),
        );
        registry.set_model("res.partner", Arc::new(partner));

        // the stub of `res.lang.get_installed`, used by the boolean
        // translations (the Python-source translations are not ported yet)
        records::install_test_stubs(&mut registry);

        let env = Environment::detached(Arc::new(registry));
        let converter = env.model("ir.fields.converter");
        let model = env.model("res.partner");
        (env, converter, model)
    }

    /// The `(value, warnings)` of a converter call, with the raised
    /// exceptions unwrapped for the assertions.
    fn run<'a>(
        converter: &'a Records,
        model: &'a Records,
        field: &'a FieldRef,
        value: &'a Value,
        func: ConverterFn,
    ) -> Result<(Value, Vec<ImportError>), ConverterError> {
        block_on(func(converter, model, field, value, None))
    }

    fn field<'a>(model: &'a Records, name: &str) -> FieldRef {
        FieldRef::Def(model.class().get_field(name).unwrap().clone())
    }

    /// `test_str_to_boolean`: the literals, the falses, the unknown values
    /// (`True` + a warning), and the `import_skip_records` skip.
    #[test]
    fn test_str_to_boolean() {
        let (env, converter, model) = test_env();
        let field = field(&model, "active");

        for (value, expected) in [
            (v!("1"), Value::Bool(true)),
            (v!("true"), Value::Bool(true)),
            (v!("yes"), Value::Bool(true)),
            (v!("TRUE"), Value::Bool(true)),
            (v!("Yes"), Value::Bool(true)),
            (v!(""), Value::Bool(false)),
            (v!("0"), Value::Bool(false)),
            (v!("false"), Value::Bool(false)),
            (v!("No"), Value::Bool(false)),
        ] {
            let (converted, warnings) =
                run(&converter, &model, &field, &value, str_to_boolean).unwrap();
            assert_eq!(converted, expected, "value {value:?}");
            assert!(warnings.is_empty(), "value {value:?}");
        }

        // an unknown value: True + a ValueError warning
        let (converted, warnings) =
            run(&converter, &model, &field, &v!("maybe"), str_to_boolean).unwrap();
        assert_eq!(converted, Value::Bool(true));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].type_name, "ValueError");
        assert_eq!(
            warnings[0].display_message(),
            "Unknown value 'maybe' for boolean field '%(field)s'"
        );
        assert_eq!(
            warnings[0].args[1].get("moreinfo").and_then(Value::as_str),
            Some("Use '1' for yes and '0' for no")
        );

        // a field listed in import_skip_records: None, no warning
        let converter = converter.with_context(vals!({"import_skip_records": v!(["active"])}));
        let (converted, warnings) =
            run(&converter, &model, &field, &v!("maybe"), str_to_boolean).unwrap();
        assert_eq!(converted, Value::Null);
        assert!(warnings.is_empty());
        let _ = env;
    }

    /// `test_str_to_integer` / `test_str_to_float`: the parsing and the
    /// error messages.
    #[test]
    fn test_str_to_integer_and_float() {
        let (env, converter, model) = test_env();
        let integer = field(&model, "quantity");
        let float = field(&model, "amount");

        let (converted, warnings) = run(&converter, &model, &integer, &v!("42"), str_to_integer).unwrap();
        assert_eq!(converted, Value::Int(42));
        assert!(warnings.is_empty());
        // a decimal string is not an integer (Python `int("3.5")` raises)
        let error = run(&converter, &model, &integer, &v!("3.5"), str_to_integer).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(
            error.display_message(),
            "'3.5' does not seem to be an integer for field '%(field)s'"
        );

        let (converted, warnings) = run(&converter, &model, &float, &v!("1.5"), str_to_float).unwrap();
        assert_eq!(converted, Value::Float(1.5));
        assert!(warnings.is_empty());
        let error = run(&converter, &model, &float, &v!("abc"), str_to_float).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(error.display_message(), "'abc' does not seem to be a number for field '%(field)s'");
        let _ = env;
    }

    /// `test_str_id`: the identity converters pass the value through.
    #[test]
    fn test_str_id() {
        let (env, converter, model) = test_env();
        for name in ["name", "notes", "logo", "info", "reference"] {
            let field = field(&model, name);
            let value = v!("anything");
            let (converted, warnings) = run(&converter, &model, &field, &value, str_id).unwrap();
            assert_eq!(converted, value, "field {name}");
            assert!(warnings.is_empty());
        }
        let _ = env;
    }

    /// `test_str_to_json`: valid JSON parses, invalid JSON raises.
    #[test]
    fn test_str_to_json() {
        let (env, converter, model) = test_env();
        let field = field(&model, "json_data");

        let (converted, warnings) =
            run(&converter, &model, &field, &v!(r#"{"a": [1, 2], "b": "x"}"#), str_to_json).unwrap();
        assert_eq!(converted.get("a").and_then(Value::as_slice).map(|items| items.len()), Some(2));
        assert_eq!(converted.get("b").and_then(Value::as_str), Some("x"));
        assert!(warnings.is_empty());

        let error = run(&converter, &model, &field, &v!("nope"), str_to_json).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(
            error.display_message(),
            "'nope' does not seem to be a valid JSON for field '%(field)s'"
        );
        let _ = env;
    }

    /// `test_str_to_date`: the round trip through the server format, and the
    /// moreinfo of the error.
    #[test]
    fn test_str_to_date() {
        let (env, converter, model) = test_env();
        let field = field(&model, "birthday");

        let (converted, warnings) =
            run(&converter, &model, &field, &v!("2012-12-31"), str_to_date).unwrap();
        assert_eq!(converted, Value::Str("2012-12-31".to_string()));
        assert!(warnings.is_empty());

        let error = run(&converter, &model, &field, &v!("2012-13-45"), str_to_date).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(
            error.display_message(),
            "'2012-13-45' does not seem to be a valid date for field '%(field)s'"
        );
        assert_eq!(
            error.args[1].get("moreinfo").and_then(Value::as_str),
            Some("Use the format '2012-12-31'")
        );
        let _ = env;
    }

    /// `test_str_to_datetime`: the input timezone is applied, then the value
    /// is converted to UTC.
    #[test]
    fn test_str_to_datetime() {
        let (env, converter, model) = test_env();
        let env = env.derived(None, Some(vals!({"tz": "Asia/Tokyo"})), None).unwrap();
        let converter = converter.with_env(env.clone());
        let field = field(&model, "created_on");

        // 09:04:05 +09:00 == 00:04:05 UTC
        let (converted, warnings) =
            run(&converter, &model, &field, &v!("2023-01-02 09:04:05"), str_to_datetime).unwrap();
        assert_eq!(converted, Value::Str("2023-01-02 00:04:05".to_string()));
        assert!(warnings.is_empty());

        let error = run(&converter, &model, &field, &v!("bogus"), str_to_datetime).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(
            error.display_message(),
            "'bogus' does not seem to be a valid datetime for field '%(field)s'"
        );
        assert_eq!(
            error.args[1].get("moreinfo").and_then(Value::as_str),
            Some("Use the format '2012-12-31 23:59:59'")
        );
    }

    /// `test_str_to_selection`: the items and the labels match
    /// case-insensitively; an unknown value lists the labels in `moreinfo`.
    #[test]
    fn test_str_to_selection() {
        let (env, converter, model) = test_env();
        let field = field(&model, "state");

        for (value, expected) in
            [(v!("draft"), "draft"), (v!("DRAFT"), "draft"), (v!("Posted"), "posted"), (v!("posted"), "posted")]
        {
            let (converted, warnings) = run(&converter, &model, &field, &value, str_to_selection).unwrap();
            assert_eq!(converted, Value::Str(expected.to_string()), "value {value:?}");
            assert!(warnings.is_empty());
        }

        let error = run(&converter, &model, &field, &v!("unknown"), str_to_selection).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(
            error.display_message(),
            "Value 'unknown' not found in selection field '%(field)s'"
        );
        let moreinfo = error.args[1].get("moreinfo").and_then(Value::as_slice).unwrap();
        let moreinfo: Vec<&str> = moreinfo.iter().filter_map(Value::as_str).collect();
        assert_eq!(moreinfo, vec!["Draft", "Posted"]);

        // import_set_empty_fields: False for an unknown value
        let converter = converter.with_context(vals!({"import_set_empty_fields": v!(["state"])}));
        let (converted, _warnings) =
            run(&converter, &model, &field, &v!("unknown"), str_to_selection).unwrap();
        assert_eq!(converted, Value::Bool(false));
        let _ = env;
    }

    /// `test_str_to_properties`: the scalar property types.
    #[test]
    fn test_str_to_properties_scalars() {
        let (env, converter, model) = test_env();
        let field = field(&model, "name"); // the field is unused by the property types
        let value = v!([
            v!({"name": "qty", "type": "integer", "string": "Qty", "value": "3"}),
            v!({"name": "rate", "type": "float", "string": "Rate", "value": "2.5"}),
            v!({"name": "ok", "type": "boolean", "string": "Ok", "value": "1"}),
            v!({"name": "size", "type": "selection", "string": "Size",
                "selection": v!([v!(["s", "Small"]), v!(["l", "Large"])]), "value": "Large"}),
            v!({"name": "empty", "type": "integer", "string": "Empty", "value": ""}),
        ]);
        let (converted, warnings) = run(&converter, &model, &field, &value, str_to_properties).unwrap();
        assert!(warnings.is_empty());
        let properties = converted.as_slice().unwrap();
        assert_eq!(properties[0].get("value").and_then(Value::as_i64), Some(3));
        assert_eq!(properties[1].get("value").and_then(Value::to_f64), Some(2.5));
        assert_eq!(properties[2].get("value"), Some(&Value::Bool(true)));
        // the selection matches the label and stores the technical value
        assert_eq!(properties[3].get("value").and_then(Value::as_str), Some("l"));
        // a falsy value is left untouched
        assert_eq!(properties[4].get("value").and_then(Value::as_str), Some(""));

        // a bad integer raises
        let bad = v!([v!({"name": "qty", "type": "integer", "string": "Qty", "value": "x"})]);
        let error = run(&converter, &model, &field, &bad, str_to_properties).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(
            error.display_message(),
            "'x' does not seem to be an integer for field 'Qty' property (subfield of '%(field)s' field)."
        );
        let _ = env;
    }

    /// `test_str_to_properties_json`: the technical value as a JSON string.
    #[test]
    fn test_str_to_properties_json() {
        let (env, converter, model) = test_env();
        let field = field(&model, "name");
        let (converted, warnings) = run(
            &converter,
            &model,
            &field,
            &v!(r#"[{"name": "qty", "type": "integer", "string": "Qty", "value": "7"}]"#),
            str_to_properties,
        )
        .unwrap();
        assert!(warnings.is_empty());
        assert_eq!(converted.as_slice().unwrap()[0].get("value").and_then(Value::as_i64), Some(7));

        // a JSON string that is not a list of dicts
        let error = run(&converter, &model, &field, &v!(r#"{"a": 1}"#), str_to_properties).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert!(error.display_message().contains("Unable to import"), "{error}");
        let _ = env;
    }

    /// `test_str_to_properties_definition`: a definition that is not a list
    /// of dicts is refused with the `convert_to_cache` error message.
    #[test]
    fn test_str_to_properties_definition() {
        let (env, converter, _model) = test_env();
        // a properties_definition field to validate the definitions against
        let mut registry = Registry::init("test_ir_fields_propdef", Vec::new());
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner
            .fields
            .insert("props".into(), FieldDef::properties_definition("props"));
        registry.set_model("res.partner", Arc::new(partner));
        let propdef_env = Environment::detached(Arc::new(registry));
        let model = propdef_env.model("res.partner");
        let field = field(&model, "props");

        // not a list of dicts
        let error = run(
            &converter,
            &model,
            &field,
            &v!(r#"["nope"]"#),
            str_to_properties_definition,
        )
        .unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(
            error.display_message(),
            "'[\"nope\"]' does not seem to be a valid properties definition for field '%(field)s': Properties definitions must be dicts"
        );
        let _ = env;
    }

    /// A valid properties definition goes through the field's own
    /// `convert_to_cache`, which is still `todo!()` in the committed ORM
    /// (fields_properties.rs, unit orm-crud).
    #[test]
    #[ignore = "needs the properties_definition convert_to_cache of the ORM (unit orm-crud)"]
    fn test_str_to_properties_definition_valid() {
        let (env, converter, _model) = test_env();
        let mut registry = Registry::init("test_ir_fields_propdef_valid", Vec::new());
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner
            .fields
            .insert("props".into(), FieldDef::properties_definition("props"));
        registry.set_model("res.partner", Arc::new(partner));
        let propdef_env = Environment::detached(Arc::new(registry));
        let model = propdef_env.model("res.partner");
        let field = field(&model, "props");

        let (converted, warnings) = run(
            &converter,
            &model,
            &field,
            &v!(r#"[{"name": "a", "type": "char", "string": "A"}]"#),
            str_to_properties_definition,
        )
        .unwrap();
        assert!(warnings.is_empty());
        assert_eq!(converted.as_slice().unwrap().len(), 1);
        let _ = env;
    }

    /// `test_to_field_dispatch`: every field type finds its converter, and
    /// an unknown type finds none.
    #[test]
    fn test_to_field_dispatch() {
        let (env, converter, model) = test_env();
        for (field_name, expected) in [
            ("active", "_str_to_boolean"),
            ("quantity", "_str_to_integer"),
            ("amount", "_str_to_float"),
            ("name", "_str_to_char"),
            ("notes", "_str_to_text"),
            ("logo", "_str_to_binary"),
            ("info", "_str_to_html"),
            ("reference", "_str_to_reference"),
            ("birthday", "_str_to_date"),
            ("created_on", "_str_to_datetime"),
            ("state", "_str_to_selection"),
            ("parent_id", "_str_to_many2one"),
            ("child_ids", "_str_to_one2many"),
            ("tag_ids", "_str_to_many2many"),
            ("json_data", "_str_to_json"),
        ] {
            let field = field(&model, field_name);
            let (name, _func) =
                to_field_converter(&converter, &model, &field, "str").unwrap_or_else(|| {
                    panic!("no converter for {field_name}")
                });
            assert_eq!(name, expected, "field {field_name}");
        }
        // no converter for an unknown fromtype, nor for a fake field
        let field = field(&model, "name");
        assert!(to_field_converter(&converter, &model, &field, "bytes").is_none());
        let fake = FieldRef::Fake(FakeField::new("res.country", "Country"));
        assert!(to_field_converter(&converter, &model, &fake, "str").is_none());
        let _ = env;
    }

    /// `test_str_to_one2many_commands`: the records without references are
    /// converted through `for_model` into `Command.create` values.
    #[test]
    fn test_str_to_one2many_commands() {
        let (env, converter, model) = test_env();
        let field = field(&model, "child_ids");
        let value = v!([
            v!({"name": "ChildA"}),
            v!({"name": "ChildB", "active": "1"}),
        ]);
        let (converted, warnings) = run(&converter, &model, &field, &value, str_to_one2many).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let commands = converted.as_slice().unwrap();
        assert_eq!(commands.len(), 2);
        // (CREATE, 0, {'name': 'ChildA'})
        assert_eq!(commands[0].idx(0).and_then(Value::as_i64), Some(0));
        assert_eq!(commands[0].idx(2).and_then(|values| values.get("name")).and_then(Value::as_str), Some("ChildA"));
        // (CREATE, 0, {'name': 'ChildB', 'active': True})
        assert_eq!(commands[1].idx(2).and_then(|values| values.get("name")).and_then(Value::as_str), Some("ChildB"));
        assert_eq!(commands[1].idx(2).and_then(|values| values.get("active")), Some(&Value::Bool(true)));
        let _ = env;
    }
}
