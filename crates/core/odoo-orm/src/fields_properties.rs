//! Port of `odoo/orm/fields_properties.py` (unit: orm-fields-2).
//!
//! `Properties` contains a list of properties (aka "sub-fields") based on a
//! definition stored on a container record; `PropertiesDefinition` is the
//! field of the container holding that definition; `Property` is the record
//! format of a `Properties` field (Python: a `Mapping` over the property
//! values); `SQLWithProperty` wraps an SQL expression with a property
//! accessor.
//!
//! Value conventions (Python formats, expressed with `Value`):
//!
//! - the database/cache format of a `Properties` field is `null` or a dict
//!   `{property_name: value}` (stored as jsonb);
//! - the record format is the same dict (Python wraps it in a `Property`
//!   object — the port keeps the dict as the `Value` and offers the
//!   [`Property`] wrapper separately);
//! - the read format is a list of dicts, each one a property definition of
//!   the container merged with the record's `value`;
//! - the format of `PropertiesDefinition` is a list of property definitions
//!   (a list of dicts) or `null`.

use std::collections::HashSet;
use std::sync::Arc;

use indexmap::IndexMap;
use odoo::prelude::*;

use odoo_tools::misc::iter::{has_list_types, is_list_of};
use odoo_tools::sql::{SqlArg, SQL};

use crate::environments::Environment;
use crate::fields::{FieldDef, FieldType};
use crate::identifiers::{Id, NewId};
use crate::method::Ret;
use crate::query::TableOrName;
use crate::records::Records;
use crate::utils::REGEX_ALPHANUMERIC;

/// The sanitizer options of the `_html` properties
/// (`Properties.HTML_SANITIZE_OPTIONS`).
pub const HTML_SANITIZE_OPTIONS: HtmlSanitizeOptions = HtmlSanitizeOptions {
    sanitize_attributes: true,
    sanitize_tags: true,
    sanitize_style: false,
    sanitize_form: true,
    sanitize_conditional_comments: true,
    strip_style: false,
    strip_classes: false,
};

/// The named sanitizer options (Python passes them as `**kwargs` to
/// `html_sanitize`).
pub struct HtmlSanitizeOptions {
    pub sanitize_attributes: bool,
    pub sanitize_tags: bool,
    pub sanitize_style: bool,
    pub sanitize_form: bool,
    pub sanitize_conditional_comments: bool,
    pub strip_style: bool,
    pub strip_classes: bool,
}

/// The property types a `Properties` field accepts
/// (`Properties.ALLOWED_TYPES`).
pub const ALLOWED_TYPES: &[&str] = &[
    // standard types
    "boolean", "integer", "float", "text", "char", "html", "date", "datetime", "monetary", "signature",
    // relational like types
    "many2one", "many2many", "selection", "tags",
    // UI types
    "separator",
];

/// The keys a property definition requires (`PropertiesDefinition.REQUIRED_KEYS`).
pub const REQUIRED_KEYS: &[&str] = &["name", "type"];

/// The keys a property definition accepts (`PropertiesDefinition.ALLOWED_KEYS`).
pub const ALLOWED_KEYS: &[&str] = &[
    "name", "string", "type", "comodel", "default", "suffix", "selection", "tags", "domain",
    "view_in_cards", "fold_by_default", "currency_field", "hidden",
];

/// The parameter keys removed when the type does not match
/// (`PropertiesDefinition.PROPERTY_PARAMETERS_MAP`).
pub const PROPERTY_PARAMETERS_MAP: &[(&str, &[&str])] = &[
    ("comodel", &["many2one", "many2many"]),
    ("currency_field", &["monetary"]),
    ("domain", &["many2one", "many2many"]),
    ("selection", &["selection"]),
    ("tags", &["tags"]),
];

