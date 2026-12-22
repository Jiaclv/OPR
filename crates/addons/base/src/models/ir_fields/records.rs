//! `for_model` and the helpers the converters share: the boolean and
//! selection translations, the input timezone, `db_id_for` and the
//! `_referencing_subfield` / `_xmlid_to_record_id` pair, plus
//! `_get_import_field_path`.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo::sql_db::Savepoint;

use odoo_orm::prelude::*;

use odoo_tools::misc::collections::OrderedSet;
use odoo_tools::sql::{SQL, SqlArg};

use super::converters::{self, ConverterFn};
use super::errors::{format_import_error, percent_format, ConverterError, ConverterResult, ImportError};
use super::field_ref::FieldRef;
use super::REFERENCING_FIELDS;

#[cfg(test)]
use odoo_orm::registry::Registry;
#[cfg(test)]
use std::sync::Arc;

/// `name in self.env.context.get(key, [])`.
pub fn context_has(self_: &Records, key: &str, name: &str) -> bool {
    self_
        .env()
        .context()
        .get(key)
        .and_then(Value::as_slice)
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(name)))
}

/// The strings of a cached list value (`cr.cache`).
fn strings_of(value: &Value) -> OdooResult<Vec<String>> {
    let Some(items) = value.as_slice() else {
        return Err(OdooError::internal("cr.cache: expected a list of strings"));
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| OdooError::internal("cr.cache: expected a list of strings"))
        })
        .collect()
}

/// `self.env['res.lang'].get_installed()`: the installed languages as
/// `(code, name)` pairs.
async fn installed_langs(self_: &Records) -> OdooResult<Vec<(String, String)>> {
    let result = self_.env().model("res.lang").call("get_installed", &[], &Object::new()).await?;
    let value = match result {
        Ret::Value(value) => value,
        _ => return Err(OdooError::internal("res.lang.get_installed did not return a value")),
    };
    let Some(items) = value.as_slice() else {
        return Err(OdooError::internal("res.lang.get_installed did not return a list"));
    };
    let mut langs = Vec::with_capacity(items.len());
    for pair in items {
        let Some(pair) = pair.as_slice() else {
            return Err(OdooError::internal(
                "res.lang.get_installed: expected (code, name) pairs",
            ));
        };
        let code = pair.first().and_then(Value::as_str).unwrap_or("").to_string();
        let name = pair.get(1).and_then(Value::as_str).unwrap_or("").to_string();
        langs.push((code, name));
    }
    Ok(langs)
}

/// `_get_boolean_translations(src)` (ir_fields.py:417): the translated
/// variants of a boolean word ('true' / 'yes' / 'false' / 'no'), cached in
/// `cr.cache` so they don't have to be reloaded from scratch on every row of
/// the file.
///
/// `code_translations.get_python_translations` (odoo/tools/translate.py,
/// unit modules-translate) is not ported yet: no translated variant is
/// contributed for now, so only the untranslated literals of
/// `_str_to_boolean` match (the Python-source translations of 'yes'/'no'/
/// 'true'/'false' are the same words in English anyway).
pub async fn get_boolean_translations(self_: &Records, src: &str) -> OdooResult<Vec<String>> {
    // tnx_cache = self.env.cr.cache.setdefault(self._name, {})
    let cache = self_.env().cr().cache.clone();
    {
        let guard = cache.lock().expect("cr cache lock");
        if let Some(cached) =
            guard.get("ir.fields.converter").and_then(|cached| cached.get(src))
        {
            return strings_of(cached);
        }
    }
    let values: OrderedSet<String> = OrderedSet::new(Vec::new());
    for (lang, _name) in installed_langs(self_).await? {
        // Python: `translations = code_translations.get_python_translations('base', lang)`
        // (unit modules-translate): the port has no Python-source
        // translations yet, so nothing is added here for now
        let _ = lang;
    }
    let result = Value::from_vec(values.iter().cloned().map(Value::Str).collect::<Vec<_>>());
    let mut guard = cache.lock().expect("cr cache lock");
    let converter_cache = guard
        .entry("ir.fields.converter".to_string())
        .or_insert_with(|| Value::Object(Object::new()));
    if let Some(converter_cache) = converter_cache.as_object_mut() {
        converter_cache.insert(src.to_string(), result);
    }
    Ok(values.into_iter().collect())
}

