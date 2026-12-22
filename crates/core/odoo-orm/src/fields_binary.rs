//! Port of `odoo/orm/fields_binary.py` (unit: orm-fields-2).
//!
//! `Binary` encapsulates a binary content (e.g. a file); `Image` extends it
//! with a resize on write, and `BinaryValueAttachment` is a lazy value backed
//! by an `ir.attachment` record.
//!
//! Value conventions (Python formats, expressed with `Value`):
//!
//! - Python's `BinaryValue` (the cache/record format) carries the content
//!   bytes plus an optional filename. The port represents it as
//!   `Value::Binary(content)` when there is no filename, and as an object
//!   `{"filename": <str>, "content": <Binary>}` when a filename is set — see
//!   [`binary_content`] / [`binary_filename`] / [`binary_value`];
//! - the column format is `Value::Binary` (Python `psycopg2.Binary`);
//! - the read format is `{"filename": ..., "content": <base64 str>, "size": ...}`;
//! - the write format is the cache format or `False`.
//!
//! Binary fields with `attachment=True` (the default) store their value in
//! `ir.attachment` records instead of a column; those calls go through
//! `recs.model("ir.attachment")`, so they need the `base` addon at run time.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_tools::sql::{SqlArg, SQL};

use crate::environments::Environment;
use crate::fields::{field_key, FieldArgs, FieldDef, FieldType};
use crate::method::Ret;
use crate::prelude::Id;
use crate::query::TableOrName;
use crate::records::Records;

/// The `content` of an empty binary value (`EMPTY_BINARY` of
/// `odoo/tools/binary.py`).
pub fn empty_binary_value() -> Value {
    Value::Binary(Vec::new())
}

/// Build a cache value from content and filename: a plain `Value::Binary`
/// without filename, an object `{"filename": ..., "content": ...}` with one.
pub fn binary_value(content: impl Into<Vec<u8>>, filename: &str) -> Value {
    let content = content.into();
    if filename.is_empty() {
        return Value::Binary(content);
    }
    let mut object = Object::new();
    object.insert("filename".to_string(), Value::from(filename));
    object.insert("content".to_string(), Value::Binary(content));
    Value::Object(object)
}

/// The content of a binary cache value (`BinaryValue.content`), `None` for an
/// unset value (`null`).
pub fn binary_content(value: &Value) -> Option<&[u8]> {
    match value {
        Value::Null => None,
        Value::Binary(content) => Some(content),
        Value::Object(object) => object.get("content").and_then(Value::as_binary),
        _ => None,
    }
}

/// The filename of a binary cache value (`BinaryValue.filename`).
pub fn binary_filename(value: &Value) -> &str {
    match value {
        Value::Object(object) => object.get("filename").and_then(Value::as_str).unwrap_or_default(),
        _ => "",
    }
}

/// Python `bool(BinaryValue)`: the truthiness of the content.
pub fn binary_is_truthy(value: &Value) -> bool {
    binary_content(value).is_some_and(|content| !content.is_empty())
}

/// Python `base64.b64encode(content)` through the base crate (`Value` has the
/// engine; the port keeps `odoo-orm` free of a direct base64 dependency).
pub fn base64_encode(content: &[u8]) -> String {
    match Value::Binary(content.to_vec()).to_json() {
        serde_json::Value::String(encoded) => encoded,
        _ => unreachable!("Binary serializes to a base64 string"),
    }
}

/// Python `base64.b64decode(value, validate=...)`.
pub fn base64_decode(value: &str) -> OdooResult<Vec<u8>> {
    match Value::from_base64(value)? {
        Value::Binary(content) => Ok(content),
        _ => unreachable!("from_base64 gives a Binary"),
    }
}

/// Whether the field stores its value in `ir.attachment` (`self.attachment`).
pub fn is_attachment(field: &FieldDef) -> bool {
    match &field.args {
        FieldArgs::Binary { attachment } | FieldArgs::Image { attachment, .. } => attachment.unwrap_or(true),
        _ => false,
    }
}

/// The `Ret` of a call that must return a value.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `Ret` of a call that must return a recordset.
fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

// ---------------------------------------------------------------------------
// Descriptions (`fields_get` data)
// ---------------------------------------------------------------------------

/// `_description_attachment` (fields_binary.py:48).
pub fn description_attachment(field: &FieldDef) -> Option<bool> {
    match &field.args {
        FieldArgs::Binary { attachment } | FieldArgs::Image { attachment, .. } => Some(attachment.unwrap_or(true)),
        _ => None,
    }
}

/// `_description_groupable` (fields_binary.py:50).
pub fn description_groupable(_field: &FieldDef) -> bool {
    false
}

/// `_description_sortable` (fields_binary.py:53).
pub fn description_sortable(_field: &FieldDef) -> bool {
    false
}

// ---------------------------------------------------------------------------
// Value conversions
// ---------------------------------------------------------------------------

/// `Binary.convert_to_column` (fields_binary.py:71): the value as a bytea
/// parameter (`psycopg2.Binary` in Python).
pub async fn convert_to_column(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    if field.ty != FieldType::Binary && field.ty != FieldType::Image {
        return Err(OdooError::internal(format!("{} is not a binary field", field.display_name())));
    }
    // data = self.convert_to_cache(value, record, validate) or EMPTY_BINARY
    let data = convert_to_cache(field, value, recs, validate).await?;
    let data = if binary_is_truthy(&data) { data } else { empty_binary_value() };
    let Some(content) = binary_content(&data) else {
        return Ok(null);
    };
    if content.is_empty() {
        return Ok(null);
    }
    // Detect if the binary content is an SVG for restricting its upload only
    // to system users. Check plaintext XML tag opening.
    if validate && content.first() == Some(&b'<') {
        // Full mimetype detection
        let mimetype = odoo_tools::mimetypes::guess_mimetype(content, "");
        if mimetype.starts_with("image/svg") && !recs.env().is_system().await? {
            return Err(OdooError::user("Only admins can upload SVG files."));
        }
    }
    Ok(Value::Binary(content.to_vec()))
}

