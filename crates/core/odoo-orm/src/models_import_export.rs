//! Port of `odoo/orm/models.py` lines 118-159, 711-1297 and 6593-6627 — the
//! import/export machinery of `BaseModel`: `fix_import_export_id_paths`,
//! `to_record_ids`, `_export_rows`, `export_data`, `load`,
//! `_extract_records` and `_convert_records`, plus the `itemgetter_tuple` and
//! `get_columns_from_sql_diagnostics` helpers they call (unit: orm-access).
//!
//! The exports walk the records field by field and serialize every value in
//! the import-compatible shape; the import (`load`) extracts record dicts
//! from the data matrix and hands them to `_load_records` (unit orm-crud)
//! through a batched savepoint flow. The field reads (`read`, `fetch`) and
//! the search (`search`) are wired from units orm-read / orm-search; what
//! stays unported is at the base-addon boundary (`ir.fields.converter`
//! returns a callable, `to_record_ids` iterates arbitrary Python values).

use std::collections::HashSet;
use std::sync::Arc;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use odoo::prelude::*;
use odoo::sql_db::{Cursor, Savepoint};
use odoo::SqlError;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};
use regex::Regex;

use crate::fields::{BoxedFieldFuture, FieldDef, FieldType};
use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::records::Records;

/// The key of the per-cursor properties export cache
/// (`self.env.cr.cache['export_properties_cache']`, models.py:725).
const EXPORT_PROPERTIES_CACHE: &str = "export_properties_cache";

/// `fix_import_export_id_paths(fieldname)` (models.py:138): fix the id fields
/// in import and exports, and split field paths on '/'.
pub fn fix_import_export_id_paths(fieldname: &str) -> Vec<String> {
    static REGEX_DB_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"([^/])\.id").unwrap());
    static REGEX_EXTERNAL_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"([^/]):id").unwrap());
    let fixed_db_id = REGEX_DB_ID.replace_all(fieldname, "${1}/.id").into_owned();
    let fixed_external_id = REGEX_EXTERNAL_ID.replace_all(&fixed_db_id, "${1}/id").into_owned();
    fixed_external_id.split('/').map(str::to_string).collect()
}

/// `to_record_ids(arg)` (models.py:152): return the record ids of ``arg``,
/// which may be a recordset, an integer or a list of integers.
///
/// The recordset cannot travel in a `Value` (contract §6): the recordset arm
/// of Python is [`Records::to_record_ids`].
pub fn to_record_ids(arg: &Value) -> Vec<i64> {
    match arg {
        // Python: `elif isinstance(arg, int): return [arg] if arg else []`
        Value::Int(n) if *n != 0 => vec![*n],
        Value::Int(_) => Vec::new(),
        // Python: `else: return [id_ for id_ in arg if id_]`
        value @ (Value::Array(_) | Value::Tuple(_)) => value
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter(|id| id.is_truthy())
            .filter_map(Value::to_i64)
            .collect(),
        // Python iterates any other iterable (a string would give its
        // characters); the port only accepts the id shapes above.
        other => {
            let _ = other;
            todo!("TODO(port): models.py:159 to_record_ids on a non-id value (Python would iterate it)")
        }
    }
}

/// `itemgetter_tuple(items)` (models.py:6593): pick the given indexes of a
/// row, as the fixed-size tuple Python's helper builds. A missing cell is
/// Python's `IndexError`.
fn itemgetter_tuple(row: &[Value], indices: &[usize]) -> OdooResult<Vec<Value>> {
    indices
        .iter()
        .map(|&index| {
            row.get(index)
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("list index out of range ({index})")))
        })
        .collect()
}

/// `get_columns_from_sql_diagnostics(cr, diagnostics, *, check_registry=False)`
/// (models.py:6604): given the diagnostics of an error, return the affected
/// column names by the constraint. Return an empty list if we cannot
/// determine the columns.
pub async fn get_columns_from_sql_diagnostics(
    cr: &Cursor,
    diagnostics: &SqlError,
    check_registry: bool,
) -> OdooResult<Vec<String>> {
    if let Some(column) = &diagnostics.column_name {
        return Ok(vec![column.clone()]);
    }
    if !check_registry {
        return Ok(Vec::new());
    }
    let sql = SQL::format(
        "SELECT\n            ARRAY(\n                SELECT attname FROM pg_attribute\n                \
         WHERE attrelid = conrelid\n                AND attnum = ANY(conkey)\n            ) as \"columns\"\n        \
         FROM pg_constraint\n        JOIN pg_class t ON t.oid = conrelid\n        WHERE conname = %s\n        \
         AND t.relname = %s\n            AND t.relnamespace = current_schema::regnamespace",
        [
            SqlArg::Value(diagnostics.constraint_name.clone().map(Value::from).unwrap_or(null)),
            SqlArg::Value(diagnostics.table_name.clone().map(Value::from).unwrap_or(null)),
        ],
    )?;
    let columns = cr.fetchone_sql(&sql).await?;
    // Python: `return columns[0] if columns else []`
    let Some(row) = columns else { return Ok(Vec::new()) };
    let Some(Value::Array(items)) = row.into_iter().next() else { return Ok(Vec::new()) };
    Ok(items.iter().map(|value| value.as_str().unwrap_or_default().to_string()).collect())
}

impl Records {
    /// `to_record_ids(recordset)` — the `isinstance(arg, BaseModel): return
    /// arg.ids` arm of [`to_record_ids`] (Python's `ids` property, the
    /// origin ids of the records).
    pub fn to_record_ids(&self) -> Vec<i64> {
        self.origin_ids().iter().filter_map(Id::as_i64).collect()
    }

    //
    // The per-cursor properties export cache (models.py:724-727). Python
    // keeps `defaultdict(dict)` keyed by the field objects, with entries
    // `[property_type, {record_id: value}]`; the port keys the cache by
    // `model.field` and keeps `{"type": ..., "comodel": ..., "by_id":
    // {id: value}}` objects (the cached recordsets of Python are stored as
    // ids, contract §6).
    //