/// `_get_selection_translations(field, src)` (ir_fields.py:434): the labels
/// the installed languages use for the selection value ``src``, read from
/// the jsonb `name` column of `ir.model.fields.selection` and cached in
/// `cr.cache` (the cache key is `(model_name, name, src)`).
pub async fn get_selection_translations(
    self_: &Records,
    field: &FieldRef,
    src: &str,
) -> OdooResult<Vec<String>> {
    if src.is_empty() {
        return Ok(Vec::new());
    }
    let cache_key = format!("{}\t{}\t{}", field.model_name()?, field.name(), src);
    // Cache translations so they don't have to be reloaded from scratch on
    // every row of the file (the lock is dropped before the model calls)
    let cache = self_.env().cr().cache.clone();
    {
        let guard = cache.lock().expect("cr cache lock");
        if let Some(cached) =
            guard.get("ir.fields.converter").and_then(|cached| cached.get(&cache_key))
        {
            return strings_of(cached);
        }
    }
    let mut values: OrderedSet<String> = OrderedSet::new(Vec::new());
    // self.env['ir.model.fields.selection'].flush_model()
    self_.env().model("ir.model.fields.selection").flush_model(None).await?;
    let query = "
            SELECT s.name
            FROM ir_model_fields_selection s
            JOIN ir_model_fields f ON s.field_id = f.id
            WHERE f.model = %s AND f.name = %s AND s.name->>'en_US' = %s
        ";
    let cr = self_.env().cr();
    cr.execute(
        query,
        &[
            Value::Str(field.model_name()?.to_string()),
            Value::Str(field.name().to_string()),
            Value::Str(src.to_string()),
        ],
    )
    .await?;
    for row in cr.fetchall().await? {
        // `(name,)`: the jsonb dict of the labels per language
        let Some(name) = row.into_iter().next() else {
            return Err(OdooError::internal(
                "expected one column in the selection translations query",
            ));
        };
        let Some(mut name) = name.as_object().cloned() else {
            return Err(OdooError::internal(
                "the selection translations must be jsonb dicts",
            ));
        };
        name.shift_remove("en_US");
        for label in name.values() {
            values.add(label.to_string());
        }
    }
    let result = Value::from_vec(values.iter().cloned().map(Value::Str).collect::<Vec<_>>());
    let mut guard = cache.lock().expect("cr cache lock");
    let converter_cache = guard
        .entry("ir.fields.converter".to_string())
        .or_insert_with(|| Value::Object(Object::new()));
    if let Some(converter_cache) = converter_cache.as_object_mut() {
        converter_cache.insert(cache_key, result);
    }
    Ok(values.into_iter().collect())
}

/// `_input_tz()` (ir_fields.py:396): the timezone the import datetimes are
/// given in -- `self.env.tz`: the context's `tz` when set, else the current
/// user's (`Environment::tz` / `Environment::tz_of_record`). Deviation: an
/// *invalid* context timezone falls back to UTC (`Environment::tz` parses
/// it), where Python would fall back on the user timezone too.
///
/// The `Tz` type is not named here (chrono-tz is not a dependency of the
/// unit crate); the type comes from the `Environment` accessors.
pub async fn input_tz(self_: &Records) -> OdooResult<impl chrono::TimeZone + Copy> {
    let has_context_tz = self_
        .env()
        .context()
        .get("tz")
        .and_then(Value::as_str)
        .is_some_and(|name| !name.is_empty());
    let tz = if has_context_tz { self_.env().tz() } else { self_.env().tz_of_record().await };
    Ok(tz)
}

/// The name of [`input_tz`]'s timezone, for the registered `_input_tz`
/// method (Python returns the tzinfo object; a dynamic call carries its
/// name).
pub async fn input_tz_name(self_: &Records) -> OdooResult<String> {
    let has_context_tz = self_
        .env()
        .context()
        .get("tz")
        .and_then(Value::as_str)
        .is_some_and(|name| !name.is_empty());
    // the concrete timezone type comes inferred from the accessors, so its
    // inherent `name()` is callable
    let tz = if has_context_tz { self_.env().tz() } else { self_.env().tz_of_record().await };
    Ok(tz.name().to_string())
}