/// `Binary.convert_to_cache` (fields_binary.py:85): the cache format is a
/// `BinaryValue` or `None`.
pub async fn convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    if field.ty != FieldType::Binary && field.ty != FieldType::Image {
        return Err(OdooError::internal(format!("{} is not a binary field", field.display_name())));
    }
    if !value.is_truthy() {
        return Ok(null);
    }
    match value {
        Value::Object(object) if object.get("content").and_then(Value::as_binary).is_some() => Ok(value.clone()),
        Value::Object(object) => {
            // {filename, content}: Python branches on `'content' not in value`
            let Some(content_value) = object.get("content").cloned() else {
                if recs.len() == 1 && object.contains_key("filename") {
                    // we support changing only the file name when the content
                    // can be read from the record
                    let current = recs.get(&field.name).await?;
                    let filename = object.str("filename")?;
                    let content = binary_content(&current).unwrap_or_default().to_vec();
                    return Ok(binary_value(content, filename));
                }
                return Err(OdooError::internal(format!(
                    "{}: missing 'content' when writing a dict",
                    field.display_name()
                )));
            };
            let filename = object.get("filename").and_then(Value::as_str).unwrap_or_default();
            let binary_cache = Box::pin(convert_to_cache(field, &content_value, recs, validate)).await?;
            let current_filename = binary_filename(&binary_cache);
            if !filename.is_empty() && current_filename != filename {
                let content = binary_content(&binary_cache).unwrap_or_default().to_vec();
                Ok(binary_value(content, filename))
            } else {
                Ok(binary_cache)
            }
        }
        Value::Str(text) => {
            // a string may come from RPC, it is base64 encoded
            Ok(Value::Binary(base64_decode(text)?))
        }
        // Python refuses raw `bytes` input ("use BinaryValue instead") so that
        // base64-encoded writes are caught; the port cannot distinguish bytes
        // from an already-cached `BinaryValue` — both are `Value::Binary` —
        // and a binary value passes through (see the status file).
        Value::Binary(content) => Ok(Value::Binary(content.clone())),
        _ => Err(OdooError::internal(format!(
            "{}: use BinaryValue instead of {}",
            field.display_name(),
            value.type_name()
        ))),
    }
}

/// `Binary._update_cache` (fields_binary.py:119) checks that the cache value
/// is a `BinaryValue` and that its size is available. The cache bookkeeping
/// itself belongs to unit orm-records.
pub async fn update_cache(field: &FieldDef, records: &Records, cache_value: Value, dirty: bool) -> OdooResult<()> {
    if !cache_value.is_null() {
        if binary_content(&cache_value).is_none() {
            return Err(OdooError::internal(format!(
                "{}: unexpected type {}",
                field.display_name(),
                cache_value.type_name()
            )));
        }
        // cache_value.size — check if exists and raise if we have issues
        let _size = binary_content(&cache_value).map(<[u8]>::len);
    }
    // Python: `Field._update_cache(records, cache_value, dirty)` — the port:
    // `Cache::set`
    records.env().cache().set(records, field, cache_value, dirty).await
}

/// `Binary.convert_to_export` (fields_binary.py:125): the value as base64.
pub async fn convert_to_export(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let _ = (field, recs);
    Ok(Value::from(base64_encode(binary_content(value).unwrap_or_default())))
}

/// `Binary.convert_to_record` (fields_binary.py:128): the value or
/// `EMPTY_BINARY`.
pub async fn convert_to_record(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let _ = (field, recs);
    Ok(match binary_content(value) {
        Some(content) => Value::Binary(content.to_vec()),
        None => empty_binary_value(),
    })
}

/// `Binary.convert_to_write` (fields_binary.py:131): the cache value or False.
pub async fn convert_to_write(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    if field.ty != FieldType::Binary && field.ty != FieldType::Image {
        return Err(OdooError::internal(format!("{} is not a binary field", field.display_name())));
    }
    // self.convert_to_cache(value, record, validate=False) or False
    let cache_value = convert_to_cache(field, value, recs, false).await?;
    if binary_is_truthy(&cache_value) {
        Ok(cache_value)
    } else {
        Ok(Value::Bool(false))
    }
}

/// `Binary.convert_to_read` (fields_binary.py:134): a dict
/// `{filename, content, size}`.
pub async fn convert_to_read(field: &FieldDef, value: &Value, recs: &Records, _use_name_get: bool) -> OdooResult<Value> {
    let _ = recs;
    if !value.is_truthy() {
        return Ok(Value::Bool(false));
    }
    let value = convert_to_cache(field, value, recs, false).await?;
    let filename = binary_filename(&value);
    let content = binary_content(&value).unwrap_or_default();
    let mut result = vals! {
        "filename": filename,
        "content": base64_encode(content),
        "size": content.len() as i64,
    };
    if filename.is_empty() || filename == field.name {
        // remove empty name
        result.shift_remove("filename");
    }
    Ok(Value::Object(result))
}

// ---------------------------------------------------------------------------
// Reading and writing through `ir.attachment`
// ---------------------------------------------------------------------------