    /// The properties export cache of the cursor, as a copy.
    fn export_properties_cache(&self) -> Object {
        self.env()
            .cr()
            .cache
            .lock()
            .expect("cursor cache lock")
            .get(EXPORT_PROPERTIES_CACHE)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    /// Write the properties export cache of the cursor back.
    fn set_export_properties_cache(&self, cache: Object) {
        self.env()
            .cr()
            .cache
            .lock()
            .expect("cursor cache lock")
            .insert(EXPORT_PROPERTIES_CACHE.to_string(), Value::Object(cache));
    }

    /// Drop the properties export cache of the cursor (models.py:920).
    fn pop_export_properties_cache(&self) {
        self.env()
            .cr()
            .cache
            .lock()
            .expect("cursor cache lock")
            .remove(EXPORT_PROPERTIES_CACHE);
    }

    /// `_export_rows(fields, *, _is_toplevel_call=True)` (models.py:711):
    /// export fields of the records in ``self``.
    ///
    /// ``fields`` is the list of field paths to traverse (each path a list of
    /// field names, as `fix_import_export_id_paths` builds). Returns the list
    /// of lists of corresponding values.
    pub fn export_rows<'a>(
        &'a self,
        fields: &'a [Vec<String>],
        is_toplevel_call: bool,
    ) -> BoxedFieldFuture<'a, Vec<Vec<Value>>> {
        // Box::pin cuts the async cycle: the relational fields recurse into
        // `export_rows` for their subfields.
        Box::pin(self.export_rows_inner(fields, is_toplevel_call))
    }

    async fn export_rows_inner(&self, fields: &[Vec<String>], is_toplevel_call: bool) -> OdooResult<Vec<Vec<Value>>> {
        let import_compatible = self
            .env()
            .context()
            .get("import_compat")
            .map(Value::is_truthy)
            .unwrap_or(true);
        let mut lines: Vec<Vec<Value>> = Vec::new();

        // the properties cache: fresh at the toplevel call, read from the
        // cursor when recursing (models.py:723-727)
        let mut cache_properties = if is_toplevel_call {
            self.set_export_properties_cache(Object::new());
            Object::new()
        } else {
            self.export_properties_cache()
        };

        if is_toplevel_call {
            fetch_fields(self, fields, &mut cache_properties).await?;
        }

        for record in self.iter() {
            // main line of record, initially empty. Python mutates the line
            // in place inside `lines`; the port keeps `current` locally and
            // writes it back at the record's index (sub-lines of relational
            // fields are appended after it).
            let line_index = lines.len();
            let mut current = vec![v!(""); fields.len()];
            lines.push(current.clone());

            // list of primary fields followed by secondary field(s)
            let mut primary_done: Vec<String> = Vec::new();

            // process column by column
            for (i, path) in fields.iter().enumerate() {
                if path.is_empty() {
                    continue;
                }
                let name = &path[0];
                if primary_done.contains(name) {
                    continue;
                }

                if name == ".id" {
                    // Python: `str(record.id)` — a new id has no database id
                    // (Python's `record.id` is `False` then)
                    current[i] = Value::from(match record.id()? {
                        Id::Db(id) => id.to_string(),
                        Id::New(_) => "False".to_string(),
                    });
                } else if name == "id" {
                    // Python: `(record._name, record.id)` — the tuple is
                    // replaced by the xid at the toplevel pass below
                    let id = match record.id()? {
                        Id::Db(id) => Value::from(id),
                        Id::New(_) => Value::Bool(false),
                    };
                    current[i] = Value::Tuple(vec![Value::from(record.model_name()), id]);
                } else {
                    let mut value_recs: Option<Records> = None;
                    let field: FieldDef;
                    let field_type: String;
                    let value: Value;

                    // Python: `fname, __, lang = name.partition('@')`
                    let (fname, lang) = match name.split_once('@') {
                        Some((fname, lang)) => (fname.to_string(), Some(lang.to_string())),
                        None => (name.clone(), None),
                    };
                    if fname.contains('.') {
                        // Properties field: the value comes from the cache
                        // filled by `fetch_fields` (models.py:836-840)
                        let (fname, prop_name) = match fname.split_once('.') {
                            Some(pair) => pair,
                            None => (fname.as_str(), ""),
                        };
                        field = record.class().get_field(fname)?.clone();
                        let entry = cache_properties
                            .get(&format!("{}.{}", record.model_name(), fname))
                            .and_then(Value::as_object);
                        // Python: `cache_properties[field].get(prop_name, ('char', None))`
                        let (cached_type, cached_value) = match entry.and_then(|entry| entry.get(prop_name)) {
                            Some(Value::Object(prop)) => (
                                prop.get("type").and_then(Value::as_str).unwrap_or("char").to_string(),
                                prop.get("by_id").and_then(Value::as_object).cloned(),
                            ),
                            _ => ("char".to_string(), None),
                        };
                        field_type = cached_type;
                        // Python: `cache_value.get(record.id, '') if cache_value else ''`
                        let id_key = match record.id() {
                            Ok(Id::Db(id)) => id.to_string(),
                            Ok(Id::New(new_id)) => format!("{new_id}"),
                            Err(_) => String::new(),
                        };
                        value = cached_value
                            .and_then(|by_id| by_id.get(&id_key).cloned())
                            .unwrap_or_else(|| v!(""));
                        if matches!(field_type.as_str(), "many2one" | "many2many") {
                            // Python's cache holds recordsets; the port holds
                            // ids (contract §6) and browses them here
                            let comodel = entry
                                .and_then(|entry| entry.get(prop_name))
                                .and_then(Value::as_object)
                                .and_then(|prop| prop.get("comodel"))
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let ids = match value.as_slice() {
                                Some(items) => items
                                    .iter()
                                    .filter(|item| item.is_truthy())
                                    .filter_map(|item| item.idx(0).and_then(Value::as_i64))
                                    .collect::<Vec<_>>(),
                                None => value.to_i64().into_iter().collect::<Vec<_>>(),
                            };
                            value_recs = Some(self.env().model(&comodel).browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>()));
                        }
                    } else {
                        // Normal field
                        field = record.class().get_field(&fname)?.clone();
                        field_type = field.ty.python_name().to_string();
                        if field.is_translated() {
                            // 'check_translations' skips the delayed
                            // translations, which are not reimportable next
                            // to their source (models.py:845-848)
                            let translated = record.with_context(vals! {"check_translations": true});
                            let translated = match &lang {
                                Some(lang) => translated.with_context(vals! {"lang": Value::from(lang.clone())}),
                                None => translated,
                            };
                            value = translated.get(&fname).await?;
                        } else {
                            value = record.get(&fname).await?;
                        }
                        // Python: the record-format value of a relational
                        // field (and of a Reference field — see
                        // fields_reference.rs) is a recordset; the port keeps
                        // the ids in the value (contract §6) and browses them
                        if field.ty.is_relational() {
                            value_recs = Some(record.recs(&fname).await?);
                        } else if field.ty == FieldType::Reference {
                            // the port's record format of a Reference holds
                            // the "model,id" string (fields_reference.rs)
                            if let Some((res_model, res_id)) = crate::fields_reference::reference_parse(&value) {
                                value_recs =
                                    Some(self.env().model(&res_model).browse(vec![Id::Db(res_id)]));
                            }
                        }
                    }

                    // this part could be simpler, but it has to be done this
                    // way in order to reproduce the former behavior
                    let Some(value_recs) = value_recs else {
                        // Python: `if not isinstance(value, BaseModel)`
                        current[i] = field.convert_to_export(&value, &record).await?;
                        continue;
                    };

                    if import_compatible && field_type == "reference" {
                        // Python: `f"{value._name},{value.id}"` — the port's
                        // record format of a Reference already holds it
                        // (empty for a falsy reference)
                        current[i] = if value.is_truthy() { value.clone() } else { v!("") };
                        continue;
                    }

                    primary_done.push(name.clone());
                    // recursively export the fields that follow name; use
                    // 'display_name' where no subfield is exported
                    let fields2: Vec<Vec<String>> = fields
                        .iter()
                        .map(|p| {
                            if !p.is_empty() && &p[0] == name {
                                if p.len() > 1 {
                                    p[1..].to_vec()
                                } else {
                                    vec!["display_name".to_string()]
                                }
                            } else {
                                Vec::new()
                            }
                        })
                        .collect();

                    // in import_compat mode, m2m should always be exported as
                    // a comma-separated list of xids or names in a single cell
                    if import_compatible && field_type == "many2many" {
                        let mut index: Option<usize> = None;
                        let mut subfield: Option<&str> = None;
                        // find out which subfield the user wants & its
                        // location as we might not get it as the first column
                        for candidate in ["id", "name", "display_name"] {
                            if let Some(position) =
                                fields2.iter().position(|p| p.len() == 1 && p[0] == candidate)
                            {
                                index = Some(position);
                                subfield = Some(candidate);
                                break;
                            }
                        }
                        let (subfield, index) = match (subfield, index) {
                            (Some(subfield), Some(index)) => (subfield, index),
                            // not found anything, assume we just want the
                            // display_name in the first column
                            _ => ("display_name", i),
                        };
                        if subfield == "id" {
                            // Python: `[xid for _, xid in value.__ensure_xml_id()]`
                            let pairs = value_recs.ensure_xml_id(false).await?;
                            let xml_ids = pairs
                                .into_iter()
                                .map(|(_, xid)| xid.unwrap_or_default())
                                .collect::<Vec<_>>();
                            current[index] = Value::from(xml_ids.join(","));
                        } else if !value_recs.is_empty() {
                            let names = value_recs.mapped("display_name").await?;
                            let names = names.iter().map(Value::to_string).collect::<Vec<_>>();
                            current[index] = Value::from(names.join(","));
                        } else {
                            current[index] = v!("");
                        }
                        continue;
                    }

                    let lines2 = value_recs.export_rows(&fields2, false).await?;
                    if !lines2.is_empty() {
                        // merge first line with record's main line
                        for (j, val) in lines2[0].iter().enumerate() {
                            // Python: `if val or isinstance(val, (int, float))`
                            if val.is_truthy() || val.is_number() {
                                if let Some(cell) = current.get_mut(j) {
                                    *cell = val.clone();
                                }
                            }
                        }
                        // append the other lines at the end
                        lines.extend(lines2[1..].iter().cloned());
                    } else {
                        current[i] = v!("");
                    }
                }
            }
            // write the record's line back at its place (before any
            // sub-line the relational fields appended)
            lines[line_index] = current;
        }

        // if any xid should be exported, only do so at toplevel
        if is_toplevel_call && fields.iter().any(|f| f.last().map(|last| last == "id").unwrap_or(false)) {
            let mut bymodels: IndexMap<String, Vec<i64>> = IndexMap::new();
            let mut xidmap: IndexMap<(String, i64), Vec<(usize, usize)>> = IndexMap::new();
            // collect all the tuples in "lines" (along with their coordinates)
            for (i, line) in lines.iter().enumerate() {
                for (j, cell) in line.iter().enumerate() {
                    if let Value::Tuple(items) = cell {
                        if let (Some(model), Some(id)) = (items.first().and_then(Value::as_str), items.get(1).and_then(Value::as_i64)) {
                            let entry = bymodels.entry(model.to_string()).or_default();
                            if !entry.contains(&id) {
                                entry.push(id);
                            }
                            xidmap.entry((model.to_string(), id)).or_default().push((i, j));
                        }
                    }
                }
            }
            // for each model, xid-export everything and inject in matrix
            for (model, ids) in bymodels {
                let pairs = self
                    .model(&model)
                    .browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>())
                    .ensure_xml_id(false)
                    .await?;
                for (record, xid) in pairs {
                    let Some(id) = record.id()?.as_i64() else { continue };
                    if let Some(coords) = xidmap.shift_remove(&(model.clone(), id)) {
                        for (i, j) in coords {
                            lines[i][j] = Value::from(xid.clone().unwrap_or_default());
                        }
                    }
                }
            }
            if !xidmap.is_empty() {
                // Python: `assert not xidmap, "failed to export xids for %s"`
                let details = xidmap
                    .iter()
                    .map(|((model, id), _)| format!("{model}:{id}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(OdooError::internal(format!("failed to export xids for {details}")));
            }
        }

        if is_toplevel_call {
            // Python: `self.env.cr.cache.pop('export_properties_cache', None)`
            self.pop_export_properties_cache();
        }

        Ok(lines)
    }

    /// `export_data(fields_to_export)` (models.py:924): export fields for
    /// selected objects. This method is used when exporting data via client
    /// menu. A field path may be suffixed with ``@`` and a language code
    /// (e.g. ``name@fr_FR``) to export the translation of a translated field
    /// in that language, using the same convention as the import.
    pub async fn export_data(&self, fields_to_export: &[String]) -> OdooResult<Object> {
        // Python: `self.env.is_admin() or self.env.user.has_group('base.group_allow_export')`
        let mut allowed = self.env().is_admin().await?;
        if !allowed {
            // `has_group` is a boolean-returning method of the base addon's
            // res.users; called dynamically like every model method
            allowed = match self.env().user().call("has_group", &[v!("base.group_allow_export")], &Object::new()).await? {
                Ret::Value(value) => value.is_truthy(),
                _ => return Err(OdooError::internal("has_group did not return a value")),
            };
        }
        if !allowed {
            return Err(OdooError::user(
                "You don't have the rights to export data. Please contact an Administrator.",
            ));
        }
        let fields = fields_to_export.iter().map(|f| fix_import_export_id_paths(f)).collect::<Vec<_>>();
        let rows = self.export_rows(&fields, true).await?;
        let mut result = Object::new();
        result.insert("datas".to_string(), Value::from_vec(rows));
        Ok(result)
    }

    /// `load(fields, data)` (models.py:943): attempt to load the data matrix,
    /// and return a list of ids (or ``False`` if there was an error and no id
    /// could be generated) and a list of messages.
    ///
    /// The ids are those of the records created and saved (in database), in
    /// the same order they were extracted from the file. They can be passed
    /// directly to `read`.
    pub async fn load(&self, fields: &[String], data: &[Vec<Value>]) -> OdooResult<Object> {
        // determine values of mode, current_module and noupdate
        let mode = self
            .env()
            .context()
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("init")
            .to_string();
        let current_module = self
            .env()
            .context()
            .get("module")
            .and_then(Value::as_str)
            .unwrap_or("__import__")
            .to_string();
        let noupdate = self.env().context().get("noupdate").map(Value::is_truthy).unwrap_or(false);
        // add current module in context for the conversion of xml ids
        let self_ = self.with_context(vals! {"_import_current_module": Value::from(current_module.clone())});

        let cr = self_.env().cr().clone();
        // Python: `savepoint = cr.savepoint()`
        let mut savepoint = cr.savepoint(true).await?;

        let fields = fields.iter().map(|f| fix_import_export_id_paths(f)).collect::<Vec<_>>();

        // list of (xid, vals, info) for records to be created in batch
        let mut batch: Vec<(Option<String>, Object, Object)> = Vec::new();
        let mut batch_xml_ids: HashSet<String> = HashSet::new();
        // models in which we may have created / modified data, therefore might
        // require flushing in order to name_search: the root model and any o2m
        let mut creatable_models: HashSet<String> = HashSet::new();
        creatable_models.insert(self_.model_name().to_string());
        for field_path in &fields {
            if matches!(field_path.first().map(String::as_str), Some("id") | Some(".id")) {
                continue;
            }
            let mut model_fields = Arc::clone(self_.class());
            for field_name in field_path {
                if field_name == "id" || field_name == ".id" {
                    break;
                }
                // Python: `isinstance(model_fields.get(field_name), One2many)`
                if let Some(field) = model_fields.field(field_name) {
                    if field.ty == FieldType::One2many {
                        let comodel = field.comodel().unwrap_or_default().to_string();
                        creatable_models.insert(comodel.clone());
                        // Python: `model_fields = self.env[comodel]._fields`
                        model_fields = self_.env().registry().get_model(&comodel)?;
                    }
                }
            }
        }

        let update = mode == "update";
        let mut ids = v!([]);
        let mut messages: Vec<Object> = Vec::new();

        // Python: `flush_recordset = self.with_context(import_flush=flush,
        // import_cache=LRU(10000))` — a callable and an LRU cannot travel in
        // the context (contract §6); the extract / convert calls below run on
        // ``self_`` directly (see the status file).

        // TODO: break load's API instead of smuggling via context?
        let limit = match self_.env().context().get("_import_limit") {
            Some(limit) if !limit.is_null() => limit.to_f64().unwrap_or(f64::INFINITY),
            _ => f64::INFINITY,
        };

        let field_paths: Vec<Vec<Option<String>>> = fields
            .iter()
            .map(|path| path.iter().map(|name| Some(name.clone())).collect())
            .collect();
        let mut log_extract = |message: Object| messages.push(message);
        let extracted = self_.extract_records(&field_paths, data, &mut log_extract, limit).await?;

        let mut log_convert = |message: Object| messages.push(message);
        let converted = self_
            .convert_records(extracted, &mut log_convert, &mut savepoint)
            .await?;

        let mut info = vals! {"rows": v!({"to": -1})};
        let import_file = self_.env().context().get("import_file").map(Value::is_truthy).unwrap_or(false);
        let skip_records: Option<Vec<String>> = self_
            .env()
            .context()
            .get("import_skip_records")
            .and_then(Value::as_slice)
            .map(|items| items.iter().map(|item| item.as_str().unwrap_or_default().to_string()).collect());
        for (id, xid, mut record, extras) in converted {
            // Python: `info` is the loop variable — the last extras stay
            info = extras.clone();
            if import_file {
                if let Some(skip_records) = &skip_records {
                    // Python: `any([record.get(field) is None for field in ...])`
                    let has_none = skip_records.iter().any(|field| {
                        record.get(field).map_or(true, |value| value.is_null())
                    });
                    if has_none {
                        continue;
                    }
                }
            }
            if xid.is_truthy() {
                let xid = xid.as_str().unwrap_or_default().to_string();
                let xid = if xid.contains('.') { xid } else { format!("{}.{}", current_module, xid) };
                batch_xml_ids.insert(xid.clone());
                batch.push((Some(xid), record, extras));
            } else {
                if id.is_truthy() {
                    record.insert("id".to_string(), id.clone());
                }
                batch.push((None, record, extras));
            }
        }

        load_flush(
            &self_, &cr, &mut savepoint, &mut batch, &mut batch_xml_ids, &mut ids, &mut messages,
            update, noupdate, &creatable_models, None, None,
        )
        .await?;

        if messages
            .iter()
            .any(|message| message.get("type").and_then(Value::as_str) == Some("error"))
        {
            savepoint.rollback().await?;
            ids = Value::Bool(false);
        }
        savepoint.close(false).await?;

        // Python: `nextrow = info['rows']['to'] + 1; if nextrow < limit: nextrow = 0`
        let to = info
            .get("rows")
            .and_then(|rows| rows.get("to"))
            .and_then(Value::to_i64)
            .unwrap_or(-1);
        let mut nextrow = to + 1;
        if (nextrow as f64) < limit {
            nextrow = 0;
        }
        let mut result = Object::new();
        result.insert("ids".to_string(), ids);
        result.insert(
            "messages".to_string(),
            Value::from_vec(messages.into_iter().map(Value::Object).collect::<Vec<_>>()),
        );
        result.insert("nextrow".to_string(), Value::from(nextrow));
        Ok(result)
    }

    /// `_extract_records(field_paths, data, log=..., limit=inf)`
    /// (models.py:1121): generate record dicts from the data sequence.
    ///
    /// The result maps field names to raw (unconverted, unvalidated) values.
    /// For relational fields, if sub-fields were provided the value is a
    /// list of sub-records. The following sub-fields may be set on the record
    /// (by key):
    ///
    /// * `None` (the port: the empty string) is the display_name for the
    ///   record (to use with name_create/name_search)
    /// * "id" is the External ID for the record
    /// * ".id" is the Database ID for the record
    ///
    /// Python's generator is collected eagerly into the returned list of
    /// `(record, extras)` pairs; ``extras`` is the `{'rows': {'from', 'to'}}`
    /// dict.
    pub fn extract_records<'a>(
        &'a self,
        field_paths: &'a [Vec<Option<String>>],
        data: &'a [Vec<Value>],
        log: &'a mut (dyn FnMut(Object) + Send),
        limit: f64,
    ) -> BoxedFieldFuture<'a, Vec<(Object, Object)>> {
        // Box::pin cuts the async cycle: the relational fields recurse into
        // `extract_records` on their comodel.
        Box::pin(self.extract_records_inner(field_paths, data, log, limit))
    }

    async fn extract_records_inner(
        &self,
        field_paths: &[Vec<Option<String>>],
        data: &[Vec<Value>],
        log: &mut (dyn FnMut(Object) + Send),
        limit: f64,
    ) -> OdooResult<Vec<(Object, Object)>> {
        let fields = self.class();

        // Python: `get_o2m_values` / `get_nono2m_values` — the indexes of the
        // one2many columns, and of all the other ones
        let mut o2m_indices: Vec<usize> = Vec::new();
        let mut nono2m_indices: Vec<usize> = Vec::new();
        for (index, fnames) in field_paths.iter().enumerate() {
            let is_o2m = fnames
                .first()
                .and_then(Option::as_deref)
                .and_then(|name| fields.field(name))
                .is_some_and(|field| field.ty == FieldType::One2many);
            if is_o2m {
                o2m_indices.push(index);
            } else {
                nono2m_indices.push(index);
            }
        }
        let any_truthy = |row: &[Value], indices: &[usize]| -> OdooResult<bool> {
            Ok(itemgetter_tuple(row, indices)?.iter().any(Value::is_truthy))
        };

        // the property definitions (`property_definitions` /
        // `property_columns`)
        let mut property_definitions: IndexMap<String, Value> = IndexMap::new();
        let mut property_columns: IndexMap<String, Vec<String>> = IndexMap::new();
        for fnames in field_paths {
            let Some(fname) = fnames.first().and_then(Option::as_deref) else { continue };
            if !fname.contains('.') {
                if fields.field(fname).is_none() {
                    // Python: `raise ValueError(f'Invalid field name {fname!r}')`
                    return Err(OdooError::internal(format!("Invalid field name {fname:?}")));
                }
                continue;
            }
            // Python: `f_prop_name, property_name = fname.split('.')`
            let Some((f_prop_name, property_name)) = fname.split_once('.') else { continue };
            let is_properties = fields
                .field(f_prop_name)
                .is_some_and(|field| field.ty == FieldType::Properties);
            if !is_properties {
                // Can be .id
                continue;
            }
            // Python: `definition = self.get_property_definition(fname)`; a
            // missing definition raises `ValueError("Property ... doesn't
            // have any definition on ... field")`
            let definition = self.get_property_definition(fname).await?;
            if !definition.is_truthy() {
                // Can happen if someone remove the property, UserError ?
                return Err(OdooError::internal(format!(
                    "Property {property_name:?} doesn't have any definition on {fname:?} field"
                )));
            }
            property_definitions.insert(fname.to_string(), definition);
            property_columns.entry(f_prop_name.to_string()).or_default().push(fname.to_string());
        }

        // m2o fields can't be on multiple lines so don't take it in account
        // for only_o2m_values rows filter, but special-case it later on to
        // be handled with relational fields (as it can have subfields).
        let is_relational = |fname: &str| -> bool {
            fields.field(fname).is_some_and(|field| field.ty.is_relational())
                || property_definitions.get(fname).is_some_and(|definition| {
                    matches!(
                        definition.get("type").and_then(Value::as_str),
                        Some("many2one") | Some("many2many")
                    )
                })
        };

        let mut results: Vec<(Object, Object)> = Vec::new();
        let mut index: usize = 0;
        while index < data.len() && (index as f64) < limit {
            let row = &data[index];

            // copy non-relational fields to record dict. Python may key the
            // record with `None` (the display_name placeholder of the
            // subfields); the port uses the empty string for it.
            let mut record = Object::new();
            for (fnames, value) in field_paths.iter().zip(row.iter()) {
                let key = fnames.first().and_then(Option::as_deref).unwrap_or("").to_string();
                if !is_relational(&key) {
                    record.insert(key, value.clone());
                }
            }

            // Get all following rows which have relational values attached to
            // the current record (no non-relational values)
            let mut record_span: Vec<&[Value]> = Vec::new();
            record_span.push(row);
            for later in &data[index + 1..] {
                if any_truthy(later, &o2m_indices)?
                    && !any_truthy(later, &nono2m_indices)?
                {
                    record_span.push(later);
                } else {
                    break;
                }
            }

            for fnames in field_paths {
                let Some(relfield) = fnames.first().and_then(Option::as_deref) else { continue };
                if !is_relational(relfield) {
                    continue;
                }

                let comodel_name = match property_definitions.get(relfield) {
                    Some(definition) => {
                        definition.get("comodel").and_then(Value::as_str).unwrap_or_default().to_string()
                    }
                    None => fields.get_field(relfield)?.comodel().unwrap_or_default().to_string(),
                };
                let comodel = self.model(&comodel_name);

                // get only cells for this sub-field, should be strictly
                // non-empty, field path [None] is for display_name field
                let mut indices: Vec<usize> = Vec::new();
                let mut subfields: Vec<Vec<Option<String>>> = Vec::new();
                for (path_index, path_fnames) in field_paths.iter().enumerate() {
                    if path_fnames.first().and_then(Option::as_deref) == Some(relfield) {
                        indices.push(path_index);
                        let mut subfield = path_fnames[1..].to_vec();
                        if subfield.is_empty() {
                            subfield.push(None);
                        }
                        subfields.push(subfield);
                    }
                }

                // return all rows which have at least one value for the
                // subfields of relfield
                let mut relfield_data: Vec<Vec<Value>> = Vec::new();
                for span_row in &record_span {
                    let picked = itemgetter_tuple(span_row, &indices)?;
                    if picked.iter().any(Value::is_truthy) {
                        relfield_data.push(picked);
                    }
                }
                // Python: `[subrecord for subrecord, _subinfo in
                // comodel._extract_records(subfields, relfield_data, log=log)]`
                let subs = comodel.extract_records(&subfields, &relfield_data, &mut *log, f64::INFINITY).await?;
                record.insert(
                    relfield.to_string(),
                    Value::from_vec(subs.into_iter().map(|(sub, _)| Value::Object(sub)).collect::<Vec<_>>()),
                );
            }

            // assemble the properties columns
            for (properties_fname, property_indexes_names) in &property_columns {
                let mut properties: Vec<Value> = Vec::new();
                for property_name in property_indexes_names {
                    let value = record
                        .shift_remove(property_name)
                        .unwrap_or(Value::Null);
                    let mut definition = match property_definitions.get(property_name).cloned().unwrap_or_else(|| v!({})) {
                        Value::Object(definition) => definition,
                        _ => Object::new(),
                    };
                    definition.insert("value".to_string(), value);
                    properties.push(Value::Object(definition));
                }
                record.insert(properties_fname.clone(), Value::from_vec(properties));
            }

            // Python: `yield record, {'rows': {'from': index, 'to': index + len(record_span) - 1}}`
            let mut extras = Object::new();
            extras.insert(
                "rows".to_string(),
                v!({"from": index, "to": index + record_span.len() - 1}),
            );
            results.push((record, extras));
            index += record_span.len();
        }

        Ok(results)
    }

    /// `_convert_records(records, *, log, savepoint)` (models.py:1244):
    /// convert records from the source iterable (recursive dicts of strings)
    /// into forms which can be written to the database (via ``self.create``
    /// or ``(ir.model.data)._update``).
    ///
    /// Python's generator is collected eagerly into the returned list of
    /// `(id, xid, record, extras)` quadruplets; ``id`` is the database id
    /// (Python `False` when unknown), ``xid`` the external id (Python
    /// `False` when absent).
    pub async fn convert_records(
        &self,
        records: Vec<(Object, Object)>,
        log: &mut (dyn FnMut(Object) + Send),
        savepoint: &mut Savepoint,
    ) -> OdooResult<Vec<(Value, Value, Object, Object)>> {
        let _ = (records, log, savepoint);
        // Python: `field_names = {name: field.string for name, field in self._fields.items()}`
        let mut field_names: IndexMap<String, String> = IndexMap::new();
        for field in self.class().fields.values() {
            field_names.insert(field.name.clone(), field.string.clone().unwrap_or_default());
        }
        if let Some(_lang) = self.env().lang().await? {
            // Python: `field_names.update(self.env['ir.model.fields'].get_field_string(self._name))`
            // — a base-addon method returning a `{field_name: string}` dict
            match self
                .model("ir.model.fields")
                .call("get_field_string", &[v!(self.model_name())], &Object::new())
                .await?
            {
                Ret::Value(Value::Object(translations)) => {
                    for (name, string) in translations {
                        field_names.insert(name, string.as_str().unwrap_or_default().to_string());
                    }
                }
                _ => return Err(OdooError::internal("get_field_string did not return a dict")),
            }
        }
        let _ = &field_names;

        // Python: `convert = self.env['ir.fields.converter'].for_model(self,
        // savepoint=savepoint)` — the converter is a base-addon model whose
        // `for_model` returns a callable; the port cannot hold it (contract
        // §6), and the whole conversion step is theirs.
        todo!("TODO(port): models.py:1256 uses IrFieldsConverter.for_model (base addon ir.fields.converter)");
        // Python: the loop over `records`, building `(dbid, xid, converted,
        // extras)`:
        //   xid = record.get('id', False)
        //   dbid = int(record['.id']) or the raw value; unknown database
        //         identifiers are logged through `self.search([('id', '=', dbid)])`
        //         (unit orm-search) and reset to False
        //   converted = convert(record, partial(_log, extras, stream_index))
        //   yield dbid, xid, converted, dict(extras, record=stream_index)
    }
}