/// `_get_import_field_path(field, value)` (ir_fields.py:60): rebuild the
/// field path for import error attribution to the right field, using the
/// `parent_fields_hierarchy` context key built during the treatment of
/// one2many fields.
pub async fn import_field_path(self_: &Records, field: &str, value: &Value) -> OdooResult<Vec<Value>> {
    let mut field_path = vec![Value::Str(field.to_string())];
    if let Some(parent_fields_hierarchy) = self_
        .env()
        .context()
        .get("parent_fields_hierarchy")
        .filter(|value| value.is_truthy())
    {
        let Some(parent) = parent_fields_hierarchy.as_slice() else {
            return Err(OdooError::internal(
                "can only concatenate list to list (parent_fields_hierarchy)",
            ));
        };
        field_path = parent.iter().cloned().chain(field_path).collect();
    }
    let mut field_path_value = value.clone();
    while let Some(items) = field_path_value.as_array().cloned() {
        // key = list(field_path_value[0].keys())[0]
        let Some(first) = items.first() else {
            return Err(OdooError::internal("IndexError: list index out of range"));
        };
        let Some(first_object) = first.as_object() else {
            return Err(OdooError::internal(format!(
                "'{}' object has no attribute 'keys'",
                first.type_name()
            )));
        };
        let Some(key) = first_object.keys().next() else {
            return Err(OdooError::internal("IndexError: list index out of range"));
        };
        let key = key.clone();
        if !key.is_empty() {
            // the None key (the display-name reference) is not appended
            field_path.push(Value::Str(key.clone()));
        }
        field_path_value = first_object
            .get(&key)
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
    }
    Ok(field_path)
}

/// `_referencing_subfield(record)` (ir_fields.py:635): checks the record for
/// the subfields allowing referencing (an existing record in an other
/// table), errors out if it finds potential conflicts (multiple referencing
/// subfields) or non-referencing subfields, and returns the name of the
/// correct subfield.
///
/// The keys of ``record`` use the port's representation of Python's `None`
/// key: the empty string (see [`super::REFERENCING_FIELDS`]).
pub fn referencing_subfield(
    self_: &Records,
    record: &Value,
) -> Result<(String, Vec<ImportError>), ConverterError> {
    let _ = self_;
    // Can import by display_name, external id or database id
    let Some(object) = record.as_object() else {
        return Err(ConverterError::Odoo(OdooError::internal(format!(
            "'{}' object is not iterable",
            record.type_name()
        ))));
    };
    if object.keys().any(|key| !REFERENCING_FIELDS.contains(&key.as_str())) {
        return Err(ConverterError::Exception(ImportError::value_error(
            "Can not create Many-To-One records indirectly, import the field separately",
        )));
    }
    if object.len() > 1 {
        return Err(ConverterError::Exception(ImportError::value_error(
            "Ambiguous specification for field '%(field)s', only provide one of name, external id or database id",
        )));
    }
    // [subfield] = fieldset -- an empty record has no subfield (Python
    // raises ValueError on the unpack)
    let Some(subfield) = object.keys().next() else {
        return Err(ConverterError::Odoo(OdooError::internal(
            "not enough values to unpack (expected 1, got 0)",
        )));
    };
    Ok((subfield.clone(), Vec::new()))
}

/// `_xmlid_to_record_id(xmlid, model)` (ir_fields.py:610): the record id
/// corresponding to the given external id, provided that the record
/// actually exists; `None` otherwise.
pub async fn xmlid_to_record_id(
    self_: &Records,
    xmlid: &str,
    model: &Records,
) -> Result<Value, ConverterError> {
    // import_cache = self.env.context.get('import_cache', {})
    let import_cache = self_
        .env()
        .context()
        .get("import_cache")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut result = import_cache.get(xmlid).cloned().filter(Value::is_truthy);
    if result.is_none() {
        // module, name = xmlid.split('.', 1)
        let Some((module, name)) = xmlid.split_once('.') else {
            return Err(ConverterError::Odoo(OdooError::internal(
                "not enough values to unpack (expected 2, got 1)",
            )));
        };
        let table = model.class().table();
        let query = SQL::format(
            "
                SELECT d.model, d.res_id
                FROM ir_model_data d
                JOIN %s r ON d.res_id = r.id
                WHERE d.module = %s AND d.name = %s
                LIMIT 1
            ",
            [
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Value(Value::from(module)),
                SqlArg::Value(Value::from(name)),
            ],
        )?;
        let rows = self_.env().execute_query(&query).await?;
        result = rows.into_iter().next().map(Value::Array);
    }
    let Some(result) = result else {
        return Ok(Value::Null);
    };
    // res_model, res_id = import_cache[xmlid] = result -- the write-back into
    // the caller's LRU is dropped: a context value cannot be mutated in
    // place in the port (see the status file)
    let parts = result.as_slice().ok_or_else(|| {
        ConverterError::Odoo(OdooError::internal(
            "cannot unpack non-iterable value (the import cache entry)",
        ))
    })?;
    let res_model = parts.first().and_then(Value::as_str).unwrap_or("").to_string();
    let res_id = parts
        .get(1)
        .and_then(Value::as_i64)
        .ok_or_else(|| ConverterError::Odoo(OdooError::internal("the import cache entry must be (model, id)")))?;
    if res_model != model.model_name() {
        let message = percent_format(
            "Invalid external ID %s: expected model %r, found %r",
            &Value::Tuple(vec![
                Value::from(xmlid),
                Value::from(model.model_name()),
                Value::from(res_model),
            ]),
        )?;
        return Err(ConverterError::Exception(ImportError::value_error(message)));
    }
    Ok(Value::Int(res_id))
}