/// `Binary.read(records)` (fields_binary.py:148): values are stored in
/// attachments, retrieve them and insert them in cache.
pub async fn read(field: &FieldDef, records: &Records) -> OdooResult<()> {
    if !is_attachment(field) {
        return Err(OdooError::internal("assertion failed: self.attachment"));
    }
    let domain = v!([
        v!(["res_model", "=", records.model_name()]),
        v!(["res_field", "=", field.name.as_str()]),
        v!(["res_id", "in", records.int_ids()?]),
    ]);
    let attachments = records
        .model("ir.attachment")
        .sudo(true)
        .call("search_fetch", &[domain], &Object::new())
        .await?;
    let attachments = ret_records(attachments, "search_fetch")?;
    let mut data: indexmap::IndexMap<i64, Value> = indexmap::IndexMap::new();
    for attachment in attachments.iter() {
        let value = BinaryValueAttachment::new(attachment.clone()).await?;
        let res_id = attachment.get("res_id").await?.as_i64().unwrap_or_default();
        data.insert(res_id, value.to_value().await?);
    }
    // Python: `field._insert_cache(records, values)` — a per-record
    // `setdefault` that keeps the pending (dirty) values
    let cache = records.env().cache();
    for record in records.iter() {
        let record_id = record.ids()[0].as_i64().unwrap_or_default();
        let Some(value) = data.get(&record_id) else {
            continue;
        };
        if !cache.contains(&record, field).await? {
            cache.set(&record, field, value.clone(), false).await?;
        }
    }
    Ok(())
}

/// `Binary.create(record_values)` (fields_binary.py:162): create the
/// attachments that store the values.
pub async fn create(field: &FieldDef, record_values: &[(Records, Value)]) -> OdooResult<()> {
    if !is_attachment(field) {
        return Err(OdooError::internal("assertion failed: self.attachment"));
    }
    if record_values.is_empty() {
        return Ok(());
    }
    // create the attachments that store the values
    let env = record_values[0].0.env().clone();
    let mut attachments: Vec<Object> = Vec::new();
    for (record, value) in record_values {
        if !value.is_truthy() {
            continue;
        }
        let mut attachment = Object::new();
        attachment.insert("res_model".to_string(), Value::from(record.model_name()));
        attachment.insert("res_field".to_string(), Value::from(field.name.as_str()));
        attachment.insert(
            "res_id".to_string(),
            Value::Int(record.id()?.as_i64().unwrap_or_default()),
        );
        attachment.insert("type".to_string(), Value::from("binary"));
        attachment.insert("raw".to_string(), value.clone());
        attachments.push(attachment);
    }
    if !attachments.is_empty() {
        env.model("ir.attachment")
            .sudo(true)
            .call("create", &[Value::Array(attachments.into_iter().map(Value::Object).collect())], &Object::new())
            .await?;
    }
    Ok(())
}

/// `Binary.write(records, value)` (fields_binary.py:180): update the cache,
/// then the attachments that store the values.
pub async fn write(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    if !is_attachment(field) {
        // the value lives in a bytea column: the base Field.write
        // (fields.py:1675) — remove_to_compute, convert_to_cache,
        // _filter_not_equal, then `_update_cache` (the Binary override,
        // `update_cache` above) with dirty=True
        records
            .env()
            .remove_to_compute(&field_key(&field.model_name, &field.name), records)?;
        let cache_value = convert_to_cache(field, value, records, true).await?;
        let records = records.filter_not_equal(field, records, &cache_value).await?;
        if records.is_empty() {
            return Ok(());
        }
        return update_cache(field, &records, cache_value, true).await;
    }
    // discard recomputation of self on records
    records
        .env()
        .remove_to_compute(&field_key(&field.model_name, &field.name), records)?;

    // update the cache, and discard the records that are not modified
    let cache_value = convert_to_cache(field, value, records, true).await?;
    let records = records.filter_not_equal(field, records, &cache_value).await?;
    if records.is_empty() {
        return Ok(());
    }
    let not_null = if field.store == Some(true) {
        // determine records that are known to be not null
        Some(records.filter_not_equal(field, &records, &Value::Null).await?)
    } else {
        None
    };
    update_cache(field, &records, cache_value.clone(), false).await?;

    // retrieve the attachments that store the values, and adapt them
    if field.store == Some(true) && records.ids().iter().any(Id::is_truthy) {
        let real_records = records.filtered_field("id").await?;
        let attachments = records.env().model("ir.attachment").sudo(true);
        let attachments = if not_null.as_ref().is_some_and(|not_null| !not_null.is_empty()) {
            let domain = v!([
                v!(["res_model", "=", field.model_name.as_str()]),
                v!(["res_field", "=", field.name.as_str()]),
                v!(["res_id", "in", real_records.int_ids()?]),
            ]);
            let found = ret_records(
                attachments.call("search", &[domain], &Object::new()).await?,
                "search",
            )?;
            found
        } else {
            attachments
        };
        if binary_is_truthy(&cache_value) {
            // update the existing attachments
            attachments
                .call(
                    "write",
                    &[vals! {"raw": cache_value.clone()}.into()],
                    &Object::new(),
                )
                .await?;
            // Python: atts_records = records.browse(atts.mapped('res_id'))
            let atts_res_ids = attachments.get("res_id").await?;
            let atts_ids: Vec<Id> = atts_res_ids
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|id| id.as_i64())
                .map(Id::Db)
                .collect();
            let atts_records = records.browse(atts_ids);
            // create the missing attachments
            let missing = real_records.difference(&atts_records)?;
            if !missing.is_empty() {
                let mut vals_list: Vec<Value> = Vec::new();
                for record in missing.iter() {
                    vals_list.push(vals! {
                        "res_model": field.model_name.as_str(),
                        "res_field": field.name.as_str(),
                        "res_id": record.id()?.to_value(),
                        "type": "binary",
                        "raw": cache_value.clone(),
                    }.into());
                }
                attachments.call("create", &[Value::Array(vals_list)], &Object::new()).await?;
            }
        } else {
            attachments.call("unlink", &[], &Object::new()).await?;
        }
    }
    Ok(())
}