/// The `flush` closure of `load` (models.py:996): create the records of the
/// batch, first all together in a savepoint, then one by one when the batch
/// failed. ``xml_id`` / ``model`` restrict the flush to a part of the batch.
#[allow(clippy::too_many_arguments)]
async fn load_flush(
    self_: &Records,
    cr: &Cursor,
    savepoint: &mut Savepoint,
    batch: &mut Vec<(Option<String>, Object, Object)>,
    batch_xml_ids: &mut HashSet<String>,
    ids: &mut Value,
    messages: &mut Vec<Object>,
    update: bool,
    noupdate: bool,
    creatable_models: &HashSet<String>,
    xml_id: Option<&str>,
    model: Option<&str>,
) -> OdooResult<()> {
    if batch.is_empty() {
        return Ok(());
    }
    if xml_id.is_some() && model.is_some() {
        // Python: `assert not (xml_id and model), "flush can specify
        // *either* an external id or a model, not both"`
        return Err(OdooError::internal(
            "flush can specify *either* an external id or a model, not both",
        ));
    }
    if let Some(xml_id) = xml_id {
        if !batch_xml_ids.contains(xml_id) && !self_.env().contains_model(xml_id) {
            // Python: `if xml_id not in self.env: return`
            return Ok(());
        }
    }
    if let Some(model) = model {
        if !creatable_models.contains(model) {
            return Ok(());
        }
    }

    let data_list: Vec<Object> = batch
        .iter()
        .map(|(xid, values, info)| {
            let mut data = Object::new();
            data.insert("xml_id".to_string(), xid.clone().map(Value::from).unwrap_or(Value::Bool(false)));
            data.insert("values".to_string(), Value::Object(values.clone()));
            data.insert("info".to_string(), Value::Object(info.clone()));
            data.insert("noupdate".to_string(), Value::from(noupdate));
            data
        })
        .collect();
    batch.clear();
    batch_xml_ids.clear();
    let data_list_value = Value::from_vec(data_list.iter().map(|data| Value::Object(data.clone())).collect::<Vec<_>>());

    // try to create in batch
    let mut global_error_message: Option<Object> = None;
    let mut batch_done = false;
    {
        // Python: `with cr.savepoint():` — rolled back when the block raises
        let mut sp = cr.savepoint(true).await?;
        match self_
            .call("_load_records", &[data_list_value, Value::from(update)], &Object::new())
            .await
        {
            Ok(Ret::Records(recs)) => {
                // Python: `ids.extend(recs.ids)`
                for id in recs.origin_ids() {
                    ids.push(id.as_i64().map(Value::from).unwrap_or(Value::Bool(false)));
                }
                sp.close(false).await?;
                batch_done = true;
            }
            Ok(_) => {
                sp.close(true).await?;
                return Err(OdooError::internal("_load_records did not return a recordset"));
            }
            Err(err) => {
                sp.close(true).await?;
                match err {
                    // Python: `except psycopg2.InternalError` — broken
                    // transaction, exit and hope the source error was already
                    // logged
                    OdooError::Sql(e) if e.kind == odoo::SqlErrorKind::InternalError => {
                        if !messages
                            .iter()
                            .any(|message| message.get("type").and_then(Value::as_str) == Some("error"))
                        {
                            let mut message = data_list
                                .first()
                                .and_then(|data| data.get("info"))
                                .and_then(Value::as_object)
                                .cloned()
                                .unwrap_or_default();
                            message.insert("type".to_string(), v!("error"));
                            message.insert(
                                "message".to_string(),
                                Value::from(format!("Unknown database error: '{}'", e.message)),
                            );
                            messages.push(message);
                        }
                        return Ok(());
                    }
                    // Python: `except UserError as e`
                    err if err.is_user_error() => {
                        let mut message = data_list
                            .first()
                            .and_then(|data| data.get("info"))
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        message.insert("type".to_string(), v!("error"));
                        message.insert("message".to_string(), Value::from(err.to_string()));
                        global_error_message = Some(message);
                    }
                    // Python: `except Exception: pass`
                    _ => {}
                }
            }
        }
    }
    if batch_done {
        return Ok(());
    }

    // try again, this time record by record
    let mut errors: usize = 0;
    for (position, rec_data) in data_list.iter().enumerate() {
        let i = position + 1;
        match self_
            .call(
                "_load_records",
                &[Value::from_vec(vec![Value::Object(rec_data.clone())]), Value::from(update)],
                &Object::new(),
            )
            .await
        {
            Ok(Ret::Records(recs)) => {
                // Python: `cr.flush()  # make sure flush exceptions are raised here`
                cr.flush().await?;
                // Python: `ids.append(rec.id)` — a new id has no database id
                let id = recs.id().ok().and_then(|id| id.as_i64());
                ids.push(id.map(Value::from).unwrap_or(Value::Bool(false)));
            }
            Ok(_) => {
                return Err(OdooError::internal("_load_records did not return a recordset"));
            }
            Err(err) => {
                // Python: `savepoint.rollback()` — the savepoint of `load`
                savepoint.rollback().await?;
                let mut message = rec_data
                    .get("info")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                match err {
                    // Python: `except psycopg2.Warning` — no equivalent in
                    // the port (a SQL warning is not an error), dropped
                    OdooError::Sql(e) => {
                        // Python: `except psycopg2.Error as e` — the message
                        // comes from `self._sql_error_to_message(e)`
                        let pg_error_message = self_._sql_error_to_message(&e).await?;
                        let mut pg_error_info = vals! {"message": pg_error_message};
                        if e.table_name.as_deref() == Some(self_.class().table().as_str()) {
                            let e_fields = get_columns_from_sql_diagnostics(self_.env().cr(), &e, true).await?;
                            if e_fields.len() == 1 {
                                pg_error_info.insert("field".to_string(), Value::from(e_fields[0].clone()));
                            }
                        }
                        message.insert("type".to_string(), v!("error"));
                        for (key, value) in pg_error_info {
                            message.insert(key, value);
                        }
                        messages.push(message);
                        // Failed to write, log to messages, rollback savepoint
                        // (to avoid broken transaction) and keep going
                        errors += 1;
                    }
                    // Python: `except UserError as e`
                    err if err.is_user_error() => {
                        message.insert("type".to_string(), v!("error"));
                        message.insert("message".to_string(), Value::from(err.to_string()));
                        messages.push(message);
                        errors += 1;
                    }
                    // Python: `except Exception as e`
                    err => {
                        log::debug!("Error while loading record");
                        message.insert("type".to_string(), v!("error"));
                        message.insert(
                            "message".to_string(),
                            Value::from(format!(
                                "Unknown error during import: {}: {}",
                                err.exception_type(),
                                err
                            )),
                        );
                        message.insert("moreinfo".to_string(), v!("Resolve other errors first"));
                        messages.push(message);
                        // Failed for some reason, perhaps due to invalid data
                        // supplied, rollback savepoint and keep going
                        errors += 1;
                    }
                }
            }
        }
        if errors >= 10 && (errors as f64 >= i as f64 / 10.0) {
            messages.push(vals! {
                "type": "warning",
                "message": "Found more than 10 errors and more than one error per 10 records, interrupted to avoid showing too many errors.",
            });
            break;
        }
    }
    if errors > 0 {
        if let Some(global_error_message) = global_error_message {
            // If we cannot create the records 1 by 1, we display the error
            // raised when we created the records simultaneously
            let already = messages.iter().any(|message| {
                Value::Object(message.clone()).py_eq(&Value::Object(global_error_message.clone()))
            });
            if !already {
                messages.insert(0, global_error_message);
            }
        }
    }
    Ok(())
}