/// `check_property_field_value_name(property_name)` (fields_properties.py:29).
pub fn check_property_field_value_name(property_name: &str) -> OdooResult<()> {
    if property_name.is_empty() || property_name.len() > 512 || !REGEX_ALPHANUMERIC.is_match(property_name) {
        return Err(OdooError::internal(format!(
            "Wrong property field value name {}.",
            Value::from(property_name).py_repr()
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The `Properties` field
// ---------------------------------------------------------------------------

/// The `definition` parameter of a `Properties` field
/// (`"field.record"` pointing to the definition).
pub fn definition_of(field: &FieldDef) -> Option<&str> {
    match &field.args {
        crate::fields::FieldArgs::Properties { definition } => definition.as_deref().filter(|d| !d.is_empty()),
        _ => None,
    }
}

/// The `(definition_record, definition_record_field)` pair derived from
/// `definition` (Python: `_setup_definition_attrs`, fields_properties.py:95).
///
/// The pair is computed from the `definition` parameter on each use instead
/// of being stored (the port's `FieldDef` has no slot for it — see the status
/// file).
pub fn definition_parts(field: &FieldDef) -> Option<(&str, &str)> {
    let definition = definition_of(field)?;
    debug_assert_eq!(definition.matches('.').count(), 1, "assert self.definition.count('.') == 1");
    let (record, record_field) = definition.rsplit_once('.')?;
    Some((record, record_field))
}

/// `Properties._setup_definition_attrs(model_class)` (fields_properties.py:95):
/// determine the definition record and field, and make the field computed on
/// the definition record.
pub fn setup_definition_attrs(field: &mut FieldDef) -> OdooResult<()> {
    let Some((definition_record, _definition_record_field)) = definition_parts(field) else {
        return Ok(());
    };
    if definition_of(field).is_some_and(|d| d.matches('.').count() != 1) {
        return Err(OdooError::internal("assert self.definition.count('.') == 1"));
    }
    if field.related.is_none() {
        // make the field computed, and set its dependencies
        field.depends = Some(vec![definition_record.to_string()]);
        // Python: self.compute = self._compute — the compute method of the
        // *field class*; the port exposes it as [`compute`] and the registry
        // setup (unit orm-registry) wires it, since a `MethodSpec` names model
        // methods only (see the status file).
    }
    Ok(())
}

/// The definition record field name of a `Properties` field.
pub fn definition_record(field: &FieldDef) -> Option<&str> {
    definition_parts(field).map(|(record, _)| record)
}

/// The definition record field of a `Properties` field.
pub fn definition_record_field(field: &FieldDef) -> Option<&str> {
    definition_parts(field).map(|(_, record_field)| record_field)
}

/// `Properties.convert_to_column` (fields_properties.py:128): the value as a
/// jsonb parameter.
pub async fn convert_to_column(field: &FieldDef, value: &Value, recs: &Records, _validate: bool) -> OdooResult<Value> {
    if field.ty != FieldType::Properties && field.ty != FieldType::PropertiesDefinition {
        return Err(OdooError::internal(format!("{} is not a properties field", field.display_name())));
    }
    let _ = recs;
    if !value.is_truthy() {
        return Ok(null);
    }
    let cache = match field.ty {
        FieldType::Properties => properties_convert_to_cache(field, value, recs, true)?,
        FieldType::PropertiesDefinition => {
            // PropertiesDefinition.convert_to_column — the record cleanup is
            // the `_convert_to_cache_properties_definition` model method
            return definition_convert_to_column(field, value, recs, true).await;
        }
        _ => unreachable!(),
    };
    Ok(Value::from(json_dumps(&cache)?))
}

/// Python `json.dumps(value)` (the exact spacing of the Python encoder is not
/// reproduced — see the status file).
fn json_dumps(value: &Value) -> OdooResult<String> {
    serde_json::to_string(&value.to_json())
        .map_err(|err| OdooError::internal(format!("cannot serialize properties: {err}")))
}

/// `convert_to_cache` dispatched by type (`Properties.convert_to_cache`,
/// fields_properties.py:135, and `PropertiesDefinition.convert_to_cache`,
/// `:1089`).
pub async fn convert_to_cache(field: &FieldDef, value: &Value, records: &Records, validate: bool) -> OdooResult<Value> {
    match field.ty {
        FieldType::Properties => properties_convert_to_cache(field, value, records, validate),
        FieldType::PropertiesDefinition => definition_convert_to_cache(field, value, records, validate).await,
        _ => Err(OdooError::internal(format!("{} is not a properties field", field.display_name()))),
    }
}

/// `convert_to_record` dispatched by type (`Properties.convert_to_record`,
/// fields_properties.py:180, and `PropertiesDefinition.convert_to_record`,
/// `:1112`).
pub async fn convert_to_record(field: &FieldDef, value: &Value, record: &Records) -> OdooResult<Value> {
    match field.ty {
        FieldType::Properties => properties_convert_to_record(field, value, record).await,
        FieldType::PropertiesDefinition => definition_convert_to_record(field, value, record).await,
        _ => Err(OdooError::internal(format!("{} is not a properties field", field.display_name()))),
    }
}

/// `Properties.convert_to_write` (fields_properties.py:232): if we write a
/// list on the child, update the definition record. The write() method below
/// performs that update; the conversion itself is the identity.
pub async fn convert_to_write(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let _ = (field, value, recs);
    Ok(value.clone())
}

/// `convert_to_read` dispatched by type (`Properties.convert_to_read`,
/// fields_properties.py:201, and `PropertiesDefinition.convert_to_read`,
/// `:1157`).
pub async fn convert_to_read(field: &FieldDef, value: &Value, record: &Records, use_display_name: bool) -> OdooResult<Value> {
    match field.ty {
        FieldType::Properties => properties_convert_to_read(field, value, record, use_display_name).await,
        FieldType::PropertiesDefinition => definition_convert_to_read(field, value, record, use_display_name).await,
        _ => Err(OdooError::internal(format!("{} is not a properties field", field.display_name()))),
    }
}

/// `convert_to_export` dispatched by type (`Properties.convert_to_export`,
/// fields_properties.py:236, and `PropertiesDefinition.convert_to_export`,
/// `:1170`).
pub async fn convert_to_export(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    match field.ty {
        FieldType::Properties => {
            let _ = recs;
            // isinstance(value, Property): the wrapper travels as its values
            let value = match value.as_object() {
                Some(object) => Value::Object(object.clone()),
                None => value.clone(),
            };
            Ok(if value.is_truthy() { value } else { Value::from("") })
        }
        FieldType::PropertiesDefinition => definition_convert_to_export(field, value, recs),
        _ => Err(OdooError::internal(format!("{} is not a properties field", field.display_name()))),
    }
}

/// Python `json.loads(value)`.
fn json_loads(value: &str) -> OdooResult<Value> {
    serde_json::from_str::<serde_json::Value>(value)
        .map(Value::from_json)
        .map_err(|err| OdooError::internal(format!("cannot parse properties: {err}")))
}

/// `Properties.convert_to_cache` (fields_properties.py:135): any format →
/// cache format `{name: value}` or None.
pub fn properties_convert_to_cache(field: &FieldDef, value: &Value, records: &Records, validate: bool) -> OdooResult<Value> {
    let _ = records;
    if field.ty != FieldType::Properties {
        return Err(OdooError::internal(format!("{} is not a properties field", field.display_name())));
    }
    if !value.is_truthy() {
        return Ok(null);
    }
    let value = match value {
        // isinstance(value, dict): avoid accidental side effects from shared
        // mutable data (a `Property` wrapper is passed as its values dict by
        // the caller — Python: `value = value._values`)
        Value::Object(_) => value.clone(),
        Value::Str(text) => {
            let loaded = json_loads(text)?;
            if loaded.as_object().is_none() {
                return Err(OdooError::internal(format!("Wrong property value {}", loaded.py_repr())));
            }
            loaded
        }
        Value::Array(_) => {
            // Convert the list with all definitions into a simple dict
            // {name: value} to store the strict minimum on the child
            let mut items = value.as_slice().unwrap_or_default().to_vec();
            remove_display_name(&mut items, "value");
            Value::Object(list_to_dict(&items)?)
        }
        _ => {
            return Err(OdooError::internal(format!(
                "Wrong property type {:?}",
                value.type_name()
            )))
        }
    };
    let mut value = value;
    if validate {
        // Sanitize `_html` flagged properties
        if let Some(object) = value.as_object_mut() {
            let names: Vec<String> = object.keys().cloned().collect();
            for property_name in names {
                if property_name.ends_with("_html") {
                    let sanitized = sanitize_html_property(object.get(&property_name).unwrap_or(&null))?;
                    object.insert(property_name, sanitized);
                }
            }
        }
    }
    Ok(value)
}

/// Python `html_sanitize(value, **HTML_SANITIZE_OPTIONS)` on a property value.
fn sanitize_html_property(value: &Value) -> OdooResult<Value> {
    let options = &HTML_SANITIZE_OPTIONS;
    let sanitized = odoo_tools::mail::html_sanitize(
        value.as_str(),
        true,
        options.sanitize_tags,
        options.sanitize_attributes,
        options.sanitize_style,
        options.sanitize_form,
        options.sanitize_conditional_comments,
        options.strip_style,
        options.strip_classes,
        "",
    )?;
    Ok(match sanitized {
        Some(sanitized) => Value::from(sanitized),
        None => Value::Bool(false),
    })
}

/// `Properties.convert_to_record` (fields_properties.py:180): the record
/// format is a `Property` over the value dict.
pub async fn properties_convert_to_record(field: &FieldDef, value: &Value, record: &Records) -> OdooResult<Value> {
    if field.ty != FieldType::Properties {
        return Err(OdooError::internal(format!("{} is not a properties field", field.display_name())));
    }
    let _ = record;
    // Python: Property(value or {}, self, record) — the port keeps the dict;
    // wrap it with [`Property::new`] where the mapping behavior is needed.
    Ok(match value.as_object() {
        Some(object) => Value::Object(object.clone()),
        _ => Value::Object(Object::new()),
    })
}

/// Build the [`Property`] wrapper of a record value (Python: the
/// `Property(values, field, record)` constructor).
pub fn properties_new(field: FieldDef, values: Object, record: Records) -> Property {
    Property::new(values, field, record)
}

/// `Properties.convert_to_read` (fields_properties.py:201).
pub async fn properties_convert_to_read(field: &FieldDef, value: &Value, record: &Records, use_display_name: bool) -> OdooResult<Value> {
    let result = properties_convert_to_read_multi(field, &[value.clone()], record, use_display_name).await?;
    Ok(result.into_iter().next().unwrap_or(Value::Array(Vec::new())))
}

/// `Properties.convert_to_read_multi(values, records, use_display_name=True)`
/// (fields_properties.py:204).
pub async fn properties_convert_to_read_multi(field: &FieldDef, values: &[Value], records: &Records, use_display_name: bool) -> OdooResult<Vec<Value>> {
    if field.ty != FieldType::Properties {
        return Err(OdooError::internal(format!("{} is not a properties field", field.display_name())));
    }
    if records.is_empty() {
        return Ok(values.to_vec());
    }
    assert_eq!(values.len(), records.len(), "assert len(values) == len(records)");
    let field = field.clone();
    let mut result = Vec::with_capacity(values.len());
    for (record, value) in records.iter().zip(values) {
        // each value is either False or a dict (a Property carries its values)
        let value = match value.as_object() {
            Some(object) => Value::Object(object.clone()),
            None => value.clone(),
        };
        if let Some(definition) = properties_definition_of(&field, &record).await? {
            let value = if value.is_truthy() { value } else { Value::Object(Object::new()) };
            let Some(object) = value.as_object() else {
                return Err(OdooError::internal(format!("Wrong type {}", value.py_repr())));
            };
            result.push(Value::from_vec(dict_to_list(object, definition.as_slice().unwrap_or_default())?));
        } else {
            result.push(Value::Array(Vec::new()));
        }
    }

    // read everything needed in batch for the given records
    let res_ids_per_model = get_res_ids_per_model(records.env(), &result).await?;

    // value is in record format
    for value in &mut result {
        if let Value::Array(items) = value {
            parse_json_types(items, records.env(), &res_ids_per_model)?;
        }
    }

    if use_display_name {
        for value in &mut result {
            if let Value::Array(items) = value {
                add_display_name(items, records.env(), &["value", "default"]).await?;
            }
        }
    }
    Ok(result)
}

/// `Properties._get_properties_definition(record)` (fields_properties.py:405):
/// the properties definition of the given record.
pub async fn properties_definition_of(field: &FieldDef, record: &Records) -> OdooResult<Option<Value>> {
    let Some(definition_record) = definition_record(field) else {
        return Err(OdooError::internal(format!("{} has no definition", field.display_name())));
    };
    let Some(definition_record_field) = definition_record_field(field) else {
        return Err(OdooError::internal(format!("{} has no definition", field.display_name())));
    };
    let container = record.recs(definition_record).await?;
    if container.is_empty() {
        return Ok(None);
    }
    Ok(Some(container.sudo(true).get(definition_record_field).await?))
}

/// `Properties._get_res_ids_per_model(env, values_list)` (fields_properties.py:242):
/// read everything needed in batch for the given records.
pub async fn get_res_ids_per_model(env: &Environment, values_list: &[Value]) -> OdooResult<IndexMap<String, HashSet<i64>>> {
    // ids per model we need to fetch in batch to put in cache
    let mut ids_per_model: IndexMap<String, Vec<i64>> = IndexMap::new();
    for record_values in values_list {
        for property_definition in record_values.as_slice().unwrap_or_default() {
            let Some(definition) = property_definition.as_object() else { continue };
            let comodel = definition.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
            let type_ = definition.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
            let mut property_value = definition.get("value").cloned().unwrap_or_else(|| v!([]));
            let mut default = definition.get("default").cloned().unwrap_or_else(|| v!([]));

            if (type_ != "many2one" && type_ != "many2many") || !env.contains_model(&comodel) {
                continue;
            }

            if type_ == "many2one" {
                default = if default.is_truthy() { v!([default]) } else { v!([]) };
                property_value = if property_value.as_i64().is_some() { v!([property_value]) } else { v!([]) };
            } else if !is_list_of(&property_value, Value::is_number) {
                property_value = v!([]);
            }

            let entry = ids_per_model.entry(comodel).or_default();
            for id in default.as_slice().unwrap_or_default().iter().chain(property_value.as_slice().unwrap_or_default()) {
                if let Some(id) = id.as_i64() {
                    if !entry.contains(&id) {
                        entry.push(id);
                    }
                }
            }
        }
    }

    // check existence and pre-fetch in batch
    let res_ids_per_model = IndexMap::new();
    for (model, ids) in ids_per_model {
        let recs = env.model(&model).browse(ids);
        // recs.exists() — the recordset method belongs to unit orm-records
        let _ = recs;
        todo!("TODO(port): fields_properties.py:278 uses Records::exists and the display_name prefetch (units orm-records/orm-read)");
    }
    Ok(res_ids_per_model)
}

/// `Properties.write(records, value)` (fields_properties.py:288): check if the
/// properties definition has been changed, and update the container when it
/// has.
pub async fn write(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    if field.ty != FieldType::Properties {
        return Err(OdooError::internal(format!("{} is not a properties field", field.display_name())));
    }
    let mut value = value.clone();
    if let Value::Str(text) = &value {
        value = json_loads(text)?;
    }
    if let Some(definition_record) = definition_record(field) {
        let containers = records.recs(definition_record).await?;
        if containers.len() > 1 && value.is_truthy() {
            return Err(OdooError::user(
                "Updating records with different property fields definitions is not supported. \
                 Update by separate definition instead.",
            ));
        }
    }
    if value.as_object().is_some() {
        // don't need to write on the container definition
        return base_write(field, records, &value).await;
    }
    let mut items = value.as_slice().unwrap_or_default().to_vec();
    let definition_changed = items.iter().any(|definition| {
        definition
            .get("definition_changed")
            .is_some_and(Value::is_truthy)
            || definition.get("definition_deleted").is_some_and(Value::is_truthy)
    });
    if definition_changed {
        items.retain(|definition| !definition.get("definition_deleted").is_some_and(Value::is_truthy));
        for definition in &mut items {
            if let Some(object) = definition.as_object_mut() {
                object.shift_remove("definition_changed");
            }
        }

        // update the properties definition on the container
        if let Some(definition_record) = definition_record(field) {
            let container = records.recs(definition_record).await?;
            if !container.is_empty() {
                if let Some(definition_record_field) = definition_record_field(field) {
                    let mut properties_definition = items.clone();
                    for property_definition in &mut properties_definition {
                        if let Some(object) = property_definition.as_object_mut() {
                            object.shift_remove("value");
                        }
                    }
                    // boxed: `set` leads back here through `field_write_by_type`
                    // (a properties field of a container of a properties field)
                    Box::pin(container.set(
                        definition_record_field,
                        Value::from_vec(properties_definition),
                    ))
                    .await?;
                    log::info!(
                        "Properties field: User #{} changed definition of {}",
                        records.env().uid(),
                        container
                    );
                }
            }
        }
    }
    let value = Value::from_vec(items);
    base_write(field, records, &value).await
}

/// The base `Field.write` (fields.py:1687) — unit orm-fields-1 / orm-records.
async fn base_write(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    let _ = (field, records, value);
    todo!("TODO(port): fields.py:1687 Field.write base (units orm-fields-1/orm-records)")
}

/// `Properties._compute(records)` (fields_properties.py:337): add the default
/// properties value when the container is changed.
pub async fn compute(field: &FieldDef, records: &Records) -> OdooResult<()> {
    for record in records.sudo(true).iter() {
        let name = field.name.clone();
        let definition_record = definition_record(field).unwrap_or_default().to_string();
        let values = vals! {
            "name": record.get(&name).await?,
            "definition_record": record.get(&definition_record).await?,
        };
        // Python: record[self.name] = self._add_default_values(...)
        let defaults = add_default_values(field, record.env(), &values).await?;
        record.set(&name, Value::from_vec(defaults)).await?;
    }
    Ok(())
}

/// `Properties._add_default_values(env, values)` (fields_properties.py:345):
/// read the properties definition to add default values.
pub async fn add_default_values(field: &FieldDef, env: &Environment, values: &Object) -> OdooResult<Vec<Value>> {
    let mut properties_values = values.get(&field.name).cloned().unwrap_or_else(|| v!({}));
    if let Some(object) = properties_values.as_object() {
        properties_values = Value::Object(object.clone());
    }

    let Some(definition_record) = definition_record(field) else {
        return Err(OdooError::internal(format!("{} has no definition", field.display_name())));
    };
    let container_value = values.get(definition_record).cloned().unwrap_or(null);
    if !container_value.is_truthy() {
        // container is not given in the value, can not find properties definition
        return Ok(Vec::new());
    }

    let Some(definition_record_field) = definition_record_field(field) else {
        return Err(OdooError::internal(format!("{} has no definition", field.display_name())));
    };
    // retrieve the container record: an id, or the record itself
    let container = match container_value.as_i64() {
        Some(container_id) => {
            let current_model = env.model(&field.model_name);
            let definition_field = current_model.class().get_field(definition_record)?;
            let container_model_name = definition_field.comodel().unwrap_or_default().to_string();
            env.model(&container_model_name).sudo(true).browse(vec![Id::Db(container_id)])
        }
        None if matches!(container_value, Value::Object(_)) && NewId::from_value(&container_value).is_some() => {
            // a new container record (the Python isinstance check accepts
            // BaseModel values; the port receives its id)
            let current_model = env.model(&field.model_name);
            let definition_field = current_model.class().get_field(definition_record)?;
            let container_model_name = definition_field.comodel().unwrap_or_default().to_string();
            env.model(&container_model_name).sudo(true).browse(vec![Id::from_value(&container_value)?])
        }
        _ => {
            return Err(OdooError::internal(format!(
                "Wrong container value {}",
                container_value.py_repr()
            )))
        }
    };

    let properties_definition = container.get(definition_record_field).await?;
    let has_changed_definition = matches!(properties_values, Value::Array(_))
        && properties_values.as_slice().unwrap_or_default().iter().any(|d| d.get("definition_changed").is_some_and(Value::is_truthy));
    if !properties_definition.is_truthy() && !has_changed_definition {
        // If a parent is set without properties, we might want to change its
        // definition when we create the new record. But if we just set the
        // value without changing the definition, in that case we can just
        // ignored the passed values
        return Ok(Vec::new());
    }

    let mut properties_list_values = match properties_values {
        Value::Array(items) => {
            let mut items = items;
            remove_display_name(&mut items, "value");
            items
        }
        Value::Object(object) => {
            let definition = properties_definition.as_slice().unwrap_or_default().to_vec();
            dict_to_list(&object, &definition)?
        }
        _ => {
            return Err(OdooError::internal(
                "assert isinstance(properties_values, (list, dict))",
            ))
        }
    };
    for properties_value in &mut properties_list_values {
        // Python: `if properties_value.get('value') is None` — a missing key
        // or an explicit None
        if properties_value.get("value").map(Value::is_null).unwrap_or(true) {
            let property_name = properties_value.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let context_key = format!("default_{}.{}", field.name, property_name);
            let default = match env.context().get(&context_key) {
                Some(default) => default.clone(),
                None => properties_value.get("default").cloned().unwrap_or(null),
            };
            if default.is_truthy() {
                if let Some(object) = properties_value.as_object_mut() {
                    object.insert("value".to_string(), default);
                }
            }
        }
    }
    Ok(properties_list_values)
}

/// `Properties.generate_property_name()` (fields_properties.py:483): keep only
/// the first 64 bits of a uuid4.
pub fn generate_property_name() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
}

/// `Properties._add_missing_names(values_list)` (fields_properties.py:489):
/// generate new properties name if needed.
pub fn add_missing_names(values_list: &mut [Value]) {
    for definition in values_list.iter_mut() {
        let Some(object) = definition.as_object_mut() else { continue };
        let changed = object.get("definition_changed").is_some_and(Value::is_truthy);
        let has_name = object.get("name").is_some_and(Value::is_truthy);
        if changed && !has_name {
            object.insert("name".to_string(), Value::from(generate_property_name()));
        }
    }
}

/// `Properties._remove_display_name(values_list, value_key='value')`
/// (fields_properties.py:450): remove the display name received by the web
/// client for the relational properties.
///
/// - many2one: (35, 'Bob') -> 35
/// - many2many: [(35, 'Bob'), (36, 'Alice')] -> [35, 36]
pub fn remove_display_name(values_list: &mut [Value], value_key: &str) {
    for property_definition in values_list.iter_mut() {
        let Some(object) = property_definition.as_object_mut() else { continue };
        if !object.get("name").is_some_and(Value::is_truthy) {
            continue;
        }
        let Some(property_value) = object.get(value_key).cloned() else { continue };
        if !property_value.is_truthy() {
            continue;
        }
        let property_type = object.get("type").and_then(Value::as_str).unwrap_or_default().to_string();

        if property_type == "many2one" && has_list_types(&property_value, &[|v: &Value| matches!(v, Value::Int(_)), |v: &Value| matches!(v, Value::Str(_) | Value::Null)]) {
            // (35, 'Bob') -> 35
            object.insert(value_key.to_string(), property_value.idx(0).cloned().unwrap_or(null));
        } else if property_type == "many2many" {
            if is_list_of(&property_value, |v: &Value| matches!(v, Value::Array(_) | Value::Tuple(_))) {
                // [(35, 'Admin'), (36, 'Demo')] -> [35, 36]
                let ids: Vec<Value> = property_value
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|item| item.idx(0).cloned())
                    .collect();
                object.insert(value_key.to_string(), Value::from_vec(ids));
            }
        }
    }
}

/// `Properties._add_display_name(values_list, env, value_keys)` (fields_properties.py:411):
/// add the "display_name" for each many2one / many2many properties.
pub async fn add_display_name(values_list: &mut [Value], env: &Environment, value_keys: &[&str]) -> OdooResult<()> {
    for property_definition in values_list.iter_mut() {
        let Some(object) = property_definition.as_object_mut() else { continue };
        let property_type = object.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        let property_model = object.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
        if property_model.is_empty() {
            continue;
        }

        for value_key in value_keys {
            let property_value = object.get(*value_key).cloned();

            if property_type == "many2one" && property_value.as_ref().is_some_and(Value::is_truthy) {
                let Some(property_id) = property_value.as_ref().and_then(Value::as_i64) else { continue };
                let display_name = env.model(&property_model).browse(vec![Id::Db(property_id)]).get("display_name").await;
                match display_name {
                    Ok(display_name) => {
                        object.insert(value_key.to_string(), Value::Tuple(vec![Value::Int(property_id), display_name]));
                    }
                    Err(err) if err.exception_type() == "AccessError" => {
                        // protect from access error message, show an empty name
                        object.insert(value_key.to_string(), Value::Tuple(vec![Value::Int(property_id), null]));
                    }
                    Err(err) if err.exception_type() == "MissingError" => {
                        object.insert(value_key.to_string(), Value::Bool(false));
                    }
                    Err(err) => return Err(err),
                }
            } else if property_type == "many2many"
                && property_value.as_ref().is_some_and(Value::is_truthy)
                && is_list_of(property_value.as_ref().unwrap(), Value::is_number)
            {
                let mut pairs = Vec::new();
                let ids: Vec<i64> = property_value
                    .as_ref()
                    .and_then(Value::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_i64)
                    .collect();
                for record in env.model(&property_model).browse(ids).iter() {
                    let record_id = record.id()?.as_i64().unwrap_or_default();
                    match record.get("display_name").await {
                        Ok(display_name) => pairs.push(Value::Tuple(vec![Value::Int(record_id), display_name])),
                        Err(err) if err.exception_type() == "AccessError" => {
                            pairs.push(Value::Tuple(vec![Value::Int(record_id), null]))
                        }
                        Err(err) if err.exception_type() == "MissingError" => continue,
                        Err(err) => return Err(err),
                    }
                }
                object.insert(value_key.to_string(), Value::from_vec(pairs));
            }
        }
    }
    Ok(())
}

/// `Properties._parse_json_types(values_list, env, res_ids_per_model)`
/// (fields_properties.py:501): parse the value stored in the JSON — check for
/// records existence, removed selection options, ...
pub fn parse_json_types(values_list: &mut [Value], env: &Environment, res_ids_per_model: &IndexMap<String, HashSet<i64>>) -> OdooResult<()> {
    for property_definition in values_list.iter_mut() {
        let Some(object) = property_definition.as_object_mut() else { continue };
        let property_value = object.get("value").cloned();
        let property_type = object.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        let res_model = object.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();

        if !ALLOWED_TYPES.contains(&property_type.as_str()) {
            return Err(OdooError::internal(format!(
                "Wrong property type {}",
                Value::from(property_type.as_str()).py_repr()
            )));
        }

        let Some(property_value) = property_value else { continue };
        if property_value.is_null() {
            continue;
        }

        let property_value = match property_type.as_str() {
            "boolean" => {
                // E.G. convert zero to False
                Value::Bool(property_value.is_truthy())
            }
            "char" | "text" if property_value.is_truthy() && !matches!(property_value, Value::Str(_)) => Value::Bool(false),
            "selection" if property_value.is_truthy() => {
                // check if the selection option still exists
                let options: Vec<String> = object
                    .get("selection")
                    .and_then(Value::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|option| option.idx(0).and_then(Value::as_str).map(str::to_string))
                    .collect();
                let value = property_value.as_str().map(str::to_string);
                match value {
                    Some(value) if options.contains(&value) => Value::from(value.as_str()),
                    // maybe the option has been removed on the container
                    _ => Value::Bool(false),
                }
            }
            "tags" if property_value.is_truthy() => {
                // remove all tags that are not defined on the container
                let all_tags: Vec<String> = object
                    .get("tags")
                    .and_then(Value::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|tag| tag.idx(0).and_then(Value::as_str).map(str::to_string))
                    .collect();
                let kept: Vec<Value> = property_value
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter(|tag| tag.as_str().map(|tag| all_tags.iter().any(|candidate| candidate == tag)).unwrap_or(false))
                    .cloned()
                    .collect();
                Value::from_vec(kept)
            }
            "many2one" => {
                let valid = property_value
                    .as_i64()
                    .and_then(|id| res_ids_per_model.get(&res_model).map(|ids| ids.contains(&id)))
                    .unwrap_or(false)
                    && env.contains_model(&res_model);
                if valid {
                    property_value.clone()
                } else {
                    Value::Bool(false)
                }
            }
            "many2many" => {
                if !is_list_of(&property_value, Value::is_number) {
                    Value::Array(Vec::new())
                } else {
                    let items = property_value.as_slice().unwrap_or_default();
                    let mut seen = HashSet::new();
                    // remove duplicated value and preserve order
                    let mut ids: Vec<i64> = Vec::new();
                    for id in items.iter().filter_map(Value::as_i64) {
                        if seen.insert(id) {
                            ids.push(id);
                        }
                    }
                    let model_ids = res_ids_per_model.get(&res_model);
                    if env.contains_model(&res_model) {
                        let kept = ids
                            .into_iter()
                            .filter(|id| model_ids.map(|ids| ids.contains(id)).unwrap_or(false))
                            .map(Value::Int)
                            .collect::<Vec<_>>();
                        Value::from_vec(kept)
                    } else {
                        Value::Array(Vec::new())
                    }
                }
            }
            "html" => {
                // field name should end with `_html` to be legit and
                // sanitized, otherwise do not trust the value and force False
                let legit = object.get("name").and_then(Value::as_str).map(|name| name.ends_with("_html")).unwrap_or(false);
                if legit {
                    property_value.clone()
                } else {
                    Value::Bool(false)
                }
            }
            _ => property_value.clone(),
        };
        object.insert("value".to_string(), property_value);
    }
    Ok(())
}

/// `Properties._list_to_dict(values_list)` (fields_properties.py:567): convert
/// a list of properties with definition into a dict `{name: value}`.
pub fn list_to_dict(values_list: &[Value]) -> OdooResult<Object> {
    if !is_list_of(&Value::from_vec(values_list.to_vec()), |v: &Value| v.as_object().is_some()) {
        return Err(OdooError::internal(format!(
            "Wrong properties value {}",
            Value::from_vec(values_list.to_vec()).py_repr()
        )));
    }
    let mut values_list = values_list.to_vec();
    add_missing_names(&mut values_list);

    let mut dict_value = Object::new();
    for property_definition in &values_list {
        let Some(object) = property_definition.as_object() else { continue };
        let property_value = object.get("value").cloned();
        let property_type = object.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        let property_model = object.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
        let Some(property_value) = property_value else {
            // Do not store None key
            continue;
        };
        if property_value.is_null() {
            continue;
        }

        // Python: `if property_type not in ('integer', 'float') or
        // property_value != 0: property_value = property_value or False` —
        // a zero of an integer/float property is kept
        let is_zero = matches!(&property_value, Value::Int(0)) || matches!(&property_value, Value::Float(x) if *x == 0.0);
        let property_value = if (property_type != "integer" && property_type != "float") || !is_zero {
            if property_value.is_truthy() {
                property_value
            } else {
                Value::Bool(false)
            }
        } else {
            property_value
        };
        if (property_type == "many2one" || property_type == "many2many") && !property_model.is_empty() && property_value.is_truthy() {
            // check that value are correct before storing them in database
            if property_type == "many2many" && !is_list_of(&property_value, Value::is_number) {
                return Err(OdooError::internal(format!("Wrong many2many value {}", property_value.py_repr())));
            }
            if property_type == "many2one" && property_value.as_i64().is_none() {
                return Err(OdooError::internal(format!("Wrong many2one value {}", property_value.py_repr())));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("properties definition has no name"))?
            .to_string();
        dict_value.insert(name, property_value);
    }
    Ok(dict_value)
}

/// `Properties._dict_to_list(values_dict, properties_definition)` (fields_properties.py:627):
/// convert a dict of `{property: value}` into a list of property definition
/// with values.
pub fn dict_to_list(values_dict: &Object, properties_definition: &[Value]) -> OdooResult<Vec<Value>> {
    if !is_list_of(&Value::from_vec(properties_definition.to_vec()), |v: &Value| v.as_object().is_some()) {
        return Err(OdooError::internal(format!(
            "Wrong properties value {}",
            Value::from_vec(properties_definition.to_vec()).py_repr()
        )));
    }
    // values_list = copy.deepcopy(properties_definition)
    let mut values_list = properties_definition.to_vec();
    for property_definition in &mut values_list {
        let Some(object) = property_definition.as_object_mut() else { continue };
        let name = object.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        if let Some(value) = values_dict.get(&name) {
            object.insert("value".to_string(), value.clone());
        } else {
            object.shift_remove("value");
        }
    }
    Ok(values_list)
}

/// `Properties.property_to_sql_raw(field_sql, property_name)` (fields_properties.py:682).
pub fn property_to_sql_raw(field_sql: &SQL, property_name: &str) -> OdooResult<SQL> {
    check_property_field_value_name(property_name)?;
    SQL::format("(%s -> %s)", [SqlArg::Sql(field_sql.clone()), SqlArg::Value(Value::from(property_name))])
}

/// `Properties.property_to_sql(field_sql, property_name)` (fields_properties.py:686).
///
/// NOTE: This function misbehaves for groupby so that the query rowcount is
/// duplicated when accessing multi-valued properties (like tags).
pub async fn property_to_sql(field: &FieldDef, field_sql: &crate::query::FieldSQL, property_name: &str) -> OdooResult<SQL> {
    let sql_property = property_to_sql_raw(&field_sql.sql(), property_name)?;
    let fname = field.name.clone();
    let table = field_sql.table();
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot generate SQL for {} without a model", field.display_name()))
    })?;
    let definition = ret_value(
        model
            .call("get_property_definition", &[Value::from(format!("{fname}.{property_name}"))], &Object::new())
            .await?,
        "get_property_definition",
    )?;
    let property_type = definition.get("type").and_then(Value::as_str).unwrap_or_default().to_string();

    // JOIN on the JSON array
    if property_type == "tags" || property_type == "many2many" {
        let property_alias = table.make_alias(&format!("{fname}_{property_name}"));
        let sql_property = SQL::format(
            "CASE WHEN jsonb_typeof(%s) = 'array' THEN %s ELSE '[]'::jsonb END",
            [SqlArg::Sql(sql_property.clone()), SqlArg::Sql(sql_property.clone())],
        )?;
        let condition = if property_type == "tags" {
            // ignore invalid tags; `->>0`: convert "JSON string" into string
            let tags: Vec<Value> = definition
                .get("tags")
                .and_then(Value::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|tag| tag.idx(0).cloned())
                .collect();
            SQL::format(
                "%s->>0 = ANY(%s::text[])",
                [
                    SqlArg::Sql(SQL::identifier(property_alias.alias())?),
                    SqlArg::Value(Value::from_vec(tags)),
                ],
            )?
        } else {
            let comodel_name = definition.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
            let comodel = model.env().registry().get(&comodel_name);
            if comodel.map(|class| class.is_transient() || class.is_abstract()).unwrap_or(true) {
                return Err(OdooError::user(format!(
                    "You cannot use \u{201c}{}\u{201d} because the linked \u{201c}{}\u{201d} model doesn't exist or is invalid",
                    definition.get("string").and_then(Value::as_str).unwrap_or(property_name),
                    definition.get("comodel").and_then(Value::as_str).unwrap_or_default(),
                )));
            }
            // check the existences of the many2many
            let comodel_table = comodel.unwrap().table();
            SQL::format(
                "%s::int IN (SELECT id FROM %s)",
                [
                    SqlArg::Sql(SQL::identifier(property_alias.alias())?),
                    SqlArg::Sql(SQL::identifier(&comodel_table)?),
                ],
            )?
        };
        table.query().add_join(
            "LEFT JOIN",
            property_alias.alias().to_string(),
            Some(TableOrName::Sql(SQL::format(
                "jsonb_array_elements(%s)",
                [SqlArg::Sql(sql_property)],
            )?)),
            condition,
        )?;
        return Ok(SQL::identifier(property_alias.alias())?);
    } else if property_type == "selection" {
        let options: Vec<Value> = definition
            .get("selection")
            .and_then(Value::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|option| option.idx(0).cloned())
            .collect();

        // check the existence of the option
        let property_alias = table.make_alias(&format!("{fname}_{property_name}"));
        let alias_sql = SQL::identifier(property_alias.alias())?;
        table.query().add_join(
            "LEFT JOIN",
            property_alias.alias().to_string(),
            Some(TableOrName::Sql(SQL::format(
                "(SELECT unnest(%s::text[]) %s)",
                [SqlArg::Value(Value::from_vec(options)), SqlArg::Sql(alias_sql.clone())],
            )?)),
            SQL::format("%s->>0 = %s", [SqlArg::Sql(sql_property), SqlArg::Sql(alias_sql.clone())])?,
        )?;
        return Ok(alias_sql);
    } else if property_type == "many2one" {
        let comodel_name = definition.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
        let comodel = model.env().registry().get(&comodel_name);
        if comodel.map(|class| class.is_transient() || class.is_abstract()).unwrap_or(true) {
            return Err(OdooError::user(format!(
                "You cannot use \u{201c}{}\u{201d} because the linked \u{201c}{}\u{201d} model doesn't exist or is invalid",
                definition.get("string").and_then(Value::as_str).unwrap_or(property_name),
                definition.get("comodel").and_then(Value::as_str).unwrap_or_default(),
            )));
        }
        // Python: Query(comodel).subselect() — the comodel query is built by
        // unit orm-search
        todo!("TODO(port): fields_properties.py:768 uses Query(comodel).subselect() (unit orm-search)");
    } else if property_type == "date" || property_type == "datetime" {
        // Python: SQLWithProperty(..., property_func=lambda self, name:
        // BaseDate._generic_property_to_sql(kind, self, name, model)) —
        // fields_temporal, unit orm-fields-1
        todo!("TODO(port): fields_properties.py:772 uses BaseDate._generic_property_to_sql (unit orm-fields-1)");
    } else if property_type == "html" {
        return Err(OdooError::user("Grouping by HTML properties is not supported."));
    }

    // if the key is not present in the dict, fallback to false instead of none
    SQL::format("COALESCE(%s, 'false')", [SqlArg::Sql(sql_property)])
}

/// `Properties.condition_to_sql(table, field_expr, operator, value)` (fields_properties.py:799).
pub async fn condition_to_sql(
    field: &FieldDef,
    table: &crate::query::TableSQL,
    field_expr: &str,
    operator: &str,
    value: &crate::domains::CondValue,
) -> OdooResult<SQL> {
    let Some((fname, Some(property_name))) = crate::utils::parse_field_expr(field_expr) else {
        return Err(OdooError::internal(format!("Missing property name for {}", field.display_name())));
    };
    let raw_sql_field = table.get(&fname)?;
    let sql_left = property_to_sql_raw(&raw_sql_field, &property_name)?;

    if matches!(operator, "in" | "not in") {
        let mut items = value.as_value_list();
        let mut operator = operator.to_string();
        let mut check_null_op_false: Option<&str> = None;
        if items.len() == 1 && items.iter().any(|item| matches!(item, Value::Bool(true))) {
            // inverse the condition
            check_null_op_false = if operator == "in" { Some("!=") } else { Some("=") };
            items = Vec::new();
            operator = if operator == "not in" { "in".to_string() } else { "not in".to_string() };
        } else if items.iter().any(|item| matches!(item, Value::Bool(false) | Value::Null)) {
            check_null_op_false = if operator == "in" { Some("=") } else { Some("!=") };
            items.retain(|item| item.is_truthy());
        }

        let mut sqls: Vec<SQL> = Vec::new();
        if let Some(check_null_op_false) = check_null_op_false {
            let sql_operator = crate::utils::SQL_OPERATORS
                .get(check_null_op_false)
                .ok_or_else(|| OdooError::internal(format!("Invalid operator {check_null_op_false:?}")))?;
            sqls.push(SQL::format(
                "%s%s'%s'",
                [
                    SqlArg::Sql(sql_left.clone()),
                    SqlArg::Sql(sql_operator.clone()),
                    SqlArg::Value(Value::Bool(false)),
                ],
            )?);
            if check_null_op_false == "=" {
                // check null value too
                sqls.push(SQL::format("%s IS NULL", [SqlArg::Sql(raw_sql_field.clone())])?);
                sqls.push(SQL::format(
                    "NOT (%s ? %s)",
                    [SqlArg::Sql(raw_sql_field.clone()), SqlArg::Value(Value::from(property_name.as_str()))],
                )?);
            }
        }
        // left can be an array or a single value! Even if we use the '='
        // operator, we must check the list subset. There is an unsupported
        // edge-case where left is a list and we have multiple values.
        if items.len() == 1 {
            // check single value equality
            let sql_operator = if operator == "in" { "=" } else { "!=" };
            let sql_operator = crate::utils::SQL_OPERATORS
                .get(sql_operator)
                .ok_or_else(|| OdooError::internal(format!("Invalid operator {sql_operator:?}")))?;
            let sql_right = SQL::format("%s", [SqlArg::Value(json_value(&items[0])?)])?;
            sqls.push(SQL::format("%s%s%s", [SqlArg::Sql(sql_left.clone()), SqlArg::Sql(sql_operator.clone()), SqlArg::Sql(sql_right)])?);
        }
        if !items.is_empty() {
            let sql_not = if operator == "not in" { SQL::new("NOT ")? } else { SQL::new("")? };
            // hackish operator to search values
            let sql_operator = if items.len() > 1 {
                // left <@ value_list -- single left value in value_list
                // (here we suppose left is a single value)
                SQL::new(" <@ ")?
            } else {
                // left @> value -- value_list in left
                SQL::new(" @> ")?
            };
            let sql_right = SQL::format("%s", [SqlArg::Value(json_value(&Value::from_vec(items))?)])?;
            sqls.push(SQL::format(
                "%s%s%s%s",
                [SqlArg::Sql(sql_not), SqlArg::Sql(sql_left.clone()), SqlArg::Sql(sql_operator), SqlArg::Sql(sql_right)],
            )?);
        }
        if sqls.is_empty() {
            return Err(OdooError::internal("No SQL generated for property"));
        }
        if sqls.len() == 1 {
            return Ok(sqls.swap_remove(0));
        }
        let combine_sql = if operator == "in" { SQL::new(" OR ")? } else { SQL::new(" AND ")? };
        let combined = combine_sql.join(sqls.into_iter().map(SqlArg::Sql))?;
        return SQL::format("(%s)", [SqlArg::Sql(combined)]);
    }

    // unaccent is the identity when the database does not have the extension
    let mut value_str: Option<String> = None;
    let mut use_unaccent = false;
    if operator.ends_with("like") {
        if operator.ends_with("ilike") {
            use_unaccent = table
                .model()
                .map(|model| model.env().registry().has_unaccent)
                .unwrap_or(false);
        }
        if operator.contains('=') {
            value_str = Some(match value.as_value() {
                Some(value) => value.to_string(),
                None => String::new(),
            });
        } else {
            value_str = Some(format!("%{}%", value.as_value().map(Value::to_string).unwrap_or_default()));
        }
    }
    let sql_operator = crate::utils::SQL_OPERATORS
        .get(operator)
        .ok_or_else(|| OdooError::internal(format!("Invalid operator {operator:?} for Properties")))?
        .clone();

    if let Some(value_str) = value_str {
        // a string value: compare the JSON text form
        let sql_left_text = SQL::format(
            "(%s ->> %s)",
            [SqlArg::Sql(raw_sql_field.clone()), SqlArg::Value(Value::from(property_name.as_str()))],
        )?; // JSONified value
        let sql_right = SQL::format("%s", [SqlArg::Value(Value::from(value_str))])?;
        let mut sql = SQL::format(
            "%s%s%s",
            [
                SqlArg::Sql(unaccent(use_unaccent, sql_left_text.clone())?),
                SqlArg::Sql(sql_operator),
                SqlArg::Sql(unaccent(use_unaccent, sql_right)?),
            ],
        )?;
        if crate::domains::NEGATIVE_CONDITION_OPERATORS.contains_key(operator) {
            sql = SQL::format("(%s OR %s IS NULL)", [SqlArg::Sql(sql), SqlArg::Sql(sql_left_text)])?;
        }
        return Ok(sql);
    }

    let sql_right = SQL::format("%s", [SqlArg::Value(json_value(value.as_value().unwrap_or(&null))?)])?;
    SQL::format(
        "%s%s%s",
        [
            SqlArg::Sql(unaccent(use_unaccent, sql_left.clone())?),
            SqlArg::Sql(sql_operator),
            SqlArg::Sql(unaccent(use_unaccent, sql_right)?),
        ],
    )
}

/// `registry.unaccent(x)` for a SQL operand.
fn unaccent(with_unaccent: bool, sql: SQL) -> OdooResult<SQL> {
    if with_unaccent {
        SQL::format("unaccent(%s)", [SqlArg::Sql(sql)])
    } else {
        Ok(sql)
    }
}

/// Python `json.dumps(value)` of a condition value.
fn json_value(value: &Value) -> OdooResult<Value> {
    Ok(Value::from(json_dumps(value)?))
}

/// The `Ret` of a call that must return a value.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

// ---------------------------------------------------------------------------
// SQLWithProperty (fields_properties.py:896)
// ---------------------------------------------------------------------------

/// `SQLWithProperty`: an SQL object with a property accessor — `[name]` is
/// resolved through `property_func(self, name)`.
#[derive(Clone)]
pub struct SQLWithProperty {
    /// The wrapped SQL (`LiteralSQL`).
    pub sql: SQL,
    /// `self._property`.
    property_func: Arc<dyn Fn(&SQL, &str) -> OdooResult<SQL> + Send + Sync>,
}

impl SQLWithProperty {
    /// `SQLWithProperty(code, *args, property_func=...)`.
    pub fn new(sql: SQL, property_func: Arc<dyn Fn(&SQL, &str) -> OdooResult<SQL> + Send + Sync>) -> SQLWithProperty {
        SQLWithProperty { sql, property_func }
    }

    /// `__getitem__(name)`.
    pub fn get(&self, name: &str) -> OdooResult<SQL> {
        (self.property_func)(&self.sql, name)
    }

    /// The wrapped SQL expression.
    pub fn sql(&self) -> SQL {
        self.sql.clone()
    }
}

// ---------------------------------------------------------------------------
// Property (fields_properties.py:907)
// ---------------------------------------------------------------------------

/// Represent a collection of properties of a record.
///
/// An object that implements the value of a [`Properties`](self) field in the
/// "record" format, i.e., the result of evaluating an expression like
/// `record.property_field`. The value behaves as a `dict`, and individual
/// properties are returned in their expected type, according to ORM
/// conventions. For instance, the value of a many2one property is returned as
/// a recordset:
///
/// ```text
/// # attributes is a properties field, and 'partner_id' is a many2one property;
/// # partner is thus a recordset
/// partner = record.attributes['partner_id']
/// partner.name
/// ```
///
/// When the accessed key does not exist, i.e., there is no corresponding
/// property definition for that record, the access raises a `KeyError` (the
/// port returns a `CacheMiss` error, its `KeyError` stand-in).
pub struct Property {
    /// `self._values`.
    values: Object,
    /// `self.record`.
    pub record: Records,
    /// `self.field`.
    pub field: FieldDef,
}

impl Property {
    /// `Property(values, field, record)`.
    pub fn new(values: Object, field: FieldDef, record: Records) -> Property {
        Property { values, record, field }
    }

    /// `self._values`.
    pub fn values(&self) -> &Object {
        &self.values
    }

    /// `len(self)`.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Whether the collection is empty.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// `self == other` (`__eq__`): the values dicts compare equal.
    pub fn py_eq_values(&self, other: &Object) -> bool {
        let mine = Value::Object(self.values.clone());
        let theirs = Value::Object(other.clone());
        mine.py_eq(&theirs)
    }

    /// `__iter__`: the keys of the values (Python yields only the keys that
    /// resolve to a property definition; the port keeps the raw keys — see
    /// the status file).
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.values.keys()
    }

    /// `__getitem__(property_name)`: will make the verification.
    ///
    /// Deviation: a many2one / many2many property returns the *ids* of the
    /// comodel records instead of a recordset (a `Records` cannot travel in a
    /// `Value`, contract §13).
    pub async fn get(&self, property_name: &str) -> OdooResult<Value> {
        if self.record.is_empty() {
            return Ok(Value::Bool(false));
        }

        let values = properties_convert_to_read(&self.field, &Value::Object(self.values.clone()), &self.record, false).await?;
        let prop = values
            .as_slice()
            .unwrap_or_default()
            .iter()
            .find(|prop| prop.get("name").and_then(Value::as_str) == Some(property_name));
        let Some(prop) = prop else {
            return Err(OdooError::cache_miss(property_name));
        };

        let prop_type = prop.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        let comodel = prop.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
        let value = prop.get("value").cloned().unwrap_or(null);

        if (prop_type == "many2one" || prop_type == "many2many") && !comodel.is_empty() {
            // Python: record.env[comodel].browse(value) — the port returns
            // the ids
            return Ok(value);
        }

        if prop_type == "selection" && value.is_truthy() {
            let option = prop
                .get("selection")
                .and_then(Value::as_slice)
                .unwrap_or_default()
                .iter()
                .find(|option| option.idx(0).map(|key| value.py_eq(key)).unwrap_or(false));
            let Some(option) = option else {
                return Ok(Value::Bool(false));
            };
            let use_label = self.record.env().context().get("property_selection_get_label").is_some_and(Value::is_truthy);
            return Ok(if use_label {
                option.idx(1).cloned().unwrap_or(Value::Bool(false))
            } else {
                option.idx(0).cloned().unwrap_or(Value::Bool(false))
            });
        }

        if prop_type == "tags" && value.is_truthy() {
            // ', '.join(tag[1] for tag in tags if tag[0] in value)
            let value_items = value.as_slice().unwrap_or_default().to_vec();
            let labels: Vec<String> = prop
                .get("tags")
                .and_then(Value::as_slice)
                .unwrap_or_default()
                .iter()
                .filter(|tag| tag.idx(0).map(|key| value_items.iter().any(|item| item.py_eq(key))).unwrap_or(false))
                .filter_map(|tag| tag.idx(1).and_then(Value::as_str).map(str::to_string))
                .collect();
            return Ok(Value::from(labels.join(", ")));
        }

        Ok(if value.is_truthy() { value } else { Value::Bool(false) })
    }
}

// ---------------------------------------------------------------------------
// PropertiesDefinition (fields_properties.py:977)
// ---------------------------------------------------------------------------

/// `PropertiesDefinition.set_properties_visibility(definition, property_names, hidden)`
/// (fields_properties.py:1010): set visibility of properties in the
/// definition.
pub fn set_properties_visibility(definition: &[Value], property_names: &Value, hidden: bool) -> Vec<Value> {
    if definition.is_empty() {
        return definition.to_vec();
    }
    let property_names_set: HashSet<String> = match property_names {
        Value::Str(name) => [name.clone()].into_iter().collect(),
        Value::Array(items) | Value::Tuple(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => HashSet::new(),
    };
    let mut new_def: Vec<Value> = Vec::new();
    let mut current_sep: Option<Object> = None;
    let mut current_group: Vec<Value> = Vec::new();

    // flush_group(): append the separator (hidden when every property of the
    // group is hidden) then the group
    macro_rules! flush_group {
        () => {
            if let Some(sep) = current_sep.take() {
                let mut sep_copy = sep.clone();
                let all_hidden = !current_group.is_empty()
                    && current_group
                        .iter()
                        .all(|prop| prop.get("hidden").is_some_and(Value::is_truthy));
                sep_copy.insert("hidden".to_string(), Value::Bool(all_hidden));
                new_def.push(Value::Object(sep_copy));
            }
            new_def.extend(current_group.drain(..));
        };
    }

    for prop in definition {
        if prop.get("type").and_then(Value::as_str) == Some("separator") {
            flush_group!();
            current_sep = prop.as_object().cloned();
            current_group = Vec::new();
        } else {
            let mut prop_copy = prop.as_object().cloned().unwrap_or_default();
            let in_names = prop_copy
                .get("name")
                .and_then(Value::as_str)
                .map(|name| property_names_set.contains(name))
                .unwrap_or(false);
            if in_names {
                if hidden {
                    prop_copy.insert("hidden".to_string(), Value::Bool(true));
                } else {
                    prop_copy.shift_remove("hidden");
                }
            }
            current_group.push(Value::Object(prop_copy));
        }
    }
    flush_group!();
    new_def
}

/// `PropertiesDefinition.convert_to_column` (fields_properties.py:1051):
/// convert the value before inserting it in database.
pub async fn definition_convert_to_column(field: &FieldDef, value: &Value, record: &Records, validate: bool) -> OdooResult<Value> {
    if field.ty != FieldType::PropertiesDefinition {
        return Err(OdooError::internal(format!("{} is not a properties definition field", field.display_name())));
    }
    let _ = record;
    if !value.is_truthy() {
        return Ok(null);
    }
    let value = match value {
        Value::Str(text) => json_loads(text)?,
        _ => value.clone(),
    };
    if value.as_slice().is_none() {
        return Err(OdooError::internal(format!(
            "Wrong properties definition type {:?}",
            value.type_name()
        )));
    }
    let mut items = value.as_slice().unwrap_or_default().to_vec();
    if validate {
        remove_display_name(&mut items, "default");
        validate_properties_definition(field, &mut items, record.env())?;
    }
    // Python: record._convert_to_cache_properties_definition(value) — the
    // model method of models_create, unit orm-crud
    let _ = &mut items;
    todo!("TODO(port): fields_properties.py:1087 uses record._convert_to_cache_properties_definition (unit orm-crud)")
}

/// `PropertiesDefinition.convert_to_cache` (fields_properties.py:1089).
pub async fn definition_convert_to_cache(field: &FieldDef, value: &Value, records: &Records, validate: bool) -> OdooResult<Value> {
    if field.ty != FieldType::PropertiesDefinition {
        return Err(OdooError::internal(format!("{} is not a properties definition field", field.display_name())));
    }
    if !value.is_truthy() {
        return Ok(null);
    }
    let value = match value {
        // avoid accidental side effects from shared mutable data, and make
        // the value strict with respect to JSON (tuple -> list, etc)
        items @ (Value::Array(_) | Value::Tuple(_)) => json_loads(&json_dumps(&items.clone())?)?,
        Value::Str(text) => json_loads(text)?,
        _ => value.clone(),
    };
    if value.as_slice().is_none() {
        return Err(OdooError::internal(format!(
            "Wrong properties definition type {:?}",
            value.type_name()
        )));
    }
    let mut items = value.as_slice().unwrap_or_default().to_vec();
    if validate {
        remove_display_name(&mut items, "default");
        validate_properties_definition(field, &mut items, records.env())?;
    }
    // Python: records._convert_to_column_properties_definition(value) —
    // unit orm-crud
    let _ = items;
    todo!("TODO(port): fields_properties.py:1110 uses records._convert_to_column_properties_definition (unit orm-crud)")
}

/// `PropertiesDefinition.convert_to_record` (fields_properties.py:1112): the
/// cache format → record format (list of dicts).
pub async fn definition_convert_to_record(field: &FieldDef, value: &Value, record: &Records) -> OdooResult<Value> {
    if field.ty != FieldType::PropertiesDefinition {
        return Err(OdooError::internal(format!("{} is not a properties definition field", field.display_name())));
    }
    let Some(items) = value.as_slice() else {
        return Ok(Value::Array(Vec::new()));
    };
    if items.is_empty() {
        return Ok(Value::Array(Vec::new()));
    }

    // return a copy of the definition in cache where all property
    // definitions have been cleaned up
    let mut result = Vec::new();
    for property_definition in items {
        let Some(object) = property_definition.as_object() else { continue };
        if !REQUIRED_KEYS.iter().all(|key| object.get(*key).is_some_and(Value::is_truthy)) {
            // some required keys are missing, ignore this property definition
            continue;
        }
        // don't modify the value in cache
        let mut definition = object.clone();
        let type_ = definition.get("type").and_then(Value::as_str).unwrap_or_default().to_string();

        if type_ == "many2one" || type_ == "many2many" {
            // check if the model still exists in the environment, the module
            // of the model might have been uninstalled so the model might not
            // exist anymore
            let property_model = definition.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
            if !record.env().contains_model(&property_model) {
                definition.insert("comodel".to_string(), Value::Bool(false));
                definition.shift_remove("domain");
            } else if let Some(property_domain) = definition.get("domain").cloned() {
                // some fields in the domain might have been removed (e.g. if
                // the module has been uninstalled): check if the domain is
                // still valid
                let valid = match property_domain.as_str() {
                    Some(property_domain) => match odoo_tools::safe_eval::const_eval(property_domain) {
                        Ok(domain_value) => match crate::domains::Domain::new(&domain_value) {
                            Ok(dom) => {
                                let model = record.env().model(&property_model);
                                dom.validate(&model).await.is_ok()
                            }
                            Err(_) => false,
                        },
                        Err(_) => false,
                    },
                    None => false,
                };
                if !valid {
                    definition.shift_remove("domain");
                }
            }
        } else if type_ == "selection" || type_ == "tags" {
            // always set at least an empty array if there's no option
            let empty = v!([]);
            let current = definition.get(&type_).cloned().unwrap_or_else(|| empty.clone());
            definition.insert(type_.clone(), if current.is_truthy() { current } else { empty });
        }
        result.push(Value::Object(definition));
    }
    Ok(Value::from_vec(result))
}

/// `PropertiesDefinition.convert_to_read` (fields_properties.py:1157).
pub async fn definition_convert_to_read(field: &FieldDef, value: &Value, record: &Records, use_display_name: bool) -> OdooResult<Value> {
    if field.ty != FieldType::PropertiesDefinition {
        return Err(OdooError::internal(format!("{} is not a properties definition field", field.display_name())));
    }
    if !value.is_truthy() {
        return Ok(value.clone());
    }
    if use_display_name {
        let mut items = value.as_slice().unwrap_or_default().to_vec();
        add_display_name(&mut items, record.env(), &["default"]).await?;
        return Ok(Value::from_vec(items));
    }
    Ok(value.clone())
}

/// `PropertiesDefinition.convert_to_write` (fields_properties.py:1167).
pub fn definition_convert_to_write(field: &FieldDef, value: &Value) -> OdooResult<Value> {
    let _ = field;
    Ok(value.clone())
}

/// `PropertiesDefinition.convert_to_export` (fields_properties.py:1170): the
/// JSON the import reads back.
pub fn definition_convert_to_export(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let _ = (field, recs);
    if value.is_truthy() {
        Ok(Value::from(json_dumps(value)?))
    } else {
        Ok(Value::from(""))
    }
}

/// `PropertiesDefinition._validate_properties_definition(properties_definition, env)`
/// (fields_properties.py:1174): raise an error if the property definition is
/// not valid.
pub fn validate_properties_definition(field: &FieldDef, properties_definition: &mut [Value], env: &Environment) -> OdooResult<()> {
    // Python: allowed_keys = self.ALLOWED_KEYS +
    // env["base"]._additional_allowed_keys_properties_definition() — the call
    // is async in the port; the additional keys of the base addon are not
    // fetched here (see the status file)
    let _ = env;
    let allowed_keys: HashSet<&str> = ALLOWED_KEYS.iter().copied().collect();

    // Python: env["base"]._validate_properties_definition(properties_definition, self)
    // — a model method of the base addon (see the status file)

    let mut properties_names = HashSet::new();
    for property_definition in properties_definition {
        let Some(object) = property_definition.as_object() else { continue };
        let property_type = object.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        for (property_parameter, allowed_types) in PROPERTY_PARAMETERS_MAP {
            if !allowed_types.contains(&property_type.as_str()) && object.contains_key(*property_parameter) {
                return Err(OdooError::internal(format!(
                    "Invalid property parameter {:?}",
                    property_parameter
                )));
            }
        }

        let invalid_keys: Vec<String> = object
            .keys()
            .filter(|key| !allowed_keys.contains(key.as_str()))
            .cloned()
            .collect();
        if !invalid_keys.is_empty() {
            return Err(OdooError::internal(format!(
                "Some key are not allowed for a properties definition [{}].",
                invalid_keys.join(", ")
            )));
        }

        let missing_keys: Vec<&str> = REQUIRED_KEYS
            .iter()
            .copied()
            .filter(|key| !object.contains_key(*key))
            .collect();
        if !missing_keys.is_empty() {
            return Err(OdooError::internal(format!(
                "Some key are missing for a properties definition [{}].",
                missing_keys.join(", ")
            )));
        }

        let property_name = object.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        if property_name.is_empty() || properties_names.contains(&property_name) {
            return Err(OdooError::internal(format!(
                "The property name {} is not set or duplicated.",
                Value::from(property_name.as_str()).py_repr()
            )));
        }
        check_property_field_value_name(&property_name)?;
        properties_names.insert(property_name.clone());

        if property_type == "html" && !property_name.ends_with("_html") {
            return Err(OdooError::internal("HTML property name should end with `_html`."));
        }
        if property_type != "html" && property_name.ends_with("_html") {
            return Err(OdooError::internal("Only HTML properties can have the `_html` suffix."));
        }
        if !property_type.is_empty() && !ALLOWED_TYPES.contains(&property_type.as_str()) {
            return Err(OdooError::internal(format!(
                "Wrong property type {}.",
                Value::from(property_type.as_str()).py_repr()
            )));
        }

        let model = object.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string();
        if !model.is_empty() {
            let class = env.registry().get(&model);
            if class.map(|class| class.is_transient() || class.is_abstract()).unwrap_or(true) {
                return Err(OdooError::internal(format!(
                    "Invalid model name {}",
                    Value::from(model.as_str()).py_repr()
                )));
            }
        }

        let property_selection = object.get("selection").cloned();
        if let Some(property_selection) = property_selection.filter(Value::is_truthy) {
            let items = property_selection.as_slice().unwrap_or_default();
            if !is_list_of(&property_selection, |v: &Value| matches!(v, Value::Array(_) | Value::Tuple(_)))
                || !items.iter().all(|selection| selection.as_slice().is_some_and(|pair| pair.len() == 2))
            {
                return Err(OdooError::internal(format!("Wrong options {}", property_selection.py_repr())));
            }
            let all_options: Vec<String> = items
                .iter()
                .filter_map(|option| option.idx(0).and_then(Value::as_str).map(str::to_string))
                .collect();
            let mut seen = HashSet::new();
            let mut duplicated: Vec<String> = Vec::new();
            for option in &all_options {
                if !seen.insert(option.clone()) && !duplicated.contains(option) {
                    duplicated.push(option.clone());
                }
            }
            if all_options.len() != seen.len() {
                return Err(OdooError::internal(format!(
                    "Some options are duplicated: {}.",
                    duplicated.join(", ")
                )));
            }
        }

        let property_tags = object.get("tags").cloned();
        if let Some(property_tags) = property_tags.filter(Value::is_truthy) {
            let items = property_tags.as_slice().unwrap_or_default();
            if !is_list_of(&property_tags, |v: &Value| matches!(v, Value::Array(_) | Value::Tuple(_)))
                || !items.iter().all(|tag| {
                    tag.as_slice().is_some_and(|tag| tag.len() == 3 && tag.get(2).map(Value::is_number).unwrap_or(false))
                })
            {
                return Err(OdooError::internal(format!("Wrong tags definition {}", property_tags.py_repr())));
            }
            let all_tags: Vec<String> = items
                .iter()
                .filter_map(|tag| tag.idx(0).and_then(Value::as_str).map(str::to_string))
                .collect();
            let mut seen = HashSet::new();
            let mut duplicated: Vec<String> = Vec::new();
            for tag in &all_tags {
                if !seen.insert(tag.clone()) && !duplicated.contains(tag) {
                    duplicated.push(tag.clone());
                }
            }
            if all_tags.len() != seen.len() {
                return Err(OdooError::internal(format!(
                    "Some tags are duplicated: {}.",
                    duplicated.join(", ")
                )));
            }
        }

        // Python sanitizes the html default before the comodel check; the port
        // applies it at the end of the checks (the mutation is discarded when
        // an error was raised anyway)
        if property_type == "html" {
            if let Some(default) = object.get("default").filter(|default| default.is_truthy()) {
                let sanitized = sanitize_html_property(default)?;
                // property_definition['default'] = html_sanitize(default, **...)
                if let Some(object_mut) = property_definition.as_object_mut() {
                    object_mut.insert("default".to_string(), sanitized);
                }
            }
        }
    }
    let _ = field;
    Ok(())
}

#[cfg(test)]
#[path = "fields_properties/tests.rs"]
mod tests;