/// `Binary.update_db(model, columns)` (fields_binary.py:56) — the
/// `column_type is None` branch: the field is called from `FieldDef::update_db`
/// only for attached binaries (the column binaries use the base column
/// machinery there).
pub async fn update_db(field: &FieldDef, model: &Records, columns: &Object) -> OdooResult<bool> {
    let _ = columns;
    // no column: initialize the records with the default when there is one
    if field.default.is_some() {
        let sql = SQL::format(
            "SELECT 1 FROM %s LIMIT 1",
            [SqlArg::Sql(SQL::identifier(&model.class().table())?)],
        )?;
        let rows = model.env().execute_query(&sql).await?;
        if !rows.is_empty() {
            todo!("TODO(port): fields_binary.py:59 uses model.pool.post_init(self.update_db_binary_attachment, model) (unit orm-crud)");
        }
    }
    Ok(false)
}

/// `Binary.update_db_binary_attachment(model)` (fields_binary.py:63):
/// initialize the records for binary fields stored as attachment with the
/// default.
pub async fn update_db_binary_attachment(field: &FieldDef, model: &Records) -> OdooResult<()> {
    // value = self.default(model) — the `determine` helper of fields.py, then
    // the search/write initialization
    if field.default.is_none() {
        return Ok(());
    }
    let _ = model;
    todo!("TODO(port): fields_binary.py:65 uses determine(self.default, model) and the search/write init (units orm-fields-1/orm-search/orm-crud)")
}

/// `Binary.expression_getter(field_expr)` (fields_binary.py:228): a getter for
/// the `size` / `filename` properties of the field value.
///
/// The getter has the same shape as the base `Field.expression_getter`
/// (fields.py:1558): a closure from a record to the value of the property.
pub fn expression_getter(
    field: &FieldDef,
    field_expr: &str,
) -> OdooResult<Arc<dyn for<'a> Fn(&'a Records) -> crate::fields::BoxedFieldFuture<'a, Value> + Send + Sync>> {
    let (_fname, property_name) = crate::utils::parse_field_expr(field_expr)
        .ok_or_else(|| OdooError::internal(format!("invalid field expression {field_expr:?}")))?;
    let field = field.clone();
    match property_name.as_deref() {
        Some("size") => Ok(Arc::new(move |record: &Records| {
            let field = field.clone();
            Box::pin(async move {
                let value = record.get(&field.name).await?;
                Ok(Value::from(binary_content(&value).map(<[u8]>::len).unwrap_or_default() as i64))
            })
        })),
        Some("filename") => Ok(Arc::new(move |record: &Records| {
            let field = field.clone();
            Box::pin(async move { Ok(Value::from(binary_filename(&record.get(&field.name).await?))) })
        })),
        _ => todo!("TODO(port): fields.py:1558 Field.expression_getter base (unit orm-search)"),
    }
}

/// `Binary.to_sql(table)` (fields_binary.py:237): attached binaries are
/// fetched from `ir_attachment` through a LEFT JOIN.
pub fn to_sql(field: &FieldDef, table: &crate::query::TableSQL) -> OdooResult<SQL> {
    let compute_sql = false; // Python: self.compute_sql — unit orm-fields-1
    if !(is_attachment(field) && field.store == Some(true) && field.compute.is_none() && !compute_sql) {
        return base_to_sql(field, table);
    }
    let model = table.model().ok_or_else(|| {
        OdooError::internal(format!("cannot generate SQL for {} without a model", field.display_name()))
    })?;
    let alias = table.make_alias(&field.name);
    let sql = SQL::format(
        "(SELECT DISTINCT (res_id) res_id, file_size, name, id FROM ir_attachment WHERE res_model = %s AND res_field = %s AND res_id IS NOT NULL ORDER BY res_id, id)",
        [SqlArg::Value(Value::from(model.model_name())), SqlArg::Value(Value::from(field.name.as_str()))],
    )?;
    let condition = SQL::format("%s = %s", [SqlArg::Sql(alias.get("res_id")?), SqlArg::Sql(table.id()?)])?;
    table
        .query()
        .add_join("LEFT JOIN", alias.alias().to_string(), Some(TableOrName::Sql(sql)), condition)?;
    Ok(alias.id()?) // dummy value
}

/// `Binary.property_to_sql(field_sql, property_name)` (fields_binary.py:250).
pub fn property_to_sql(field: &FieldDef, field_sql: &crate::query::FieldSQL, property_name: &str) -> OdooResult<SQL> {
    let sql_field = field_sql.sql();
    if is_attachment(field) {
        let alias = field_sql.table().make_alias(&field.name);
        if property_name == "size" {
            return SQL::format("COALESCE(%s, 0)", [SqlArg::Sql(SQL::identifier_sub(alias.alias(), "file_size")?)]);
        }
        if property_name == "filename" {
            return SQL::format(
                "COALESCE(NULLIF(%s, %s), '')",
                [
                    SqlArg::Sql(SQL::identifier_sub(alias.alias(), "name")?),
                    SqlArg::Value(Value::from(field.name.as_str())),
                ],
            );
        }
    } else if property_name == "size" {
        return SQL::format("COALESCE(octet_length(%s), 0)", [SqlArg::Sql(sql_field)]);
    } else if property_name == "filename" {
        return SQL::new("''::varchar");
    }
    todo!("TODO(port): fields.py Field.property_to_sql base (unit orm-search)")
}