/// The `fill_properties_cache` closure of `_export_rows` (models.py:729):
/// fill the cache for the ``fname`` properties field. The port keys the cache
/// with `"{model}.{fname}"` and keeps, per property, `{"type": ...,
/// "by_id": {record_id: value}, "comodel": ...}` — the m2o/m2m values are the
/// comodel ids (contract §6), browsed where Python holds recordsets.
async fn fill_properties_cache(
    records: &Records,
    fnames_by_path: &IndexMap<String, Vec<Vec<String>>>,
    fname: &str,
    cache_properties: &mut Object,
) -> OdooResult<()> {
    let cache_key = format!("{}.{}", records.model_name(), fname);
    // Python: `cache_properties_field = cache_properties[records._fields[fname]]`
    let mut cache_properties_field = cache_properties
        .get(&cache_key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    // read properties to have all the logic of Properties.convert_to_read_multi
    for row in records.read(Some(&[fname]), "_classic_read").await? {
        let properties = match row.get(fname).filter(|value| value.is_truthy()) {
            Some(properties) => properties.clone(),
            None => continue,
        };
        let Some(id) = row.get("id").and_then(Value::as_i64) else { continue };
        let id_key = id.to_string();
        for property in properties.as_slice().unwrap_or_default() {
            let current_prop_name = property.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            if !fnames_by_path.contains_key(&format!("{fname}.{current_prop_name}")) {
                continue;
            }
            let property_type = property.get("type").and_then(Value::as_str).unwrap_or("char").to_string();
            // Python: `cache_properties_field.setdefault(current_prop_name, [property_type, {}])`
            let entry = cache_properties_field
                .entry(current_prop_name.clone())
                .or_insert_with(|| Value::Object(vals! {"type": property_type.clone(), "by_id": Object::new()}));
            let entry = entry.as_object_mut().ok_or_else(|| {
                OdooError::internal("malformed properties cache entry")
            })?;
            let mut value = property.get("value").cloned().unwrap_or(Value::Null);
            if matches!(property_type.as_str(), "many2one" | "many2many") {
                // Python: `self.env[property['comodel']].browse([val[0] for val in value])`
                // — the port keeps the comodel ids
                let ids: Vec<Value> = match value.as_slice() {
                    Some(items) => items.iter().map(|val| val.idx(0).cloned().unwrap_or(Value::Null)).collect(),
                    None if value.is_truthy() => vec![value.idx(0).cloned().unwrap_or_else(|| value.clone())],
                    None => Vec::new(),
                };
                value = Value::from_vec(ids);
                entry.insert("comodel".to_string(), property.get("comodel").cloned().unwrap_or(Value::Null));
            } else if property_type == "tags" && value.is_truthy() {
                // Python: `",".join(next(iter(tag[1] for tag in property['tags']
                // if tag[0] == v), '') for v in value)`
                let tags = property.get("tags").cloned().unwrap_or(Value::Null);
                let names: Vec<String> = value
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .map(|v| {
                        tags.as_slice()
                            .unwrap_or_default()
                            .iter()
                            .find(|tag| {
                                tag.as_slice().and_then(|parts| parts.first()).map(|first| first.py_eq(v)).unwrap_or(false)
                            })
                            .and_then(|tag| tag.idx(1))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string()
                    })
                    .collect();
                value = Value::from(names.join(","));
            } else if property_type == "selection" {
                // Python: `dict(property['selection']).get(value, '')`
                let selection = property.get("selection").cloned().unwrap_or(Value::Null);
                value = selection
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .find(|pair| {
                        pair.as_slice().and_then(|parts| parts.first()).map(|key| key.py_eq(&value)).unwrap_or(false)
                    })
                    .and_then(|pair| pair.idx(1).cloned())
                    .unwrap_or_else(|| v!(""));
            }
            // Python: `cache_by_id[rec_id] = value`
            let by_id = entry.get_mut("by_id").and_then(Value::as_object_mut).ok_or_else(|| {
                OdooError::internal("malformed properties cache entry")
            })?;
            by_id.insert(id_key.clone(), value);
        }
    }
    cache_properties.insert(cache_key, Value::Object(cache_properties_field));
    Ok(())
}

/// The `fetch_fields` closure of `_export_rows` (models.py:766): fill the
/// cache of ``records`` for all ``field_paths`` recursively, included
/// properties.
async fn fetch_fields(
    records: &Records,
    field_paths: &[Vec<String>],
    cache_properties: &mut Object,
) -> OdooResult<()> {
    if records.is_empty() {
        return Ok(());
    }

    // Python: `fnames_by_path = dict(groupby([path for path in field_paths if
    // path and path[0] not in ('id', '.id')], lambda path: path[0].split('@')[0]))`.
    // Python's `dict(groupby(...))` keeps only the keys: the group iterators
    // are exhausted once `dict` consumed the outer generator, so Python's
    // recursion below the first level prefetches nothing. The port groups
    // all the paths properly — same results, more prefetching (see the
    // status file).
    let mut fnames_by_path: IndexMap<String, Vec<Vec<String>>> = IndexMap::new();
    for path in field_paths {
        if path.is_empty() || path[0] == "id" || path[0] == ".id" {
            continue;
        }
        let key = path[0].split('@').next().unwrap_or_default().to_string();
        fnames_by_path.entry(key).or_default().push(path.clone());
    }

    // Python: `fnames = list(unique(fname.split('.')[0] for fname in fnames_by_path))`
    let mut fnames: Vec<String> = Vec::new();
    for fname in fnames_by_path.keys() {
        let base = fname.split('.').next().unwrap_or_default().to_string();
        if !fnames.contains(&base) {
            fnames.push(base);
        }
    }

    // Python: `if translated_fnames := [fname for fname in fnames if
    // records._fields[fname].translate]:` — fetch all the languages at once
    // instead of one query each
    let mut translated: Vec<&str> = Vec::new();
    for fname in &fnames {
        if records.class().get_field(fname)?.is_translated() {
            translated.push(fname);
        }
    }
    if !translated.is_empty() {
        // Python: `records.with_context(prefetch_langs=True).fetch(translated_fnames)`
        // — fetch all the languages at once instead of one query each
        records.with_context(vals! {"prefetch_langs": true}).fetch(Some(&translated)).await?;
    }
    // Python: `records.fetch(fnames)` — fetch the needed fields (minus the
    // `.property_name` part)
    let fnames_refs: Vec<&str> = fnames.iter().map(String::as_str).collect();
    records.fetch(Some(&fnames_refs)).await?;

    // Fill the cache of the properties field
    for fname in &fnames {
        let field = records.class().get_field(fname)?;
        if field.ty == FieldType::Properties {
            fill_properties_cache(records, &fnames_by_path, fname, cache_properties).await?;
        }
    }

    // Call it recursively for relational fields (included property relational
    // fields)
    for (fname, paths) in fnames_by_path {
        let subrecords = if fname.contains('.') {
            // Properties field
            let Some((fname, prop_name)) = fname.split_once('.') else { continue };
            let field = records.class().get_field(fname)?;
            debug_assert!(field.ty == FieldType::Properties);
            // Python: `property_type, property_cache = cache_properties[field].
            // get(prop_name, ('char', None))`
            let prop = cache_properties
                .get(&format!("{}.{}", records.model_name(), fname))
                .and_then(Value::as_object)
                .and_then(|entry| entry.get(prop_name));
            let property_type = prop.and_then(|prop| prop.get("type")).and_then(Value::as_str).unwrap_or("char");
            let by_id = prop.and_then(|prop| prop.get("by_id")).and_then(Value::as_object);
            if !matches!(property_type, "many2one" | "many2many") || by_id.is_none_or(Object::is_empty) {
                continue;
            }
            let comodel = prop
                .and_then(|prop| prop.get("comodel"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            // Python: `model.union(property_cache[rec_id] for rec_id in
            // records.ids if rec_id in property_cache)` — the port collects
            // the cached comodel ids of ``records``
            let mut ids: Vec<Id> = Vec::new();
            for rec_id in records.ids() {
                let id_key = match rec_id {
                    Id::Db(id) => id.to_string(),
                    Id::New(new_id) => format!("{new_id}"),
                };
                if let Some(Value::Array(items)) = by_id.and_then(|by_id| by_id.get(&id_key)) {
                    for item in items {
                        if let Some(id) = item.as_i64() {
                            ids.push(Id::Db(id));
                        }
                    }
                }
            }
            records.env().model(&comodel).browse(ids)
        } else {
            // Normal field
            let field = records.class().get_field(&fname)?;
            if !field.ty.is_relational() {
                continue;
            }
            records.recs(&fname).await?
        };
        // Python: `paths = [path[1:] or ['display_name'] for path in paths]`
        let sub_paths: Vec<Vec<String>> = paths
            .iter()
            .map(|path| {
                if path.len() > 1 {
                    path[1..].to_vec()
                } else {
                    vec!["display_name".to_string()]
                }
            })
            .collect();
        // the recursion needs boxing (an async fn cannot recurse)
        Box::pin(fetch_fields(&subrecords, &sub_paths, cache_properties)).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

/// The `list[list[str]]` argument of the export/import methods: the port's
/// `FromValue` covers `Vec<Value>` / `Vec<String>` only, so the nested lists
/// are parsed by hand.
fn parse_field_paths(value: &Value, as_optional: bool) -> Vec<Vec<Option<String>>> {
    value
        .as_slice()
        .map(|paths| {
            paths
                .iter()
                .map(|path| {
                    path.as_slice()
                        .map(|items| {
                            items
                                .iter()
                                .map(|item| match item.as_str() {
                                    Some(name) => Some(name.to_string()),
                                    None if as_optional => {
                                        if item.is_null() { None } else { Some(item.to_string()) }
                                    }
                                    None => Some(item.to_string()),
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The `list[list]` data matrix of `load`, from its `Value` form.
fn parse_data_matrix(value: &Value) -> Vec<Vec<Value>> {
    value
        .as_slice()
        .map(|rows| {
            rows.iter()
                .map(|row| row.as_slice().map(<[Value]>::to_vec).unwrap_or_default())
                .collect()
        })
        .unwrap_or_default()
}

crate::method! {
    /// `_export_rows(fields, *, _is_toplevel_call=True)` (models.py:711).
    pub async fn _export_rows(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<Value> = p.get("fields", Vec::new())?;
        let is_toplevel_call: bool = p.get("_is_toplevel_call", true)?;
        p.done()?;
        let fields = parse_field_paths(&Value::from_vec(fields), false)
            .into_iter()
            .map(|path| path.into_iter().map(|name| name.unwrap_or_default()).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let rows = recs.export_rows(&fields, is_toplevel_call).await?;
        Ok(Ret::Value(Value::from_vec(rows)))
    }

    /// `export_data(fields_to_export)` (models.py:924).
    pub async fn export_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields_to_export: Vec<String> = p.get("fields_to_export", Vec::new())?;
        p.done()?;
        let result = recs.export_data(&fields_to_export).await?;
        Ok(Ret::Value(Value::Object(result)))
    }

    /// `load(fields, data)` (models.py:943).
    pub async fn load(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<Value> = p.get("fields", Vec::new())?;
        let data: Vec<Value> = p.get("data", Vec::new())?;
        p.done()?;
        let fields = parse_field_paths(&Value::from_vec(fields), false)
            .into_iter()
            .map(|path| path.into_iter().map(|name| name.unwrap_or_default()).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let fields = fields.iter().map(|path| path.join("/")).collect::<Vec<_>>();
        let data = parse_data_matrix(&Value::from_vec(data));
        let result = recs.load(&fields, &data).await?;
        Ok(Ret::Value(Value::Object(result)))
    }

    /// `_extract_records(field_paths, data, log=..., limit=...)`
    /// (models.py:1121): the registered form has no log callback (Python's
    /// default is a no-op) and returns `[[record, extras], ...]`.
    pub async fn _extract_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_paths: Vec<Value> = p.get("field_paths", Vec::new())?;
        let data: Vec<Value> = p.get("data", Vec::new())?;
        let limit: f64 = p.get("limit", f64::INFINITY)?;
        p.done()?;
        let field_paths = parse_field_paths(&Value::from_vec(field_paths), true);
        let data = parse_data_matrix(&Value::from_vec(data));
        let mut no_log = |_message: Object| {};
        let extracted = recs.extract_records(&field_paths, &data, &mut no_log, limit).await?;
        let rows = extracted
            .into_iter()
            .map(|(record, extras)| v!([Value::Object(record), Value::Object(extras)]))
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }

    /// `_convert_records(records, *, log, savepoint)` (models.py:1244): the
    /// registered form cannot take the log callback nor the savepoint object
    /// — it opens a savepoint on the cursor and drops the log messages, and
    /// returns `[[id, xid, record, extras], ...]`.
    pub async fn _convert_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let records: Vec<Value> = p.get("records", Vec::new())?;
        p.done()?;
        let pairs = parse_data_matrix(&Value::from_vec(records))
            .into_iter()
            .map(|pair| {
                let mut items = pair.into_iter();
                let record = items.next().and_then(|value| value.as_object().cloned()).unwrap_or_default();
                let extras = items.next().and_then(|value| value.as_object().cloned()).unwrap_or_default();
                (record, extras)
            })
            .collect::<Vec<_>>();
        let mut savepoint = recs.env().cr().savepoint(true).await?;
        let mut no_log = |_message: Object| {};
        let converted = recs.convert_records(pairs, &mut no_log, &mut savepoint).await?;
        let rows = converted
            .into_iter()
            .map(|(id, xid, record, extras)| v!([id, xid, Value::Object(record), Value::Object(extras)]))
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("_export_rows", _export_rows),
        Method::new("export_data", export_data),
        Method::new("load", load).model(),
        Method::new("_extract_records", _extract_records),
        Method::new("_convert_records", _convert_records),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::identifiers::NewId;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;

    /// Set the field up on its model, like the registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with `res.partner(id, name)` and `res.line(id, name,
    /// partner_id)` (a many2one to res.partner).
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("test_import_export", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name")));
        let mut line = ModelClass::new("res.line", ModelMeta::new("res.line"));
        line.fields.insert("id".into(), defined("res.line", FieldDef::id()));
        line.fields.insert("name".into(), defined("res.line", FieldDef::char("name")));
        line.fields.insert(
            "partner_id".into(),
            defined("res.line", FieldDef::many2one("partner_id", "res.partner")),
        );
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name.clone(), Arc::new(MethodChain::from_methods(methods.clone())));
            line.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.partner", Arc::new(class));
        registry.set_model("res.line", Arc::new(line));
        let env = Environment::detached(Arc::new(registry));
        let class = env.registry().get_model("res.partner").unwrap();
        (env, class)
    }

    /// A new record with ``values`` in its cache (field reads never hit the
    /// database).
    async fn cached_record(env: &Environment, class: &Arc<ModelClass>, values: Object) -> Records {
        let recs = Records::new(env.clone(), Arc::clone(class), ());
        let record = recs.browse(vec![Id::New(NewId::new())]);
        record.update_cache(values, false).await.expect("update cache");
        record
    }

    #[test]
    fn test_fix_import_export_id_paths() {
        assert_eq!(fix_import_export_id_paths("name"), vec!["name"]);
        // a db id column in the middle of a path
        assert_eq!(fix_import_export_id_paths("parent.id"), vec!["parent", ".id"]);
        assert_eq!(fix_import_export_id_paths("name/.id"), vec!["name", ".id"]);
        assert_eq!(fix_import_export_id_paths(".id"), vec![".id"]);
        // an external id column
        assert_eq!(fix_import_export_id_paths("parent:id"), vec!["parent", "id"]);
        assert_eq!(fix_import_export_id_paths("name/id"), vec!["name", "id"]);
        // both, and a longer path
        assert_eq!(
            fix_import_export_id_paths("a/b:id/.id"),
            vec!["a", "b", "id", ".id"],
        );
        assert_eq!(
            fix_import_export_id_paths("child_ids/name"),
            vec!["child_ids", "name"],
        );
    }

    #[test]
    fn test_to_record_ids() {
        // an integer
        assert_eq!(to_record_ids(&v!(5)), vec![5]);
        assert!(to_record_ids(&v!(0)).is_empty());
        // a list of integers, falsy ones dropped
        assert_eq!(to_record_ids(&v!([1, 0, 2])), vec![1, 2]);
        assert_eq!(to_record_ids(&v!([v!(1), Value::Bool(false), v!(2)])), vec![1, 2]);
        // a tuple too
        assert_eq!(to_record_ids(&Value::from((3, 4))), vec![3, 4]);
    }

    #[tokio::test]
    async fn test_to_record_ids_on_records() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1), Id::Db(0), Id::Db(2)]);
        // Python: `arg.ids` — the truthy ids
        assert_eq!(recs.to_record_ids(), vec![1, 2]);
    }

    /// The value export of a plain field on a cached new record, through the
    /// recursion path (`_is_toplevel_call=False`: the toplevel prefetch
    /// `fetch` is unit orm-read).
    #[tokio::test]
    async fn test_export_rows_plain_value() {
        let (env, class) = test_env();
        let record = cached_record(&env, &class, vals! {"name": "desk"}).await;
        let lines = record.export_rows(&[vec!["name".to_string()]], false).await.unwrap();
        assert_eq!(lines, vec![vec![v!("desk")]]);
        // several columns, one repeated: a plain column is exported for every
        // occurrence (`primary_done` only guards the relational recursion)
        let fields = vec![
            vec!["name".to_string()],
            vec!["name".to_string()],
            vec!["id".to_string()],
        ];
        let lines = record.export_rows(&fields, false).await.unwrap();
        assert_eq!(lines[0][0], v!("desk"));
        assert_eq!(lines[0][1], v!("desk"));
        assert_eq!(lines[0][2], Value::Tuple(vec![v!("res.partner"), Value::Bool(false)]));
    }

    /// The `'.id'` column exports the database id as a string.
    #[tokio::test]
    async fn test_export_rows_db_id_column() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(42)]);
        let lines = recs.export_rows(&[vec![".id".to_string()]], false).await.unwrap();
        assert_eq!(lines, vec![vec![v!("42")]]);
    }

    /// An unknown field name in the paths raises (Python
    /// `record._fields[fname]` KeyError).
    #[tokio::test]
    async fn test_export_rows_unknown_field() {
        let (env, class) = test_env();
        let record = cached_record(&env, &class, vals! {"name": "x"}).await;
        let err = record
            .export_rows(&[vec!["nope".to_string()]], false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }

    /// Empty paths are skipped (Python `if not path: continue`).
    #[tokio::test]
    async fn test_export_rows_empty_paths() {
        let (env, class) = test_env();
        let record = cached_record(&env, &class, vals! {"name": "desk"}).await;
        let fields = vec![Vec::<String>::new(), vec!["name".to_string()]];
        let lines = record.export_rows(&fields, false).await.unwrap();
        assert_eq!(lines, vec![vec![v!(""), v!("desk")]]);
    }

    /// The toplevel call prefetches through `Records::fetch`, which only
    /// fetches the fields missing from the cache (models.py): with `name`
    /// cached, no query runs and the row is exported.
    #[tokio::test]
    async fn test_export_rows_toplevel_reads_the_cache() {
        let (env, class) = test_env();
        let record = cached_record(&env, &class, vals! {"name": "desk"}).await;
        let lines = record.export_rows(&[vec!["name".to_string()]], true).await.unwrap();
        assert_eq!(lines, vec![vec![v!("desk")]]);
    }

    /// `export_data` with a superuser environment passes the permission
    /// check, then the toplevel prefetch (`Records::fetch`) finds the field
    /// in cache: the result carries the data.
    #[tokio::test]
    async fn test_export_data_from_the_cache() {
        let (env, class) = test_env();
        let record = cached_record(&env, &class, vals! {"name": "desk"}).await;
        let result = record.export_data(&["name".to_string()]).await.unwrap();
        assert!(result.contains_key("datas"));
        assert_eq!(result.get("datas"), Some(&v!([v!(["desk"])])));
    }

    /// `export_data` without the export right raises the UserError — the
    /// dynamic `has_group` call on the base-addon res.users panics first
    /// (the registry has no res.users in the fixture).
    #[tokio::test]
    #[should_panic(expected = "res.users")]
    async fn test_export_data_checks_the_export_group() {
        let (env, _class) = test_env();
        let env = Environment::detached_as(Arc::clone(env.registry()), 2, false);
        let class = env.registry().get_model("res.partner").unwrap();
        let record = cached_record(&env, &class, vals! {"name": "desk"}).await;
        record.export_data(&["name".to_string()]).await.unwrap();
    }

    /// `_extract_records` on a plain (non-relational) data matrix: one
    /// record per row, with the rows extras.
    #[tokio::test]
    async fn test_extract_records_plain_rows() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, ());
        let field_paths = vec![
            vec![Some("id".to_string())],
            vec![Some("name".to_string())],
        ];
        let data = vec![
            vec![v!("xid1"), v!("desk")],
            vec![v!("xid2"), v!("table")],
        ];
        let mut no_log = |_message: Object| {};
        let extracted = recs.extract_records(&field_paths, &data, &mut no_log, f64::INFINITY).await.unwrap();
        assert_eq!(extracted.len(), 2);
        let (record, extras) = &extracted[0];
        assert_eq!(record.get("id").and_then(Value::as_str), Some("xid1"));
        assert_eq!(record.get("name").and_then(Value::as_str), Some("desk"));
        let rows = extras.get("rows").unwrap();
        assert_eq!(rows.get("from").and_then(Value::as_i64), Some(0));
        assert_eq!(rows.get("to").and_then(Value::as_i64), Some(0));
        // the limit stops the extraction
        let extracted = recs.extract_records(&field_paths, &data, &mut no_log, 1.0).await.unwrap();
        assert_eq!(extracted.len(), 1);
    }

    /// An unknown field name in the paths raises the ValueError of
    /// models.py:1159.
    #[tokio::test]
    async fn test_extract_records_invalid_field_name() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, ());
        let field_paths = vec![vec![Some("nope".to_string())]];
        let data = vec![vec![v!("x")]];
        let mut no_log = |_message: Object| {};
        let err = recs
            .extract_records(&field_paths, &data, &mut no_log, f64::INFINITY)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Invalid field name"), "{err}");
    }

    /// The relational subfields are extracted into lists of sub-records. A
    /// many2one column cannot span several rows (only one2many columns do —
    /// the Python comment "m2o fields can't be on multiple lines"), so each
    /// row gives one record with one sub-record per relational column.
    #[tokio::test]
    async fn test_extract_records_relational_subfields() {
        let (env, _class) = test_env();
        // `partner_id` lives on res.line
        let class = env.registry().get_model("res.line").unwrap();
        let recs = Records::new(env, class, ());
        let field_paths = vec![
            vec![Some("id".to_string())],
            vec![Some("name".to_string())],
            vec![Some("partner_id".to_string()), Some("name".to_string())],
            vec![Some("partner_id".to_string()), Some("id".to_string())],
        ];
        // `partner_id` is a many2one: the relational extraction runs on
        // res.partner, whose `_extract_records` returns sub-records
        let data = vec![
            vec![v!("xid1"), v!("line1"), v!("partner"), v!("pxid")],
            vec![v!(""), v!(""), v!("partner2"), v!("")],
        ];
        let messages: std::sync::Mutex<Vec<Object>> = std::sync::Mutex::new(Vec::new());
        let mut log = |message: Object| {
            messages.lock().expect("log lock").push(message);
        };
        let extracted = recs.extract_records(&field_paths, &data, &mut log, f64::INFINITY).await.unwrap();
        // one record per row (no one2many column to span rows)
        assert_eq!(extracted.len(), 2);
        let (record, extras) = &extracted[0];
        assert_eq!(record.get("name").and_then(Value::as_str), Some("line1"));
        let partners = record.get("partner_id").and_then(Value::as_slice).unwrap();
        assert_eq!(partners.len(), 1);
        let first = partners[0].as_object().unwrap();
        assert_eq!(first.get("name").and_then(Value::as_str), Some("partner"));
        assert_eq!(first.get("id").and_then(Value::as_str), Some("pxid"));
        let rows = extras.get("rows").unwrap();
        assert_eq!(rows.get("from").and_then(Value::as_i64), Some(0));
        assert_eq!(rows.get("to").and_then(Value::as_i64), Some(0));
        // the second row only has relational values (its non-relational cells
        // are empty strings, kept like Python's raw dict) and gets its own
        // record
        let (record, extras) = &extracted[1];
        assert_eq!(record.get("name").and_then(Value::as_str), Some(""));
        let partners = record.get("partner_id").and_then(Value::as_slice).unwrap();
        assert_eq!(partners.len(), 1);
        let partner = partners[0].as_object().unwrap();
        assert_eq!(partner.get("name").and_then(Value::as_str), Some("partner2"));
        // the raw (unconverted) value of the empty cell is the empty string
        assert_eq!(partner.get("id").and_then(Value::as_str), Some(""));
        let rows = extras.get("rows").unwrap();
        assert_eq!(rows.get("from").and_then(Value::as_i64), Some(1));
        assert_eq!(rows.get("to").and_then(Value::as_i64), Some(1));
    }

    /// `_convert_records` needs the base-addon `ir.fields.converter` and a
    /// caller-provided savepoint — both need PostgreSQL.
    #[tokio::test]
    #[ignore = "needs PostgreSQL (the savepoint and the ir.fields.converter)"]
    async fn test_convert_records_needs_the_converter() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, ());
        let mut no_log = |_message: Object| {};
        let cr = recs.env().cr().clone();
        let mut savepoint = cr.savepoint(true).await.unwrap();
        let result = recs
            .convert_records(vec![(vals! {"id": "xid"}, vals! {"rows": v!({"to": 0})})], &mut no_log, &mut savepoint)
            .await;
        // the conversion stops at the base-addon converter
        assert!(result.is_err());
    }

    /// `load` opens a savepoint on the cursor at the door — a detached
    /// cursor (no database) refuses it, like Python would.
    #[tokio::test]
    async fn test_load_needs_a_database() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, ());
        let err = recs.load(&["name".to_string()], &[]).await.unwrap_err();
        assert!(err.to_string().contains("Cursor already closed"), "{err}");
        // with rows too (the savepoint comes before the extraction)
        let err = recs.load(&["name".to_string()], &[vec![v!("desk")]]).await.unwrap_err();
        assert!(err.to_string().contains("Cursor already closed"), "{err}");
    }

    #[test]
    fn test_base_methods_registered() {
        let methods = super::base_methods();
        let names: Vec<_> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_export_rows", "export_data", "load", "_extract_records", "_convert_records"]);
        // `load` is `@api.model`
        let load = methods.iter().find(|m| m.name == "load").unwrap();
        assert!(load.flags.model);
    }

    /// `get_columns_from_sql_diagnostics` with the column in the diagnostics.
    #[test]
    fn test_get_columns_from_sql_diagnostics_column_name() {
        let (env, _class) = test_env();
        let cr = env.cr();
        let diagnostics = odoo::SqlError {
            message: "duplicate key".to_string(),
            code: "23505".to_string(),
            kind: odoo::SqlErrorKind::UniqueViolation,
            constraint_name: Some("res_partner_name_uniq".to_string()),
            table_name: Some("res_partner".to_string()),
            column_name: Some("name".to_string()),
            detail: None,
            hint: None,
        };
        // the column name short-circuits, no query needed
        let columns = futures::executor::block_on(get_columns_from_sql_diagnostics(cr, &diagnostics, false)).unwrap();
        assert_eq!(columns, vec!["name"]);
        let columns = futures::executor::block_on(get_columns_from_sql_diagnostics(cr, &diagnostics, true)).unwrap();
        assert_eq!(columns, vec!["name"]);
    }

    /// Without the column and without the registry check: empty.
    #[test]
    fn test_get_columns_from_sql_diagnostics_no_columns() {
        let (env, _class) = test_env();
        let cr = env.cr();
        let diagnostics = odoo::SqlError {
            message: "constraint".to_string(),
            code: "23514".to_string(),
            kind: odoo::SqlErrorKind::CheckViolation,
            constraint_name: None,
            table_name: None,
            column_name: None,
            detail: None,
            hint: None,
        };
        let columns = futures::executor::block_on(get_columns_from_sql_diagnostics(cr, &diagnostics, false)).unwrap();
        assert!(columns.is_empty());
    }
}