/// `db_id_for(model, field, subfield, value, savepoint)` (ir_fields.py:492):
/// finds a database id for the reference ``value`` in the referencing
/// subfield ``subfield`` of the provided field of the provided model.
/// ``subfield`` is `None` (the empty string here) for a name_search, `id`
/// for an external id and `.id` for a database id.
pub async fn db_id_for(
    self_: &Records,
    model: &Records,
    field: &FieldRef,
    subfield: &str,
    value: &Value,
    savepoint: Option<&mut Savepoint>,
) -> ConverterResult {
    let mut savepoint = savepoint;
    // the function 'flush' comes from BaseModel.load(), and forces the
    // creation/update of former records (batch creation); the port's context
    // cannot hold callables, so the smuggled `import_flush` of `load` is
    // unusable until orm-access ports `load` (the default lambda of the
    // Python source does nothing)
    let import_flush = self_.env().context().contains_key("import_flush");
    let flush = |_kwargs: Object| -> OdooResult<()> {
        if import_flush {
            todo!("TODO(port): ir_fields.py:552 uses the import_flush callable smuggled through the context (unit orm-access)");
        }
        Ok(())
    };

    let mut id = Value::Null;
    let mut warnings: Vec<ImportError> = Vec::new();
    let mut error_msg = String::new();
    let mut action = vals!({
        "name": "Possible Values",
        "type": "ir.actions.act_window",
        "target": "new",
        "view_mode": "list,form",
        "views": v!([v!([false, "list"]), v!([false, "form"])]),
        "context": v!({"create": false}),
        "help": "See all possible values",
    });
    let comodel_name = field.comodel_name().ok_or_else(|| {
        ConverterError::Odoo(OdooError::internal(format!(
            "field {} has no attribute 'comodel_name'",
            field.name()
        )))
    })?;
    if subfield.is_empty() {
        action.insert("res_model".to_string(), Value::from(comodel_name));
    } else if subfield == "id" || subfield == ".id" {
        action.insert("res_model".to_string(), v!("ir.model.data"));
        action.insert("domain".to_string(), v!([v!(["model", "=", comodel_name])]));
    }

    let related = self_.env().model(comodel_name);
    if subfield == ".id" {
        if matches!(value, Value::Str(_)) {
            // `not self._str_to_boolean(...)[0]` -- skip the record when the
            // value says no (the warning of an unknown value is dropped,
            // like the Python source does)
            let (truthy, _ws) =
                converters::str_to_boolean(self_, model, field, value, savepoint.as_deref_mut())
                    .await?;
            if !truthy.is_truthy() {
                return Ok((Value::Bool(false), warnings));
            }
        }
        let tentative_id = match converters::py_int(value) {
            Some(tentative_id) => tentative_id,
            None => {
                let error = format_import_error(
                    "ValueError",
                    "Invalid database id '%s' for the field '%%(field)s'",
                    value,
                    Some(Value::Object(action)),
                )?;
                return Err(ConverterError::Exception(error));
            }
        };
        // RelatedModel.browse(tentative_id).exists()
        if !related.browse(tentative_id).exists().await.map_err(ConverterError::from)?.is_empty() {
            id = Value::Int(tentative_id);
        }
    } else if subfield == "id" {
        let value_str = converters::python_str(value)?;
        let (truthy, _ws) =
            converters::str_to_boolean(self_, model, field, value, savepoint.as_deref_mut()).await?;
        if !truthy.is_truthy() {
            return Ok((Value::Bool(false), warnings));
        }
        let xmlid = if value_str.contains('.') {
            value_str.to_string()
        } else {
            let current_module = self_
                .env()
                .context()
                .get("_import_current_module")
                .and_then(Value::as_str)
                .unwrap_or("");
            format!("{current_module}.{value_str}")
        };
        flush(vals!({"xml_id": xmlid.clone()}))?;
        id = xmlid_to_record_id(self_, &xmlid, &related).await?;
    } else if subfield.is_empty() {
        let value_str = converters::python_str(value)?;
        if value_str.is_empty() {
            return Ok((Value::Bool(false), warnings));
        }
        flush(vals!({"model": comodel_name}))?;
        // ids = RelatedModel.name_search(name=value, operator='=')
        let ids = related
            .name_search(&value_str, None, "=", 100)
            .await
            .map_err(ConverterError::from)?;
        if !ids.is_empty() {
            if ids.len() > 1 {
                warnings.push(ImportError::import_warning(percent_format(
                    "Found multiple matches for value \"%(value)s\" in field \"%%(field)s\" (%(match_count)s matches)",
                    &Value::Object(vals!({
                        "value": Value::Str(value_str.replace('%', "%%")),
                        "match_count": Value::Int(ids.len() as i64),
                    })),
                )?));
            }
            let (id_value, _name) = &ids[0];
            id = id_value.clone();
        } else {
            let name_create_enabled_fields = self_
                .env()
                .context()
                .get("name_create_enabled_fields")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if name_create_enabled_fields.get(field.name()).map(Value::is_truthy).unwrap_or(false) {
                // RelatedModel.name_create(name=value) -- on failure the
                // savepoint is rolled back and the error becomes the message
                // of the "no matching record" error below
                match related.name_create(&value_str).await {
                    Ok((new_id, _name)) => {
                        // RelatedModel.env.flush_all()
                        self_.env().flush_all().await.map_err(ConverterError::from)?;
                        id = new_id.to_value();
                    }
                    Err(_) => {
                        match savepoint {
                            Some(savepoint) => savepoint.rollback().await.map_err(ConverterError::from)?,
                            None => {
                                return Err(ConverterError::Odoo(OdooError::internal(
                                    "db_id_for needs the savepoint of load() to roll the failed name_create back (the port's method convention cannot carry it)",
                                )));
                            }
                        }
                        error_msg = format!(
                            "Cannot create new '{}' records from their name alone. Please create those records manually and try importing again.",
                            related.class().description()
                        );
                    }
                }
            }
        }
    } else {
        let error = format_import_error(
            "Exception",
            "Unknown sub-field \u{201c}%s\u{201d}",
            &Value::from(subfield),
            None,
        )?;
        return Err(ConverterError::Exception(error));
    }

    let mut set_empty = false;
    let mut skip_record = false;
    if self_.env().context().get("import_file").is_some_and(Value::is_truthy) {
        let import_set_empty_fields = self_.env().context().get("import_set_empty_fields")
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<String>>())
            .unwrap_or_default();
        let mut path = self_.env().context().get("parent_fields_hierarchy")
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<String>>())
            .unwrap_or_default();
        path.push(field.name().to_string());
        let field_path = path.join("/");
        set_empty = import_set_empty_fields.iter().any(|item| item == &field_path);
        skip_record = context_has(self_, "import_skip_records", &field_path);
    }
    if id.is_null() && !set_empty && !skip_record {
        let message = if !error_msg.is_empty() {
            "No matching record found for %(field_type)s '%(value)s' in field '%%(field)s' and the following error was encountered when we attempted to create one: %(error_message)s"
        } else {
            "No matching record found for %(field_type)s '%(value)s' in field '%%(field)s'"
        };
        let field_type = match subfield {
            ".id" => "database id".to_string(),
            "id" => "external id".to_string(),
            _ => "name".to_string(),
        };
        // limit to 50 char to avoid too long error messages.
        let value_for_message = if self_.env().context().get("import_file").is_some_and(Value::is_truthy) {
            match value {
                Value::Str(source) => Value::Str(source.chars().take(50).collect()),
                other => other.clone(),
            }
        } else {
            value.clone()
        };
        let mut error_info_dict = vals!({"moreinfo": Value::Object(action)});
        if self_.env().context().get("import_file").is_some_and(Value::is_truthy) {
            error_info_dict.insert("value".to_string(), value_for_message.clone());
            error_info_dict.insert("field_type".to_string(), Value::from(field_type.clone()));
            if !error_msg.is_empty() {
                error_info_dict.insert("error_message".to_string(), Value::from(error_msg.clone()));
            }
        }
        let error = format_import_error(
            "ValueError",
            message,
            &Value::Object(vals!({
                "field_type": Value::from(field_type),
                "value": value_for_message,
                "error_message": Value::from(error_msg),
            })),
            Some(Value::Object(error_info_dict)),
        )?;
        return Err(ConverterError::Exception(error));
    }
    Ok((id, warnings))
}