/// `Binary.condition_to_sql(table, field_expr, operator, value)`
/// (fields_binary.py:265): attached binaries accept only existence checks.
pub fn condition_to_sql(
    field: &FieldDef,
    table: &crate::query::TableSQL,
    field_expr: &str,
    operator: &str,
    value: &crate::domains::CondValue,
) -> OdooResult<SQL> {
    let is_in = matches!(operator, "in" | "not in");
    let items = value.as_value_list();
    let only_false = !items.is_empty() && items.iter().all(|item| matches!(item, Value::Bool(false) | Value::Null));
    if field_expr != field.name || (!is_attachment(field) && is_in && only_false) {
        return base_condition_to_sql(field, table, field_expr, operator, value);
    }
    if is_attachment(field) && is_in && only_false {
        let model = table.model().ok_or_else(|| {
            OdooError::internal(format!("cannot generate SQL for {} without a model", field.display_name()))
        })?;
        return SQL::format(
            "%sEXISTS (SELECT 1 FROM ir_attachment WHERE res_model = %s AND res_field = %s AND res_id = %s)",
            [
                SqlArg::Sql(if operator == "in" { SQL::new("NOT ")? } else { SQL::new("")? }),
                SqlArg::Value(Value::from(model.model_name())),
                SqlArg::Value(Value::from(field.name.as_str())),
                SqlArg::Sql(table.id()?),
            ],
        );
    }
    Err(OdooError::internal("Binary field, accepts only existence check; skipping domain"))
}

fn base_to_sql(field: &FieldDef, table: &crate::query::TableSQL) -> OdooResult<SQL> {
    let _ = (field, table);
    todo!("TODO(port): fields.py:1357 Field.to_sql base (units orm-fields-1/orm-search)")
}

fn base_condition_to_sql(
    field: &FieldDef,
    table: &crate::query::TableSQL,
    field_expr: &str,
    operator: &str,
    value: &crate::domains::CondValue,
) -> OdooResult<SQL> {
    let _ = (field, table, field_expr, operator, value);
    todo!("TODO(port): fields.py Field.condition_to_sql base (unit orm-search)")
}

// ---------------------------------------------------------------------------
// Image (fields_binary.py:279)
// ---------------------------------------------------------------------------

/// The `max_width` of an `Image` field (default `0`, no limit).
pub fn max_width(field: &FieldDef) -> i64 {
    match &field.args {
        FieldArgs::Image { max_width, .. } => max_width.unwrap_or(0),
        _ => 0,
    }
}

/// The `max_height` of an `Image` field (default `0`, no limit).
pub fn max_height(field: &FieldDef) -> i64 {
    match &field.args {
        FieldArgs::Image { max_height, .. } => max_height.unwrap_or(0),
        _ => 0,
    }
}

/// The `verify_resolution` of an `Image` field (default `True`).
pub fn verify_resolution(field: &FieldDef) -> bool {
    match &field.args {
        FieldArgs::Image { verify_resolution, .. } => verify_resolution.unwrap_or(true),
        _ => false,
    }
}

/// `Image.setup(model)` (fields_binary.py:300): warn when the model does not
/// log access (the resizes are stored in `ir.attachment`).
pub fn setup(field: &FieldDef, model: &Records) {
    if !model.class().is_abstract() && !model.class().log_access() {
        log::warn!("Image field {} requires the model to have _log_access = True", field.display_name());
    }
}

/// `Image.create(record_values)` (fields_binary.py:305): process the images,
/// then create the attachments with the processed values.
pub async fn image_create(field: &FieldDef, record_values: &[(Records, Value)]) -> OdooResult<()> {
    let mut new_record_values = Vec::new();
    for (record, value) in record_values {
        let new_value = image_process_field(field, value, record.env()).await?;
        new_record_values.push((record.clone(), new_value.clone()));
        // when setting related image field, keep the unprocessed image in
        // cache to let the inverse method use the original image; the image
        // will be resized once the inverse has been applied
        let to_cache = if field.related.is_some() { value.clone() } else { new_value };
        let cache_value = convert_to_cache(field, &to_cache, record, true).await?;
        update_cache(field, record, cache_value, false).await?;
    }
    create(field, &new_record_values).await
}

/// `Image.write(records, value)` (fields_binary.py:317).
pub async fn image_write(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    let new_value = match image_process_field(field, value, records.env()).await {
        Ok(new_value) => new_value,
        Err(err) if matches!(err.exception_type(), "UserError" | "RuntimeError") => {
            if !records.ids().iter().any(|id| id.is_truthy()) {
                // Some crap is assigned to a new record. This can happen in an
                // onchange, where the client sends the "bin size" value of the
                // field instead of its full value (this saves bandwidth). In
                // this case, we simply don't assign the field: its value will
                // be taken from the records' origin.
                return Ok(());
            }
            return Err(err);
        }
        Err(err) => return Err(err),
    };
    write(field, records, &new_value).await?;
    // cache_value = self.convert_to_cache(value if self.related else new_value, records)
    let to_cache = if field.related.is_some() { value.clone() } else { new_value };
    let cache_value = convert_to_cache(field, &to_cache, records, true).await?;
    update_cache(field, records, cache_value, true).await
}

/// `Image._inverse_related(records)` (fields_binary.py:334): fix the cache
/// with the resized value after the inverse of a related field has been
/// applied.
pub async fn inverse_related(field: &FieldDef, records: &Records) -> OdooResult<()> {
    let _ = (field, records);
    todo!("TODO(port): fields_binary.py:334 uses Field._inverse_related and Field._update_cache (unit orm-records)")
}

/// `Image._image_process(value, env)` (fields_binary.py:344): resize the image
/// according to `max_width` / `max_height` / `verify_resolution`.
pub async fn image_process_field(field: &FieldDef, value: &Value, env: &Environment) -> OdooResult<Value> {
    let no_resize = max_width(field) == 0 && max_height(field) == 0;
    let related_matches = match related_image_field(field, env) {
        Some(related) => max_width(field) == max_width(&related) && max_height(field) == max_height(&related),
        None => false,
    };
    if field.readonly == Some(true) && (no_resize || related_matches) {
        // no need to process images for computed fields, or related fields
        return Ok(value.clone());
    }
    let data = convert_to_cache(field, value, &env.model(&field.model_name), true).await?;
    let img = binary_content(&data).unwrap_or_default().to_vec();

    if !data.is_null() && odoo_tools::mimetypes::guess_mimetype(&img, "") == "image/webp" {
        if no_resize {
            return Ok(data);
        }
        // Fetch resized version.
        let attachment = env.model("ir.attachment");
        let checksum = ret_value(
            attachment.call("_compute_checksum", &[data.clone()], &Object::new()).await?,
            "_compute_checksum",
        )?;
        let origins = ret_records(
            attachment
                .call("search", &[v!([v!(["id", "!=", false]), v!(["checksum", "=", checksum])])], &Object::new())
                .await?,
            "search",
        )?;
        let origin_ids = origins.int_ids()?;
        let resized_domain = v!([
            v!(["id", "!=", false]),
            v!(["res_model", "=", "ir.attachment"]),
            v!(["res_id", "in", origin_ids]),
            v!(["description", "=", format!("resize: {}", max_width(field).max(max_height(field)))]),
        ]);
        let resized = ret_records(
            attachment.sudo(true).call("search", &[resized_domain], &vals! {"limit": 1}).await?,
            "search",
        )?;
        if !resized.is_empty() {
            // Fallback on non-resized image (value).
            let first = resized.iter().next().expect("non-empty recordset");
            let raw = first.get("raw").await?;
            return Ok(if raw.is_null() { data } else { raw });
        }
        return Ok(data);
    }

    // delay import of image_process until this point
    let processed = odoo_tools::image::image_process(
        &img,
        (max_width(field) as u32, max_height(field) as u32),
        verify_resolution(field),
        0,
        false,
        "",
        None,
        "",
        0,
    )?;
    Ok(match processed {
        Some(content) if !content.is_empty() => Value::Binary(content),
        _ => Value::Bool(false),
    })
}

/// The related field of an `Image` field, when it is an `Image` too (Python:
/// `self.related_field`, resolved at setup).
fn related_image_field(field: &FieldDef, env: &Environment) -> Option<FieldDef> {
    let related = field.related.as_deref()?;
    let target = related.split('.').next_back()?;
    let class = env.registry().get_model(&field.model_name).ok()?;
    let target_field = class.field(target)?.clone();
    if matches!(target_field.ty, FieldType::Image) {
        Some(target_field)
    } else {
        None
    }
}

/// `Image._process_related(value, env)` (fields_binary.py:389): resize the
/// related value before saving it on self.
pub async fn process_related(field: &FieldDef, value: &Value, env: &Environment) -> OdooResult<Value> {
    // super()._process_related(value, env) — fields.py:795, unit orm-fields-1
    let _ = (field, value, env);
    todo!("TODO(port): fields_binary.py:392 uses Field._process_related base (unit orm-fields-1)")
}

// ---------------------------------------------------------------------------
// BinaryValueAttachment (fields_binary.py:399)
// ---------------------------------------------------------------------------

/// A lazy binary value that uses an attachment's `raw` field as contents.
///
/// A Binary field that stores the data in attachments uses this class in its
/// cache in Python. Once we request the content, the `raw` field is computed
/// and returns another `BinaryValue`. The port keeps the attachment recordset
/// and reads the fields at access time; it travels through a `Value` with
/// [`BinaryValueAttachment::to_value`].
pub struct BinaryValueAttachment {
    /// The `ir.attachment` record (one record, as superuser).
    attachment: Records,
    /// `self.__checksum`: the checksum at construction time, checked against
    /// the attachment's on every access.
    checksum: String,
}

impl BinaryValueAttachment {
    /// `BinaryValueAttachment(attachment)`.
    pub async fn new(attachment: Records) -> OdooResult<BinaryValueAttachment> {
        if attachment.model_name() != "ir.attachment" || attachment.len() != 1 {
            return Err(OdooError::internal(
                "assertion failed: attachment._name == 'ir.attachment' and len(attachment) == 1",
            ));
        }
        if !attachment.env().su() {
            return Err(OdooError::internal("assertion failed: attachment.env.su"));
        }
        let checksum = attachment.get("checksum").await?;
        let checksum = checksum.as_str().unwrap_or_default().to_string();
        Ok(BinaryValueAttachment { attachment, checksum })
    }

    /// Build the value from an already-fetched attachment record and its
    /// checksum.
    pub fn from_record(attachment: Records, checksum: String) -> BinaryValueAttachment {
        BinaryValueAttachment { attachment, checksum }
    }

    /// `_check_concurrent_modification`: assert the attachment was not
    /// modified when accessing it from a Binary field.
    async fn check_concurrent_modification(&self) -> OdooResult<()> {
        let checksum = self.attachment.get("checksum").await?;
        if checksum.as_str() != Some(self.checksum.as_str()) {
            return Err(OdooError::internal("Attachment modified when accessing it from a Binary field"));
        }
        Ok(())
    }

    /// The attachment record the value is backed by.
    pub fn attachment(&self) -> &Records {
        &self.attachment
    }

    /// The `content` property: the attachment's `raw` value.
    pub async fn content(&self) -> OdooResult<Vec<u8>> {
        self.check_concurrent_modification().await?;
        let raw = self.attachment.get("raw").await?;
        Ok(binary_content(&raw).unwrap_or_default().to_vec())
    }