/// The `fn(record, log)` closure `for_model` returns (ir_fields.py:117):
/// convert one import record into the values `write()` accepts. Falsy values
/// become `False`; the warnings of the converters and their `ValueError`s go
/// through ``log`` instead of failing the record (the `ValueError`s get
/// their `field_path` info dict completed when importing from a file).
///
/// The `UnicodeEncodeError` / `UnicodeDecodeError` arm of the Python source
/// has no equivalent here: Rust strings are always valid UTF-8.
pub async fn for_model_convert(
    self_: &Records,
    model: &Records,
    record: &Object,
    log: &mut (dyn FnMut(&str, ImportError) -> OdooResult<()> + Send),
    fromtype: &str,
    savepoint: Option<&mut Savepoint>,
) -> OdooResult<Object> {
    let mut savepoint = savepoint;
    // converters = {name: self.to_field(model, field, fromtype, savepoint=savepoint)
    //                for name, field in model._fields.items()}
    let mut converters: HashMap<String, (FieldRef, ConverterFn)> = HashMap::new();
    for field_def in model.class().fields.values() {
        let field = FieldRef::Def(field_def.clone());
        if let Some((_name, converter)) = converters::to_field_converter(self_, model, &field, fromtype) {
            converters.insert(field_def.name.clone(), (field, converter));
        }
    }
    let import_file_context = self_
        .env()
        .context()
        .get("import_file")
        .cloned()
        .unwrap_or(Value::Bool(false));
    let mut converted = Object::new();
    for (field_name, value) in record.iter() {
        if REFERENCING_FIELDS.contains(&field_name.as_str()) {
            continue;
        }
        if !value.is_truthy() {
            converted.insert(field_name.clone(), Value::Bool(false));
            continue;
        }
        // model._fields[field].translate and isinstance(value, dict)
        // and not any(value.values())
        let field_def = model.class().get_field(field_name)?;
        if field_def.is_translated() {
            if let Value::Object(values) = value {
                if values.values().all(|value| !value.is_truthy()) {
                    converted.insert(field_name.clone(), Value::Bool(false));
                    continue;
                }
            }
        }
        // converters[field](value): a field without a converter (Python:
        // `'NoneType' object is not callable`) or an unknown field
        // (Python: `KeyError`) aborts the record
        let Some((field, converter)) = converters.get(field_name) else {
            return Err(OdooError::internal(format!(
                "no converter for field {field_name:?} of model {:?}",
                model.model_name()
            )));
        };
        let savepoint_ref = savepoint.as_deref_mut();
        match converter(self_, model, field, value, savepoint_ref).await {
            Ok((converted_value, ws)) => {
                for w in ws {
                    log(field_name, w)?;
                }
                converted.insert(field_name.clone(), converted_value);
            }
            Err(ConverterError::Exception(mut exception)) if exception.is_value_error() => {
                // if the error is linked to a matching error, the error is a
                // tuple whose second element carries the error info; link it
                // to the correct header-field couple of the import UI by
                // adding the field path (only for the deepest error in the
                // import recursion)
                if import_file_context.is_truthy() {
                    if let Some(Value::Object(info)) = exception.args.get_mut(1) {
                        let has_field_path =
                            info.get("field_path").map(Value::is_truthy).unwrap_or(false);
                        if !has_field_path {
                            let field_path =
                                import_field_path(self_, field_name, value).await?;
                            info.insert("field_path".to_string(), Value::from_vec(field_path));
                        }
                    }
                }
                log(field_name, exception)?;
            }
            Err(ConverterError::Exception(exception)) => {
                // an exception that is not a ValueError propagates
                return Err(ConverterError::Exception(exception).into_odoo_error());
            }
            Err(ConverterError::Odoo(error)) => return Err(error),
        }
    }
    Ok(converted)
}