    /// The `filename` property: the attachment name, unless it is the field
    /// name.
    pub async fn filename(&self) -> OdooResult<String> {
        self.check_concurrent_modification().await?;
        let name = self.attachment.get("name").await?;
        let name = name.as_str().unwrap_or_default();
        let field_name = self.attachment.get("res_field").await?;
        let field_name = field_name.as_str().unwrap_or_default();
        Ok(if name != field_name { name.to_string() } else { String::new() })
    }

    /// The `mimetype` property.
    pub async fn mimetype(&self) -> OdooResult<String> {
        self.check_concurrent_modification().await?;
        let mimetype = self.attachment.get("mimetype").await?;
        Ok(mimetype.as_str().unwrap_or_default().to_string())
    }

    /// The `size` property: `file_size`, falling back on the raw content.
    pub async fn size(&self) -> OdooResult<usize> {
        self.check_concurrent_modification().await?;
        let file_size = self.attachment.get("file_size").await?;
        if let Some(size) = file_size.as_i64() {
            return Ok(size as usize);
        }
        Ok(self.content().await?.len())
    }

    /// The `checksum` property.
    pub fn checksum(&self) -> &str {
        &self.checksum
    }

    /// The `open()` method: the raw content as bytes.
    pub async fn open(&self) -> OdooResult<Vec<u8>> {
        self.content().await
    }

    /// The `Value` the value travels in within the field cache: the raw
    /// content, plus the filename when there is one.
    pub async fn to_value(&self) -> OdooResult<Value> {
        let content = self.content().await?;
        let filename = self.filename().await?;
        Ok(binary_value(content, &filename))
    }
}

impl std::fmt::Display for BinaryValueAttachment {
    /// `__repr__`: `BinaryValueAttachment(id=...)`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let id = self.attachment.ids().first().and_then(|id| id.as_i64());
        write!(f, "BinaryValueAttachment(id={})", id.map(|id| id.to_string()).unwrap_or_else(|| "None".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::identifiers::Id;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    fn setup() -> (Environment, Records, FieldDef) {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("id".into(), FieldDef::id());
        partner.fields.insert("image".into(), FieldDef::binary("image"));
        registry.set_model("res.partner", Arc::new(partner));
        let env = Environment::detached(Arc::new(registry));
        let class = env.registry().get_model("res.partner").unwrap();
        let recs = Records::new(env.clone(), class, Vec::<Id>::new());
        let mut field = FieldDef::binary("image");
        field.setup_attrs("res.partner", "image");
        (env, recs, field)
    }

    #[test]
    fn test_binary_cache_value_shapes() {
        // a BinaryValue with no filename is a plain Binary value
        let value = binary_value(b"hello", "");
        assert_eq!(value, Value::Binary(b"hello".to_vec()));
        assert_eq!(binary_filename(&value), "");
        assert_eq!(binary_content(&value), Some(b"hello".as_slice()));
        // with a filename it is an object
        let value = binary_value(b"hello", "greeting.txt");
        assert_eq!(value.str("filename").unwrap(), "greeting.txt");
        assert_eq!(value.binary("content").unwrap(), b"hello");
        assert_eq!(binary_filename(&value), "greeting.txt");
        assert!(binary_is_truthy(&value));
        // the empty binary is falsy
        assert!(!binary_is_truthy(&binary_value(Vec::<u8>::new(), "")));
        assert!(!binary_is_truthy(&null));
    }

    #[test]
    fn test_base64_roundtrip() {
        // "hello" encoded as base64 (fields_binary.py:92)
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert!(base64_decode("not base64!").is_err());
    }

    #[tokio::test]
    async fn test_convert_to_cache() {
        let (_env, recs, field) = setup();
        // falsy values give None (fields_binary.py:86)
        assert_eq!(convert_to_cache(&field, &null, &recs, true).await.unwrap(), null);
        assert_eq!(convert_to_cache(&field, &Value::Bool(false), &recs, true).await.unwrap(), null);
        assert_eq!(convert_to_cache(&field, &empty_binary_value(), &recs, true).await.unwrap(), null);
        // a string is base64 decoded (fields_binary.py:92)
        assert_eq!(
            convert_to_cache(&field, &Value::from("aGVsbG8="), &recs, true).await.unwrap(),
            Value::Binary(b"hello".to_vec())
        );
        // an invalid base64 string is refused
        assert!(convert_to_cache(&field, &Value::from("not base64!"), &recs, true).await.is_err());
        // a Binary cache value is kept as is
        assert_eq!(
            convert_to_cache(&field, &Value::Binary(b"raw".to_vec()), &recs, true).await.unwrap(),
            Value::Binary(b"raw".to_vec())
        );
        // {filename, content} keeps the filename (fields_binary.py:94)
        let value = convert_to_cache(&field, &v!({"filename": "f.txt", "content": "aGVsbG8="}), &recs, true).await.unwrap();
        assert_eq!(binary_filename(&value), "f.txt");
        assert_eq!(binary_content(&value), Some(b"hello".as_slice()));
        // {filename} without content is refused on an empty recordset
        let err = convert_to_cache(&field, &v!({"filename": "f.txt"}), &recs, true).await.unwrap_err();
        assert!(err.to_string().contains("missing 'content'"), "{err}");
        // Python refuses raw bytes ("use BinaryValue instead") to catch
        // base64-encoded writes; the port cannot distinguish bytes from an
        // already-cached BinaryValue, so a Value::Binary passes through as a
        // binary value (see the status file)
        let value = convert_to_cache(&field, &Value::Binary(b"x".to_vec()), &recs, true).await.unwrap();
        assert_eq!(binary_content(&value), Some(b"x".as_slice()));
    }

    #[tokio::test]
    async fn test_convert_to_column() {
        let (_env, recs, field) = setup();
        // falsy → NULL (fields_binary.py:72)
        assert_eq!(convert_to_column(&field, &null, &recs, true).await.unwrap(), null);
        assert_eq!(convert_to_column(&field, &Value::Bool(false), &recs, true).await.unwrap(), null);
        // base64 string decoded to bytes (psycopg2.Binary)
        assert_eq!(
            convert_to_column(&field, &Value::from("aGVsbG8="), &recs, true).await.unwrap(),
            Value::Binary(b"hello".to_vec())
        );
        // an empty content gives NULL
        assert_eq!(convert_to_column(&field, &Value::from(""), &recs, true).await.unwrap(), null);
    }

    #[tokio::test]
    async fn test_convert_to_record_and_write() {
        let (_env, recs, field) = setup();
        // convert_to_record: the value or EMPTY_BINARY (fields_binary.py:128)
        let value = convert_to_record(&field, &null, &recs).await.unwrap();
        assert_eq!(binary_content(&value), Some([].as_slice()));
        let value = convert_to_record(&field, &Value::Binary(b"x".to_vec()), &recs).await.unwrap();
        assert_eq!(binary_content(&value), Some(b"x".as_slice()));
        // convert_to_write: the cache value or False (fields_binary.py:131)
        assert_eq!(
            convert_to_write(&field, &Value::from("aGVsbG8="), &recs).await.unwrap(),
            Value::Binary(b"hello".to_vec())
        );
        assert_eq!(convert_to_write(&field, &null, &recs).await.unwrap(), Value::Bool(false));
    }

    #[tokio::test]
    async fn test_convert_to_read() {
        let (_env, recs, field) = setup();
        // falsy → False
        assert_eq!(convert_to_read(&field, &null, &recs, true).await.unwrap(), Value::Bool(false));
        // {filename, content, size}, the empty filename removed
        // (fields_binary.py:134)
        let value = convert_to_read(&field, &binary_value(b"hello", "greeting.txt"), &recs, true).await.unwrap();
        assert_eq!(value.str("filename").unwrap(), "greeting.txt");
        assert_eq!(value.str("content").unwrap(), "aGVsbG8=");
        assert_eq!(value.int("size").unwrap(), 5);
        // an unnamed value has no filename key
        let value = convert_to_read(&field, &Value::Binary(b"hello".to_vec()), &recs, true).await.unwrap();
        assert!(value.get("filename").is_none());
        assert_eq!(value.str("content").unwrap(), "aGVsbG8=");
        // a filename equal to the field name is removed too
        let value = convert_to_read(&field, &binary_value(b"hello", "image"), &recs, true).await.unwrap();
        assert!(value.get("filename").is_none());
    }

    #[tokio::test]
    async fn test_convert_to_export() {
        let (_env, recs, field) = setup();
        // the value as base64 (fields_binary.py:125)
        assert_eq!(
            convert_to_export(&field, &Value::Binary(b"hello".to_vec()), &recs).await.unwrap(),
            Value::from("aGVsbG8=")
        );
        assert_eq!(convert_to_export(&field, &null, &recs).await.unwrap(), Value::from(""));
    }

    #[test]
    fn test_description_helpers() {
        let (_env, _recs, field) = setup();
        assert_eq!(description_attachment(&field), Some(true));
        assert!(!description_groupable(&field));
        assert!(!description_sortable(&field));
        // attachment=false: a bytea column
        let field = FieldDef::binary("image").attachment(false);
        assert_eq!(description_attachment(&field), Some(false));
        assert!(field.column_type().is_some());
    }

    #[test]
    fn test_image_parameters() {
        // the Image defaults (fields_binary.py:296)
        let mut field = FieldDef::image("image_1920");
        field.setup_attrs("res.partner", "image_1920");
        assert_eq!(max_width(&field), 0);
        assert_eq!(max_height(&field), 0);
        assert!(verify_resolution(&field));
        let field = FieldDef::image("image_1920").image_option("max_width", 1920).image_option("max_height", 1920);
        assert_eq!(max_width(&field), 1920);
        assert_eq!(max_height(&field), 1920);
        let field = FieldDef::image("x").verify_resolution(false);
        assert!(!verify_resolution(&field));
    }

    #[test]
    fn test_image_process_resizes() {
        // Image._image_process resizes through odoo_tools::image::image_process
        // (fields_binary.py:384): the tool keeps the aspect ratio within the
        // limits.
        let png = png_bytes();
        let processed = odoo_tools::image::image_process(&png, (16, 16), false, 0, false, "", None, "", 0)
            .expect("image_process")
            .expect("some content");
        assert!(!processed.is_empty());
        // the result is a valid image
        odoo_tools::image::binary_to_image(&processed).expect("valid image");
    }

    /// A 1x1 red PNG.
    fn png_bytes() -> Vec<u8> {
        const PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00,
            0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00,
            0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18,
            0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        PNG.to_vec()
    }

    #[tokio::test]
    async fn test_image_process_field_passthrough() {
        // a readonly image field without limits is not processed
        // (fields_binary.py:346)
        let (_env, recs, mut field) = setup();
        field.ty = FieldType::Image;
        field.args = FieldArgs::Image {
            attachment: None,
            max_width: Some(0),
            max_height: Some(0),
            verify_resolution: Some(false),
        };
        field.readonly = Some(true);
        let value = Value::Binary(b"anything".to_vec());
        let result = image_process_field(&field, &value, recs.env()).await.unwrap();
        assert_eq!(result, value);
    }
}