// ---------------------------------------------------------------------------
// The stub models the converters call into, for the unit tests of the port.
// ---------------------------------------------------------------------------

#[cfg(test)]
odoo_orm::method! {
    /// The stub of `res.lang.get_installed()` -- no language installed.
    async fn stub_get_installed(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Array(Vec::new())))
    }
}

#[cfg(test)]
odoo_orm::method! {
    /// The stub of `ir.model.fields.get_field_selection(model, name)` -- no
    /// label translation.
    async fn stub_get_field_selection(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

#[cfg(test)]
odoo_orm::method! {
    // The stub of the selection method of the test `state` field: a
    // `SelectionSpec::Method` selection, whose labels the selection
    // converter reads without a database query (the static-selection branch
    // reads the label translations from `ir.model.fields.selection`, which
    // needs PostgreSQL).
    pub async fn stub_get_state_selection(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!([v!(["draft", "Draft"]), v!(["posted", "Posted"])])))
    }
}

/// Register the stub models the converters call into (`ir.fields.converter`,
/// `res.lang`, `ir.model.fields`, `ir.model.fields.selection`).
#[cfg(test)]
pub fn install_test_stubs(registry: &mut Registry) {
    registry.set_model(
        "ir.fields.converter",
        Arc::new(odoo_orm::model_class::ModelClass::new(
            "ir.fields.converter",
            odoo_orm::model_class::ModelMeta::new("ir.fields.converter").abstract_(),
        )),
    );
    let mut lang = odoo_orm::model_class::ModelClass::new(
        "res.lang",
        odoo_orm::model_class::ModelMeta::new("res.lang"),
    );
    lang.methods.insert(
        "get_installed".into(),
        Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![
            Method::new("get_installed", stub_get_installed),
        ])),
    );
    registry.set_model("res.lang", Arc::new(lang));
    let mut fields = odoo_orm::model_class::ModelClass::new(
        "ir.model.fields",
        odoo_orm::model_class::ModelMeta::new("ir.model.fields"),
    );
    fields.methods.insert(
        "get_field_selection".into(),
        Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![
            Method::new("get_field_selection", stub_get_field_selection),
        ])),
    );
    registry.set_model("ir.model.fields", Arc::new(fields));
    registry.set_model(
        "ir.model.fields.selection",
        Arc::new(odoo_orm::model_class::ModelClass::new(
            "ir.model.fields.selection",
            odoo_orm::model_class::ModelMeta::new("ir.model.fields.selection"),
        )),
    );
    // the model of `env.user`, read by `env.tz_of_record()` (the `tz` field
    // does not exist on the stub, so the fallback of `tz_of_record` applies)
    registry.set_model(
        "res.users",
        Arc::new(odoo_orm::model_class::ModelClass::new(
            "res.users",
            odoo_orm::model_class::ModelMeta::new("res.users"),
        )),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::{ModelClass, ModelMeta};
    use std::future::Future;
    use std::sync::Arc;

    /// A minimal `block_on` for the async tests (the futures complete on the
    /// first poll on the detached environment).
    fn block_on<F: Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        static VTABLE: RawWakerVTable = RawWakerVTable::new(
            |_| RawWaker::new(std::ptr::null(), &VTABLE),
            |_| {},
            |_| {},
            |_| {},
        );
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    fn test_env(context: Object) -> (Environment, Records, Records) {
        let mut registry = Registry::init("test_ir_fields_records", Vec::new());
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("name".into(), FieldDef::char("name"));
        partner.fields.insert("parent_id".into(), FieldDef::many2one("parent_id", "res.partner"));
        partner.fields.insert(
            "child_ids".into(),
            FieldDef::one2many("child_ids", "res.partner", "parent_id"),
        );
        registry.set_model("res.partner", Arc::new(partner));
        install_test_stubs(&mut registry);
        let base = Environment::detached(Arc::new(registry));
        let env = base.derived(None, Some(context), None).expect("derived environment");
        let converter = env.model("ir.fields.converter");
        let model = env.model("res.partner");
        (env, converter, model)
    }

    /// `test_referencing_subfield`: the display-name key (the empty
    /// string), the external id, the conflicts.
    #[test]
    fn test_referencing_subfield() {
        let (_, converter, _model) = test_env(Object::new());

        let (subfield, warnings) = referencing_subfield(&converter, &v!({"": "Mitchell Admin"})).unwrap();
        assert_eq!(subfield, "");
        assert!(warnings.is_empty());

        let (subfield, _warnings) = referencing_subfield(&converter, &v!({"id": "base.x"})).unwrap();
        assert_eq!(subfield, "id");
        let (subfield, _warnings) = referencing_subfield(&converter, &v!({".id": "14"})).unwrap();
        assert_eq!(subfield, ".id");

        // a non-referencing key
        let error = referencing_subfield(&converter, &v!({"name": "Mitchell"})).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(
            error.display_message(),
            "Can not create Many-To-One records indirectly, import the field separately"
        );
        // two referencing keys
        let error =
            referencing_subfield(&converter, &v!({"": "Mitchell", "id": "base.x"})).unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert!(error.display_message().starts_with("Ambiguous specification for field '%(field)s'"), "{error}");
        // an empty record has no subfield to unpack
        assert!(referencing_subfield(&converter, &v!({})).is_err());
    }

    /// `test_db_id_for_errors`: the falsy display name returns `False`, an
    /// unknown sub-field raises the `Exception` error.
    #[test]
    fn test_db_id_for_errors() {
        let (_, converter, model) = test_env(Object::new());
        let field = FieldRef::Def(model.class().get_field("parent_id").unwrap().clone());

        // subfield None (the empty string) with an empty value: no match, no error
        let (id, warnings) =
            block_on(db_id_for(&converter, &model, &field, "", &v!(""), None)).unwrap();
        assert_eq!(id, Value::Bool(false));
        assert!(warnings.is_empty());

        // an unknown sub-field raises `Exception` -- not a ValueError, so
        // `for_model` would not catch it
        let error = block_on(db_id_for(&converter, &model, &field, "bogus", &v!("x"), None))
            .unwrap_err();
        let ConverterError::Exception(error) = error else { panic!("expected an exception") };
        assert_eq!(error.type_name, "Exception");
        assert_eq!(error.display_message(), "Unknown sub-field \u{201c}bogus\u{201d}");
    }

    /// `test_get_boolean_translations`: cached per source term in `cr.cache`.
    #[test]
    fn test_get_boolean_translations() {
        let (_, converter, _model) = test_env(Object::new());
        let translations = block_on(get_boolean_translations(&converter, "true")).unwrap();
        // no Python-source translation is available in the port yet
        assert!(translations.is_empty());
        // the result is cached under 'ir.fields.converter'
        let cache = converter.env().cr().cache.clone();
        let guard = cache.lock().expect("cr cache lock");
        assert!(guard.get("ir.fields.converter").and_then(|cached| cached.get("true")).is_some());
    }

    /// `test_get_import_field_path`: the parent hierarchy comes first, the
    /// display-name keys are skipped, nested lists are walked.
    #[test]
    fn test_get_import_field_path() {
        let (_, converter, _model) = test_env(vals!({"parent_fields_hierarchy": v!(["parent", "child"])}));

        // a scalar value: the path is the hierarchy plus the field
        let path = block_on(import_field_path(&converter, "type", &v!("Private address"))).unwrap();
        assert_eq!(
            path.iter().filter_map(Value::as_str).collect::<Vec<&str>>(),
            vec!["parent", "child", "type"]
        );

        // a one2many value: the sub-fields extend the path; the display-name
        // key (empty string) is walked into but not appended
        let value = v!([v!({"": "ChildA_1", "type": "Private address"})]);
        let path = block_on(import_field_path(&converter, "child_ids", &value)).unwrap();
        assert_eq!(
            path.iter().filter_map(Value::as_str).collect::<Vec<&str>>(),
            vec!["parent", "child", "child_ids"]
        );

        // a nested list (a one2many of a one2many): the sub-field of the
        // sub-record extends the path
        let value = v!([v!({"": v!([v!({"type": "Private address"})])})]);
        let path = block_on(import_field_path(&converter, "child_ids", &value)).unwrap();
        assert_eq!(
            path.iter().filter_map(Value::as_str).collect::<Vec<&str>>(),
            vec!["parent", "child", "child_ids", "type"]
        );
    }

    /// `test_input_tz`: the context timezone when set, the user's otherwise.
    #[test]
    fn test_input_tz() {
        let (_, converter, _model) = test_env(vals!({"tz": "Asia/Tokyo"}));
        let name = block_on(input_tz_name(&converter)).unwrap();
        assert_eq!(name, "Asia/Tokyo");

        // no timezone in the context: the detached user has none, UTC applies
        let (_, converter, _model) = test_env(Object::new());
        let name = block_on(input_tz_name(&converter)).unwrap();
        assert_eq!(name, "UTC");
    }

    /// `test_for_model_convert`: the falsy values become `False`, the
    /// referencing keys are skipped, the converters run per field.
    #[test]
    fn test_for_model_convert() {
        let (_, converter, model) = test_env(Object::new());
        let record = vals!({
            "": "Mitchell Admin",
            "name": "Mitchell",
            "parent_id": "",
            "child_ids": "x",
        });
        let mut messages: Vec<Value> = Vec::new();
        let converted = block_on(for_model_convert(
            &converter,
            &model,
            &record,
            &mut |field, exception| {
                messages.push(v!([Value::from(field), exception.to_value()]));
                Ok(())
            },
            "str",
            None,
        ))
        .unwrap();
        // the display-name reference is skipped, the falsy value becomes False
        assert_eq!(converted.get(""), None);
        assert_eq!(converted.get("name").and_then(Value::as_str), Some("Mitchell"));
        assert_eq!(converted.get("parent_id"), Some(&Value::Bool(false)));
        // child_ids has a truthy value but no converter error: the one2many
        // converter runs (its records are not a list: the unpack error is
        // logged through the log callback)
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert_eq!(messages[0].idx(0).and_then(Value::as_str), Some("child_ids"));
        let exception = messages[0].idx(1).and_then(Value::as_slice).unwrap();
        assert_eq!(exception[0], v!("ValueError"));
    }
}
