//! Port of `odoo/orm/models.py` lines 4090-4732 - the create side of
//! `BaseModel`: `create`, `_prepare_create_values`, `_add_precomputed_values`,
//! `_create`, `_compute_field_value`, the `_parent_store_*` methods,
//! `_clean_properties`, the properties-definition hooks, and the `_load_records`
//! machinery (unit: orm-crud).
//!
//! The module constant `INSERT_BATCH_SIZE` (models.py:110) lives here; the
//! `SQL_DEFAULT` sentinel of Python (models.py:112, a `psycopg2` `AsIs`) is
//! rendered inline as the `DEFAULT` keyword when the INSERT rows are built.
//!
//! Call sites that need a not-yet-landed dependency (the `ir.default`
//! fallbacks of company-dependent columns) keep their Python structure and go
//! through the `todo!()` stubs of this file (see the status file, "Not
//! ported").

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo_tools::misc::clean_context;
use odoo_tools::sql::{CursorSqlExt as _, SQL, SqlArg};

use crate::fields::{FieldArgs, FieldDef, FieldType, MethodSpec};
use crate::identifiers::Id;
use crate::method::{Method, MethodCtx, Params, Ret};
use crate::model_class::{MethodChain, ModelClass};
use crate::records::{ContextReplace, Records};
use crate::utils::SUPERUSER_ID;
use std::sync::Arc;

/// `INSERT_BATCH_SIZE` (models.py:110): maximum number of rows per INSERT.
pub const INSERT_BATCH_SIZE: usize = 100;

/// One element of an INSERT row: a plain parameter, or the `DEFAULT` keyword
/// (Python: `SQL_DEFAULT = psycopg2.extensions.AsIs("DEFAULT")`).
type RowCell = Option<Value>;

/// The classification of one record's create values (the `data` dict of
/// `create`, models.py:4145-4151). Python builds a plain dict; the port uses a
/// struct, and `data['record']` (set by `_create`) is an `Option`.
#[derive(Default)]
pub struct CreateData {
    /// `data['stored']`: the values of the stored fields.
    pub stored: Object,
    /// `data['inversed']`: the values of the fields with an inverse.
    pub inversed: Object,
    /// `data['cached_only']`: the values of the fields that are neither stored,
    /// nor computed, nor inversed (cache only).
    pub cached_only: Object,
    /// `data['inherited']`: the values grouped by the model that stores them
    /// (`_inherits` delegation).
    pub inherited: IndexMap<String, Object>,
    /// `data['protected']`: the fields protected from recomputation.
    pub protected: Vec<FieldDef>,
    /// `data['record']`: the created record, set by `_create`.
    pub record: Option<Records>,
}

impl Records {
    /// `create(vals_list)` (models.py:4090): create new records for the model.
    ///
    /// The new records are initialized using the values from the list of dicts
    /// ``vals_list``, and if necessary those from `default_get`.
    ///
    /// :raises AccessError: if the current user is not allowed to create
    ///     records of the specified model
    /// :raises ValidationError: if user tries to enter invalid value for a
    ///     selection field
    /// :raises ValueError: if a field name specified in the create values does
    ///     not exist.
    /// :raises UserError: if a loop would be created in a hierarchy of objects
    ///     a result of the operation (such as setting an object as its own
    ///     parent)
    pub async fn create(&self, vals_list: Vec<Object>) -> OdooResult<Records> {
        if vals_list.is_empty() {
            return Ok(self.browse(()));
        }
        let model = self.browse(());
        let class = model.class().clone();
        let env = model.env().clone();
        crate::models_write::check_access(&model, "create").await?;

        // check access to all user-provided fields
        let mut field_names: Vec<String> = Vec::new();
        for vals in &vals_list {
            for fname in vals.keys() {
                if !field_names.contains(fname) {
                    field_names.push(fname.clone());
                }
            }
        }
        for context_key in env.context().keys() {
            if let Some(field_name) = context_key.strip_prefix("default_") {
                if !field_name.is_empty()
                    && class.field(field_name).is_some()
                    && !field_names.iter().any(|name| name == field_name)
                {
                    field_names.push(field_name.to_string());
                }
            }
        }
        for field_name in &field_names {
            let Some(field) = class.field(field_name) else {
                return Err(OdooError::internal(format!(
                    "Invalid field {field_name:?} in {:?}",
                    model.model_name(),
                )));
            };
            crate::models_write::check_field_access(&model, field, "write").await?;
        }

        // the original values: the `id` key of an import (if any) is stripped
        // by `_prepare_create_values` but read again below for the xml ids
        let original_vals_list = vals_list.clone();
        let mut new_vals_list = model._prepare_create_values(vals_list).await?;

        // classify fields for each record
        let mut data_list: Vec<CreateData> = Vec::with_capacity(new_vals_list.len());
        let mut determine_inverses: IndexMap<String, Vec<FieldDef>> = IndexMap::new();
        for vals in &mut new_vals_list {
            let precomputed = vals.shift_remove("__precomputed__").unwrap_or(Value::Null);
            let mut data = CreateData::default();
            for (key, val) in &*vals {
                let Some(field) = class.field(key) else {
                    return Err(OdooError::internal(format!(
                        "Invalid field {key:?} on model {:?}",
                        model.model_name(),
                    )));
                };
                if field.store == Some(true) {
                    data.stored.insert(key.clone(), val.clone());
                }
                if field.inherited {
                    let model_name = inherited_model_name(&class, field).ok_or_else(|| {
                        OdooError::internal(format!(
                            "field {key:?} of {:?} is inherited but its parent model is unknown",
                            model.model_name(),
                        ))
                    })?;
                    data.inherited.entry(model_name).or_default().insert(key.clone(), val.clone());
                } else if field.inverse.is_some() && !precomputed_is(precomputed.clone(), field) {
                    data.inversed.insert(key.clone(), val.clone());
                    let inverse = field.inverse.clone().expect("checked above");
                    let group = determine_inverses.entry(inverse_key(&inverse)).or_default();
                    if !group.iter().any(|f| f.name == field.name) {
                        group.push(field.clone());
                    }
                } else if field.store != Some(true) && field.compute.is_none() {
                    // cache only fields with `field.inverse` will be handed by
                    // `inversed` correctly
                    data.cached_only.insert(key.clone(), val.clone());
                }
                // protect editable computed fields and precomputed fields
                // against (re)computation
                if (field.compute.is_some() && (field.readonly != Some(true) || field.precompute == Some(true)))
                    || data.cached_only.contains_key(key)
                {
                    push_computed(&mut data.protected, crate::models_write::field_computed_of(env.registry(), field));
                }
                if field.ty == FieldType::Many2one && bypass_search_access(field) && !env.su() {
                    let cache_value = field.convert_to_cache(val, &model, true).await?;
                    let ids: Vec<Id> = match &cache_value {
                        Value::Null | Value::Bool(false) => Vec::new(),
                        Value::Array(items) => items.iter().filter_map(|item| Id::from_value(item).ok()).collect(),
                        value => vec![Id::from_value(value)?],
                    };
                    crate::models_write::check_access(
                        &env.model(field.comodel().unwrap_or_default()).browse(ids),
                        "read",
                    )
                    .await?;
                }
            }
            data_list.push(data);
        }

        // create or update parent records
        for (model_name, parent_name) in class.inherits.clone() {
            let mut parent_data_list: Vec<usize> = Vec::new();
            for (index, data) in data_list.iter_mut().enumerate() {
                let parent_given = data.stored.get(&parent_name).is_some_and(Value::is_truthy);
                if !parent_given {
                    parent_data_list.push(index);
                } else if let Some(inherited) = data.inherited.get(&model_name) {
                    if !inherited.is_empty() {
                        let parent_id =
                            data.stored.get(&parent_name).and_then(Value::as_i64).unwrap_or_default();
                        let parent = env.model(&model_name).browse(vec![Id::Db(parent_id)]);
                        Box::pin(parent.write(inherited.clone())).await?;
                    }
                }
            }
            if !parent_data_list.is_empty() {
                let parent_vals: Vec<Object> = parent_data_list
                    .iter()
                    .map(|&index| data_list[index].inherited.get(&model_name).cloned().unwrap_or_default())
                    .collect();
                let parents = Box::pin(env.model(&model_name).create(parent_vals)).await?;
                for (parent, &index) in parents.iter().zip(&parent_data_list) {
                    let parent_id = parent.id()?.to_value();
                    data_list[index].stored.insert(parent_name.clone(), parent_id);
                }
            }
        }

        // create records with stored fields
        let records = model._create(&mut data_list).await?;

        // protect fields being written against recomputation
        let protected_fields: Vec<(Vec<FieldDef>, Records)> = data_list
            .iter()
            .filter_map(|data| data.record.as_ref().map(|record| (data.protected.clone(), record.clone())))
            .collect();
        env.protecting(protected_fields, || async {
            // fill cached_only fields
            for data in &data_list {
                if !data.cached_only.is_empty() {
                    if let Some(record) = &data.record {
                        record.update_cache(data.cached_only.clone(), true).await?;
                    }
                }
            }
            // call inverse method for each group of fields, in update order
            let mut groups: Vec<Vec<FieldDef>> = determine_inverses.into_values().collect();
            groups.sort_by_key(|fields| {
                fields.iter().map(|field| update_order(&class, field)).min().unwrap_or_default()
            });
            for fields in groups {
                // determine which records to inverse for those fields
                let inv_names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
                let mut inv_rec_ids = Vec::new();
                for data in &data_list {
                    if inv_names.iter().all(|name| !data.inversed.contains_key(*name)) {
                        continue;
                    }
                    let Some(record) = &data.record else { continue };
                    let mut values = Object::new();
                    for (fname, value) in &data.inversed {
                        if inv_names.contains(&fname.as_str()) && !data.stored.contains_key(fname) {
                            values.insert(fname.clone(), value.clone());
                        }
                    }
                    record.update_cache(values, true).await?;
                    inv_rec_ids.push(record.id()?);
                }

                let inv_records = model.browse(inv_rec_ids);
                if let Some(field) = fields.first() {
                    determine_inverse(field, &inv_records).await?;
                }
                // Values of non-stored fields were cached before running inverse
                // methods. In case of x2many create commands, the cache may
                // therefore hold NewId records. We must now invalidate those
                // values.
                let inv_relational_fnames: Vec<&str> = fields
                    .iter()
                    .filter(|field| {
                        matches!(field.ty, FieldType::One2many | FieldType::Many2many)
                            && field.store != Some(true)
                    })
                    .map(|field| field.name.as_str())
                    .collect();
                inv_records.invalidate_recordset(Some(&inv_relational_fnames), true).await?;
            }
            Ok(())
        })
        .await?;

        // invalidate the cache
        if let Some(cache_name) = crate::models_write::clear_cache_name(&class) {
            env.transaction().invalidate_ormcache(&cache_name);
        }

        // check Python constraints for non-stored inversed fields
        for data in &data_list {
            if let Some(record) = &data.record {
                let inversed: Vec<&str> = data.inversed.keys().map(String::as_str).collect();
                let stored: Vec<&str> = data.stored.keys().map(String::as_str).collect();
                record.validate_fields(&inversed, &stored).await?;
            }
        }

        if crate::models_write::check_company_auto(&class) {
            crate::models_write::check_company(&records, &[]).await?;
        }

        let import_module = env.context().get("_import_current_module").and_then(Value::as_str);
        let Some(import_module) = import_module else {
            // not an import -> bail
            return Ok(records);
        };

        // It is to support setting xids directly in create by providing an "id"
        // key (otherwise stripped by create) during an import (which should
        // strip 'id' from the input data anyway)
        let noupdate = env.context().get("noupdate").cloned().unwrap_or(Value::Bool(false));

        let mut xml_ids = Vec::new();
        for (rec, vals) in records.iter().zip(&original_vals_list) {
            let Some(xid) = vals.get("id").and_then(Value::as_str) else { continue };
            let xml_id = if xid.contains('.') {
                xid.to_string()
            } else {
                format!("{import_module}.{xid}")
            };
            let mut entry = vals! {"xml_id": xml_id, "noupdate": noupdate.clone()};
            // Python passes the record itself; a recordset cannot travel in a
            // `Value` (contract 13), so the record id is passed instead
            entry.insert("record".to_string(), rec.id()?.to_value());
            xml_ids.push(entry);
        }
        env.model("ir.model.data")
            .call("_update_xmlids", &[Value::from_vec(xml_ids)], &Object::new())
            .await?;

        Ok(records)
    }

    /// `_prepare_create_values(vals_list)` (models.py:4260): clean up and
    /// complete the given create values, and return a list of new vals
    /// containing default values, discarded forbidden values (magic fields) and
    /// precomputed fields.
    pub async fn _prepare_create_values(&self, vals_list: Vec<Object>) -> OdooResult<Vec<Object>> {
        let class = self.class();
        let env = self.env();
        let mut bad_names: Vec<&str> = vec!["id", "parent_path"];
        if class.log_access() {
            // the superuser can set log_access fields while loading registry
            if !(env.uid() == SUPERUSER_ID && !env.registry().ready) {
                bad_names.extend(crate::models_write::LOG_ACCESS_COLUMNS);
            }
        }

        // also discard precomputed readonly fields (to force their computation)
        let precomputed_readonly: Vec<&str> = class
            .fields
            .values()
            .filter(|field| field.precompute == Some(true) && field.readonly == Some(true))
            .map(|field| field.name.as_str())
            .collect();
        bad_names.extend(precomputed_readonly);

        let mut result_vals_list = Vec::with_capacity(vals_list.len());
        for vals in vals_list {
            // add default values
            let mut vals = add_missing_default_values(self, vals).await?;

            // add magic fields
            for fname in &bad_names {
                vals.shift_remove(*fname);
            }
            if class.log_access() {
                let now = env.cr().now().await?;
                vals.entry("create_uid".to_string()).or_insert(Value::from(env.uid()));
                vals.entry("create_date".to_string()).or_insert(Value::from(now));
                vals.entry("write_uid".to_string()).or_insert(Value::from(env.uid()));
                vals.entry("write_date".to_string()).or_insert(Value::from(now));
            }

            result_vals_list.push(vals);
        }

        // add precomputed fields
        self._add_precomputed_values(&mut result_vals_list).await?;

        Ok(result_vals_list)
    }

    /// `_add_precomputed_values(vals_list)` (models.py:4305): add missing
    /// precomputed fields to ``vals_list`` values. Only applies for
    /// `precompute=True` fields.
    pub async fn _add_precomputed_values(&self, vals_list: &mut [Object]) -> OdooResult<()> {
        let class = self.class();
        let env = self.env();
        let precomputable: Vec<&FieldDef> = class
            .fields
            .values()
            .filter(|field| field.precompute == Some(true))
            .collect();
        if precomputable.is_empty() {
            return Ok(());
        }

        // when several fields have the same compute, setting any of them
        // should not compute the others (and leave them to False)
        for vals in vals_list.iter_mut() {
            let given_fnames: Vec<String> = vals
                .keys()
                .filter(|fname| precomputable.iter().any(|field| &field.name == *fname))
                .cloned()
                .collect();
            for fname in given_fnames {
                let field = class.get_field(&fname)?;
                for computed in crate::models_write::field_computed_of(env.registry(), field) {
                    vals.entry(computed.name.clone()).or_insert(Value::Bool(false));
                }
            }
        }

        // determine which vals must be completed
        let vals_list_todo: Vec<usize> = vals_list
            .iter()
            .enumerate()
            .filter(|(_index, vals)| precomputable.iter().any(|field| !vals.contains_key(&field.name)))
            .map(|(index, _)| index)
            .collect();
        if vals_list_todo.is_empty() {
            return Ok(());
        }

        // create new records for the vals that must be completed
        let mut new_records = Vec::with_capacity(vals_list_todo.len());
        for &index in &vals_list_todo {
            let record = self.new_record(vals_list[index].clone(), None, None).await?;
            new_records.push(record);
        }
        let records = self.browse(()).concat(new_records)?;

        for (position, &index) in vals_list_todo.iter().enumerate() {
            let record = records.iter().nth(position).expect("same length");
            let vals = &mut vals_list[index];
            let mut precomputed: Vec<&str> = Vec::new();
            for field in &precomputable {
                if !vals.contains_key(&field.name) {
                    // computed stored fields with a column have to be computed
                    // before create s.t. required and constraints can be
                    // applied on those fields.
                    let source =
                        if field.compute_sudo == Some(true) { record.sudo(true) } else { record.clone() };
                    // (Box::pin cuts the async cycle of the field reads)
                    let field_value = Box::pin(source.get(&field.name)).await?;
                    vals.insert(field.name.clone(), field.convert_to_write(&field_value, self).await?);
                    precomputed.push(field.name.as_str());
                }
            }
            // Python stores the set of computed field objects; the port carries
            // the field names
            vals.insert("__precomputed__".to_string(), Value::from_vec(precomputed));
        }
        Ok(())
    }

    /// `_create(data_list)` (models.py:4349): create records from the stored
    /// field values in ``data_list``, and set `data['record']` on each entry.
    pub async fn _create(&self, data_list: &mut [CreateData]) -> OdooResult<Records> {
        if data_list.is_empty() {
            // Python: assert data_list
            return Err(OdooError::internal("_create expects a non-empty data list"));
        }
        let class = self.class();
        if class.is_abstract() {
            // Python: assert not self._abstract
            return Err(OdooError::internal(format!(
                "Cannot create records for abstract model {}",
                self.model_name(),
            )));
        }
        let env = self.env();
        let cr = env.cr();
        env.transaction().lock().wrote = true;

        // insert rows in batches of maximum INSERT_BATCH_SIZE
        let mut ids: Vec<i64> = Vec::new(); // ids of created records
        let mut other_fields: Vec<FieldDef> = Vec::new(); // non-column fields

        let table = class.table();
        let mut start = 0;
        while start < data_list.len() {
            let end = (start + INSERT_BATCH_SIZE).min(data_list.len());
            let data_sublist = &mut data_list[start..end];
            start = end;
            let stored_list: Vec<&Object> = data_sublist.iter().map(|data| &data.stored).collect();
            let mut fnames: Vec<&str> = stored_list
                .iter()
                .flat_map(|stored| stored.keys().map(String::as_str))
                .collect();
            fnames.sort_unstable();
            fnames.dedup();

            let mut columns: Vec<&str> = Vec::new();
            let mut rows: Vec<Vec<RowCell>> = vec![Vec::new(); stored_list.len()];
            for fname in fnames {
                let field = class.get_field(fname)?;
                if field.column_type().is_some() {
                    columns.push(fname);
                    for (stored, row) in stored_list.iter().zip(&mut rows) {
                        if let Some(value) = stored.get(fname) {
                            row.push(Some(convert_to_column_insert(field, value, self, stored).await?));
                        } else {
                            row.push(None); // SQL_DEFAULT
                        }
                    }
                } else if !other_fields.iter().any(|f| f.name == field.name) {
                    other_fields.push(field.clone());
                }

                if field.ty == FieldType::Properties {
                    // force calling fields.create for properties field because
                    // we might want to update the parent definition
                    if !other_fields.iter().any(|f| f.name == field.name) {
                        other_fields.push(field.clone());
                    }
                }
            }

            if columns.is_empty() {
                // manage the case where we create empty records
                columns.push("id");
                for row in &mut rows {
                    row.push(None); // SQL_DEFAULT
                }
            }

            let column_sqls: Vec<SQL> =
                columns.iter().map(|fname| SQL::identifier(fname)).collect::<OdooResult<_>>()?;
            let mut row_sqls: Vec<SQL> = Vec::with_capacity(rows.len());
            for row in &rows {
                let mut code = String::with_capacity(row.len() * 3 + 2);
                let mut params: Vec<SqlArg> = Vec::with_capacity(row.len());
                code.push('(');
                for (index, cell) in row.iter().enumerate() {
                    if index > 0 {
                        code.push_str(", ");
                    }
                    match cell {
                        Some(value) => {
                            code.push_str("%s");
                            params.push(SqlArg::Value(value.clone()));
                        }
                        None => code.push_str("DEFAULT"),
                    }
                }
                code.push(')');
                row_sqls.push(SQL::format(code, params)?);
            }
            let sql = SQL::format(
                r#"INSERT INTO %s (%s) VALUES %s RETURNING "id""#,
                [
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Sql(SQL::new(", ")?.join(column_sqls.into_iter().map(SqlArg::Sql))?),
                    SqlArg::Sql(SQL::new(", ")?.join(row_sqls.into_iter().map(SqlArg::Sql))?),
                ],
            )?;
            cr.execute_sql(&sql).await?;
            for row in cr.fetchall().await? {
                if let Some(id_) = row.first().and_then(Value::as_i64) {
                    ids.push(id_);
                }
            }
        }

        // put the new records in cache, and update inverse fields, for many2one
        let records = self.browse(ids);
        let mut inverses_update: IndexMap<String, (String, Value, Vec<Id>)> = IndexMap::new();
        for (data, record) in data_list.iter_mut().zip(records.iter()) {
            data.record = Some(record.clone());
            // DLE P104: test_inherit.py, test_50_search_one2many
            let mut vals = Object::new();
            for inherited in data.inherited.values() {
                for (key, value) in inherited {
                    vals.insert(key.clone(), value.clone());
                }
            }
            for (key, value) in &data.stored {
                vals.insert(key.clone(), value.clone());
            }

            // put None in cache for all fields that are not part of the INSERT
            for field in class.fields.values() {
                if field.store != Some(true) {
                    continue;
                }
                if matches!(field.ty, FieldType::One2many | FieldType::Many2many) {
                    field_update_cache(field, &record, v!([]), false).await?;
                } else if !vals.contains_key(&field.name) {
                    field_update_cache(field, &record, Value::Null, false).await?;
                }
            }

            for (fname, value) in &vals {
                let field = class.get_field(fname)?;
                if !matches!(field.ty, FieldType::One2many | FieldType::Many2many | FieldType::Html) {
                    let cache_value = field.convert_to_cache(value, &record, true).await?;
                    field_update_cache(field, &record, cache_value.clone(), false).await?;
                    if matches!(field.ty, FieldType::Many2one | FieldType::Many2oneReference)
                        && field_inverses_of(env.registry(), field)
                    {
                        // Python keys the dict by `(field, value)`; `Value` has
                        // no Hash, so the port keys by the canonical JSON and
                        // keeps the field name next to the value
                        let key = format!("{}\u{1}{}", field.name, cache_value.to_json());
                        match inverses_update.entry(key) {
                            indexmap::map::Entry::Occupied(mut entry) => {
                                entry.get_mut().2.push(record.id()?);
                            }
                            indexmap::map::Entry::Vacant(entry) => {
                                entry.insert((field.name.clone(), cache_value, vec![record.id()?]));
                            }
                        }
                    }
                }
            }
        }

        for (fname, value, record_ids) in inverses_update.into_values() {
            let field = class.get_field(&fname)?.clone();
            crate::fields_relational::update_inverses(&field, &self.browse(record_ids), &value).await?;
        }

        // update parent_path
        records._parent_store_create().await?;

        // protect fields being written against recomputation
        let protected: Vec<(Vec<FieldDef>, Records)> = data_list
            .iter()
            .filter_map(|data| data.record.as_ref().map(|record| (data.protected.clone(), record.clone())))
            .collect();
        env.protecting(protected, || async {
            // mark computed fields as todo
            let fnames: Vec<&str> = class.fields.keys().map(String::as_str).collect();
            records.modified(&fnames, true, false).await?;

            if !other_fields.is_empty() {
                // discard default values from context for other fields
                let context = clean_context(env.context());
                let others = records.with_context(ContextReplace(context));
                let mut sorted_fields = other_fields;
                sorted_fields.sort_by_key(|field| update_order(class, field));
                for field in &sorted_fields {
                    let record_values: Vec<(Records, Value)> = others
                        .iter()
                        .zip(data_list.iter())
                        .filter_map(|(other, data)| {
                            data.stored.get(&field.name).cloned().map(|value| (other, value))
                        })
                        .collect();
                    // Python calls `field.create([...])` even for an empty list
                    // (a no-op on every implementation); the port skips it, so
                    // that the stubs of the field units stay quiet
                    if !record_values.is_empty() {
                        field_create(field, record_values).await?;
                    }
                }

                // mark fields to recompute
                let fnames: Vec<&str> = sorted_fields.iter().map(|field| field.name.as_str()).collect();
                records.modified(&fnames, true, false).await?;
            }
            Ok(())
        })
        .await?;

        // check Python constraints for stored fields
        let stored_fnames: Vec<&str> = data_list
            .iter()
            .flat_map(|data| data.stored.keys().map(String::as_str))
            .collect();
        records.validate_fields(&stored_fnames, &[]).await?;
        crate::models_write::check_access(&records, "create").await?;
        Ok(records)
    }

    /// `_compute_field_value(field)` (models.py:4454): run the compute method
    /// of ``field`` on ``self``, then validate the computed fields.
    pub async fn _compute_field_value(&self, field: &FieldDef) -> OdooResult<()> {
        match field.compute.clone() {
            Some(MethodSpec::Name(name)) => {
                self.call(name, &[], &Object::new()).await?;
            }
            Some(MethodSpec::Closure(func)) => {
                // Python: `determine(needle, records)` calls the callable with
                // the recordset; the closure has the full calling convention
                let chain = Arc::new(MethodChain::from_methods(Vec::new()));
                let mut cx = MethodCtx::new(chain, 0);
                func(self, &[], &Object::new(), &mut cx).await?;
            }
            Some(_) => {
                return Err(OdooError::internal(format!(
                    "{}: compute is not a method",
                    field.display_name(),
                )));
            }
            None => {
                return Err(OdooError::internal(format!(
                    "{} has no compute method",
                    field.display_name(),
                )));
            }
        }

        if field.store == Some(true) && self.ids().iter().any(Id::is_truthy) {
            // check constraints of the fields that have been computed
            let computed = crate::models_write::field_computed_of(self.env().registry(), field);
            let fnames: Vec<&str> = computed.iter().map(|f| f.name.as_str()).collect();
            let real_recs = self.filtered_field("id").await?;
            real_recs.validate_fields(&fnames, &[]).await?;
        }
        Ok(())
    }

    /// `_parent_store_create()` (models.py:4462): set the parent_path field on
    /// ``self`` after its creation.
    pub async fn _parent_store_create(&self) -> OdooResult<()> {
        let class = self.class();
        if !class.meta.parent_store {
            return Ok(());
        }
        let table = class.table();
        let parent_name = class.parent_name();
        let parent_sql = SQL::identifier(parent_name)?;
        let sql = SQL::format(
            r#""" UPDATE %s node
                SET parent_path=concat((
                        SELECT parent.parent_path
                        FROM %s parent
                        WHERE parent.id=node.%s
                    ), node.id, '/')
                WHERE node.id IN %s
                RETURNING node.id, node.parent_path """#,
            [
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Sql(parent_sql),
                SqlArg::Value(Value::Tuple(self.ids().iter().map(Id::to_value).collect())),
            ],
        )?;
        let updated = self.env().execute_query(&sql).await?;

        // update the cache of updated nodes, and determine what to recompute
        let field = class.get_field("parent_path")?;
        for row in updated {
            let id_ = row.first().and_then(Value::as_i64).unwrap_or_default();
            let path = row.get(1).cloned().unwrap_or(Value::Null);
            field_update_cache(field, &self.browse(vec![Id::Db(id_)]), path, false).await?;
        }
        Ok(())
    }

    /// `_parent_store_update_prepare(vals_list)` (models.py:4486): return the
    /// records in ``self`` that must update their parent_path field. This must
    /// be called before updating the parent field.
    pub async fn _parent_store_update_prepare(&self, vals_list: &[Object]) -> OdooResult<Records> {
        let class = self.class();
        if !class.meta.parent_store {
            return Ok(self.browse(()));
        }
        let parent_name = class.parent_name();

        // associate each new parent_id to its corresponding record ids
        let mut parent_to_ids: Vec<(Value, Vec<Id>)> = Vec::new();
        for (id_, vals) in self.ids().iter().zip(vals_list) {
            if let Some(parent) = vals.get(parent_name) {
                let key = parent.to_json().to_string();
                match parent_to_ids
                    .iter_mut()
                    .find(|(value, _)| value.to_json().to_string() == key)
                {
                    Some((_, ids)) => ids.push(id_.clone()),
                    None => parent_to_ids.push((parent.clone(), vec![id_.clone()])),
                }
            }
        }

        if parent_to_ids.is_empty() {
            return Ok(self.browse(()));
        }

        self.flush_recordset(Some(&[parent_name])).await?;

        // return the records for which the parent field will change
        let table = class.table();
        let sql_parent = SQL::identifier(parent_name)?;
        let mut conditions = Vec::new();
        for (parent, ids) in &parent_to_ids {
            let condition = if parent.is_truthy() {
                SQL::format(
                    "(%s != %s OR %s IS NULL)",
                    [
                        SqlArg::Sql(sql_parent.clone()),
                        SqlArg::Value(parent.clone()),
                        SqlArg::Sql(sql_parent.clone()),
                    ],
                )?
            } else {
                SQL::format("%s IS NOT NULL", [SqlArg::Sql(sql_parent.clone())])?
            };
            conditions.push(SQL::format(
                r#"("id" IN %s AND %s)"#,
                [
                    SqlArg::Value(Value::Tuple(ids.iter().map(Id::to_value).collect())),
                    SqlArg::Sql(condition),
                ],
            )?);
        }

        let sql = SQL::format(
            "SELECT id FROM %s WHERE %s ORDER BY id",
            [
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Sql(SQL::new(" OR ")?.join(conditions.into_iter().map(SqlArg::Sql))?),
            ],
        )?;
        let rows = self.env().execute_query(&sql).await?;
        Ok(self.browse(
            rows.iter()
                .filter_map(|row| row.first().and_then(Value::as_i64).map(Id::Db))
                .collect::<Vec<_>>(),
        ))
    }

    /// `_parent_store_update()` (models.py:4521): update the parent_path field
    /// of ``self``.
    pub async fn _parent_store_update(&self) -> OdooResult<()> {
        if self.is_empty() {
            // Python's `grouped(self._parent_name)` is lazy: an empty
            // recordset reads no field, so a model without the parent field is
            // not touched either
            return Ok(());
        }
        let class = self.class();
        let env = self.env();
        let parent_name = class.parent_name().to_string();
        for (_key, (parent_value, grouped)) in self.grouped_field(&parent_name).await? {
            let records = grouped;
            // determine new prefix of parent_path of records. Python reads
            // `parent.parent_path` on the parent record (the comodel record the
            // parent field points at); a falsy parent gives the empty prefix.
            let prefix = if parent_value.is_truthy() {
                match parent_value.as_i64() {
                    Some(parent_id) => {
                        let field = class.get_field(&parent_name)?;
                        let Some(comodel) = field.comodel() else {
                            return Err(OdooError::internal(format!(
                                "field {parent_name:?} of {:?} has no comodel",
                                self.model_name(),
                            )));
                        };
                        let parent = env.model(comodel).browse(vec![Id::Db(parent_id)]);
                        match parent.get("parent_path").await? {
                            value if value.is_truthy() => value.as_str().unwrap_or_default().to_string(),
                            _ => String::new(),
                        }
                    }
                    None => String::new(),
                }
            } else {
                String::new()
            };

            // check for recursion. Python: `prefix.split('/')[:-1]` - a
            // parent_path ends with '/', so dropping the last (empty) element
            // keeps the node ids.
            if !prefix.is_empty() {
                let parent_ids: Vec<i64> =
                    prefix.split('/').filter_map(|label| label.parse::<i64>().ok()).collect();
                if parent_ids
                    .iter()
                    .any(|id_| records.ids().iter().any(|record_id| record_id.as_i64() == Some(*id_)))
                {
                    let ret = env
                        .model("ir.model")
                        .call("_get", &[Value::from(self.model_name())], &Object::new())
                        .await?;
                    let ir_model_name = match ret {
                        Ret::Records(recs) => recs.get("name").await?.to_string(),
                        _ => self.model_name().to_string(),
                    };
                    return Err(OdooError::user(format!(
                        "You are creating a loop in your '{}' records. \
                         A record cannot be a child of itself or one of its own sub-items. \
                         Please select a different parent.",
                        ir_model_name,
                    )));
                }
            }

            // update parent_path of all records and their descendants. The
            // descendants were matched with
            //     AND child.parent_path LIKE concat(node.parent_path, '%')
            // whose pattern comes from a column, so PostgreSQL gets no index
            // bounds and scans the table. The range below selects the same rows
            // from the index: parent_path ends with '/' and '0' is the next
            // character, so left(parent_path, -1) || '0' closes the range.
            // The range only holds when the collation compares strings
            // character by character: others, like glibc's en_US.UTF-8, ignore
            // the '/' and sort '12/14/' after '120'. These need COLLATE "C",
            // which only uses an index on parent_path built with COLLATE "C".
            let collate = if env.registry().has_bytewise_collation {
                SQL::new("")?
            } else {
                SQL::new(r#"COLLATE "C""#)?
            };
            let table = class.table();
            let sql = SQL::format(
                r#""" UPDATE %s child
                    SET parent_path = concat(%s, substr(child.parent_path,
                            length(node.parent_path) - length(node.id || '/') + 1))
                    FROM %s node
                    WHERE node.id IN %s
                    AND child.parent_path >= node.parent_path %s
                    AND child.parent_path < left(node.parent_path, -1) || '0' %s
                    RETURNING child.id, child.parent_path """#,
                [
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Value(Value::from(prefix.as_str())),
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Value(Value::Tuple(records.ids().iter().map(Id::to_value).collect())),
                    SqlArg::Sql(collate.clone()),
                    SqlArg::Sql(collate),
                ],
            )?;
            let updated = env.execute_query(&sql).await?;
            let mut updated_map: IndexMap<i64, String> = IndexMap::new();
            for row in updated {
                if let (Some(id_), Some(path)) =
                    (row.first().and_then(Value::as_i64), row.get(1).and_then(Value::as_str))
                {
                    updated_map.insert(id_, path.to_string());
                }
            }

            // update the cache of updated nodes, and determine what to recompute
            let field = class.get_field("parent_path")?;
            for (id_, path) in &updated_map {
                field_update_cache(field, &self.browse(vec![Id::Db(*id_)]), Value::from(path.as_str()), false)
                    .await?;
            }
            let updated_recs = self.browse(updated_map.keys().copied().map(Id::Db).collect::<Vec<_>>());
            updated_recs.modified(&["parent_path"], false, false).await?;
        }
        Ok(())
    }

    /// `_clean_properties()` (models.py:4573): remove all properties of
    /// ``self`` that are no longer in the related definition.
    pub async fn _clean_properties(&self) -> OdooResult<()> {
        let class = self.class();
        for field in class.fields.values() {
            if field.ty != FieldType::Properties {
                continue;
            }
            for record in self.iter() {
                // Python: `record[fname]._values` - the raw value dict of the
                // property (the record format of the port is the dict itself)
                let old_value = record.get(&field.name).await?;
                if !old_value.is_truthy() {
                    continue;
                }
                let Some(old_object) = old_value.as_object() else { continue };

                let definitions = crate::fields_properties::properties_definition_of(field, &record)
                    .await?
                    .unwrap_or(Value::Null);
                let all_names: Vec<String> = definitions
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|definition| definition.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect();
                let new_values: Object = old_object
                    .iter()
                    .filter(|(name, _)| all_names.contains(name))
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect();
                if new_values.len() != old_object.len() {
                    record.set(&field.name, Value::Object(new_values)).await?;
                }
            }
        }
        Ok(())
    }

    /// `_validate_properties_definition(properties_definition, field)`
    /// (models.py:4589): allow to validate additional properties attributes.
    /// The base implementation does nothing; addons override it. The port
    /// receives the field *name*, since a `FieldDef` cannot travel in a
    /// `Value`.
    pub async fn validate_properties_definition(
        &self,
        properties_definition: &mut [Value],
        _field_name: &str,
    ) -> OdooResult<()> {
        let _ = properties_definition;
        Ok(())
    }

    /// `_additional_allowed_keys_properties_definition()` (models.py:4592):
    /// allow to add more allowed key for properties.
    pub fn additional_allowed_keys_properties_definition(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// `_convert_to_cache_properties_definition(value)` (models.py:4596):
    /// allow to patch `convert_to_cache` of the properties definition.
    pub fn convert_to_cache_properties_definition(&self, value: Vec<Value>) -> OdooResult<Vec<Value>> {
        let _ = self;
        Ok(value)
    }

    /// `_convert_to_column_properties_definition(value)` (models.py:4600):
    /// allow to patch `convert_to_column` of the properties definition.
    pub fn convert_to_column_properties_definition(&self, value: Vec<Value>) -> OdooResult<Vec<Value>> {
        let _ = self;
        Ok(value)
    }

    /// `_load_records_write(values)` (models.py:4604): write ``values`` on the
    /// singleton ``self``, deferring the properties fields so that the new
    /// definition is used.
    pub async fn _load_records_write(&self, mut values: Object) -> OdooResult<()> {
        self.ensure_one()?;
        let class = self.class();
        let mut to_write: Object = Object::new();
        let fnames: Vec<String> = values.keys().cloned().collect();
        for fname in fnames {
            let Some(field) = class.field(&fname) else { continue };
            if field.ty != FieldType::Properties {
                continue;
            }
            let value = values.shift_remove(&fname).unwrap_or(Value::Null);
            let converted = field.convert_to_cache(&value, self, false).await?;
            let old_value = self.get(&fname).await?;
            let mut merged = match old_value.as_object() {
                Some(object) => object.clone(),
                None => Object::new(),
            };
            if let Some(converted_object) = converted.as_object() {
                for (key, value) in converted_object {
                    merged.insert(key.clone(), value.clone());
                }
            }
            to_write.insert(fname, Value::Object(merged));
        }

        self.write(values).await?;
        if !to_write.is_empty() {
            self.write(to_write).await?;
            // Because we don't know which properties was linked to which
            // definition, we can know clean properties (note that it is not
            // mandatory, we can wait that client change the record in a Form
            // view)
            self._clean_properties().await?;
        }
        Ok(())
    }

    /// `_load_records_create(vals_list)` (models.py:4621): create the records,
    /// then clean the properties when the model has some.
    pub async fn _load_records_create(&self, vals_list: Vec<Object>) -> OdooResult<Records> {
        let records = Box::pin(self.create(vals_list)).await?;
        if self.class().fields.values().any(|field| field.ty == FieldType::Properties) {
            records._clean_properties().await?;
        }
        Ok(records)
    }

    /// `_load_records(data_list, update=False)` (models.py:4627): create or
    /// update records of this model, and assign XMLIDs.
    ///
    /// :param data_list: list of dicts with keys `xml_id` (XMLID to assign),
    ///     `noupdate` (flag on XMLID), `values` (field values)
    /// :param update: should be ``True`` when upgrading a module
    ///
    /// :return: the records corresponding to ``data_list``
    pub async fn _load_records(&self, data_list: Vec<Object>, update: bool) -> OdooResult<Records> {
        let original_self = self.browse(());
        let class = self.class();
        let env = self.env();
        let imd = env.model("ir.model.data").sudo(true);

        // The algorithm below partitions 'data_list' into three sets: the ones
        // to create, the ones to update, and the others. For each set, we assign
        // data['record'] for each data. All those records are then retrieved for
        // the result.

        // determine existing xml_ids
        let xml_ids: Vec<Value> = data_list
            .iter()
            .filter_map(|data| data.get("xml_id").filter(|xml_id| xml_id.is_truthy()))
            .cloned()
            .collect();
        let mut existing: IndexMap<String, Vec<Value>> = IndexMap::new();
        {
            // Python passes the model recordset as second argument; the port
            // passes the model name (a recordset cannot travel in a `Value`)
            let ret = imd
                .call(
                    "_lookup_xmlids",
                    &[Value::from_vec(xml_ids), Value::from(self.model_name())],
                    &Object::new(),
                )
                .await?;
            let rows = match &ret {
                Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
                _ => Vec::new(),
            };
            for row in rows {
                let row_items = row.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
                let module = row_items.get(1).and_then(Value::as_str).unwrap_or_default();
                let name = row_items.get(2).and_then(Value::as_str).unwrap_or_default();
                existing.insert(format!("{module}.{name}"), row_items);
            }
        }

        // determine which records to create and update
        struct LoadData {
            xml_id: Option<String>,
            noupdate: Option<Value>,
            values: Object,
            record: Option<Records>,
        }
        let mut load_data: Vec<LoadData> = data_list
            .into_iter()
            .map(|data| LoadData {
                xml_id: data.get("xml_id").and_then(Value::as_str).map(str::to_string),
                noupdate: data.get("noupdate").cloned(),
                values: data.get("values").and_then(Value::as_object).cloned().unwrap_or_default(),
                record: None,
            })
            .collect();

        let mut to_create: Vec<usize> = Vec::new();
        let mut to_update: Vec<usize> = Vec::new();
        let mut imd_data_list: Vec<Object> = Vec::new();

        for (index, data) in load_data.iter_mut().enumerate() {
            let Some(xml_id) = data.xml_id.clone() else {
                let vals = &data.values;
                if let Some(id_) = vals.get("id").and_then(Value::as_i64) {
                    data.record = Some(self.browse(vec![Id::Db(id_)]));
                    to_update.push(index);
                } else if !update {
                    to_create.push(index);
                } else {
                    return Err(OdooError::validation(
                        "Cannot update a record without specifying its id or xml_id",
                    ));
                }
                continue;
            };
            let Some(row) = existing.get(&xml_id) else {
                to_create.push(index);
                continue;
            };
            let d_id = row.first().and_then(Value::as_i64).unwrap_or_default();
            let d_model = row.get(3).and_then(Value::as_str).unwrap_or_default().to_string();
            let d_res_id = row.get(4).and_then(Value::as_i64).unwrap_or_default();
            let d_noupdate = row.get(5).cloned().unwrap_or(Value::Null);
            let r_id = row.get(6).and_then(Value::as_i64).unwrap_or_default();
            if self.model_name() != d_model {
                return Err(OdooError::validation(format!(
                    "For external id {xml_id} when trying to create/update a record of model {} found record of different model {d_model} ({d_id})",
                    self.model_name(),
                )));
            }
            let record = self.browse(vec![Id::Db(d_res_id)]);
            if r_id != 0 {
                data.record = Some(record);
                let mut entry = Object::new();
                entry.insert("xml_id".to_string(), Value::from(xml_id));
                if let Some(noupdate) = &data.noupdate {
                    entry.insert("noupdate".to_string(), noupdate.clone());
                }
                imd_data_list.push(entry);
                if !(update && d_noupdate.is_truthy()) {
                    to_update.push(index);
                }
            } else {
                let imd_rec = imd.browse(vec![Id::Db(d_id)]);
                Box::pin(imd_rec.unlink()).await?;
                to_create.push(index);
            }
        }

        // update existing records
        for index in &to_update {
            let data = &mut load_data[*index];
            let record = data
                .record
                .clone()
                .ok_or_else(|| OdooError::internal("_load_records: a record to update has no record set"))?;
            record._load_records_write(data.values.clone()).await?;
        }

        // check for records to create with an XMLID from another module
        let module = env.context().get("install_module").and_then(Value::as_str);
        if let Some(module) = module {
            let prefix = format!("{module}.");
            for index in &to_create {
                let data = &load_data[*index];
                if let Some(xml_id) = &data.xml_id {
                    if !xml_id.starts_with(&prefix)
                        && !env.context().get("foreign_record_to_create").is_some_and(Value::is_truthy)
                    {
                        log::warn!(target: "odoo.models", "Creating record {} in module {}.", xml_id, module);
                    }
                }
            }
        }

        if env.context().get("import_file").is_some_and(Value::is_truthy) {
            let existing_modules = existing_module_names(env).await?;
            for index in &to_create {
                let data = &load_data[*index];
                let xml_id = data.xml_id.as_deref().unwrap_or_default();
                if !xml_id.is_empty() && !data.noupdate.as_ref().is_some_and(Value::is_truthy) {
                    let (module_name, sep, record_id) = split_xml_id(xml_id);
                    if sep && existing_modules.iter().any(|name| name == module_name) {
                        return Err(OdooError::user(format!(
                            "The record {xml_id} has the module prefix {module_name}. This is the part before the '.' in the external id. \
                             Because the prefix refers to an existing module, the record would be deleted when the module is upgraded. \
                             Use either no prefix and no dot or a prefix that isn't an existing module. \
                             For example, __import__, resulting in the external id __import__.{record_id}."
                        )));
                    }
                }
            }
        }

        // create records
        if !to_create.is_empty() {
            let vals_list: Vec<Object> = to_create.iter().map(|&index| load_data[index].values.clone()).collect();
            let records = self._load_records_create(vals_list).await?;
            for (position, &index) in to_create.iter().enumerate() {
                let record = records.iter().nth(position).expect("same length");
                let data = &mut load_data[index];
                data.record = Some(record.clone());
                if let Some(xml_id) = data.xml_id.clone() {
                    // add XML ids for parent records that have just been created
                    for (parent_model, parent_field) in class.inherits.clone() {
                        if !data.values.get(&parent_field).is_some_and(Value::is_truthy) {
                            let mut entry = Object::new();
                            entry.insert(
                                "xml_id".to_string(),
                                Value::from(format!("{}_{}", xml_id, parent_model.replace('.', "_"))),
                            );
                            entry.insert(
                                "record".to_string(),
                                record.recs(&parent_field).await?.id()?.to_value(),
                            );
                            entry.insert(
                                "noupdate".to_string(),
                                data.noupdate.clone().unwrap_or(Value::Bool(false)),
                            );
                            imd_data_list.push(entry);
                        }
                    }
                    let mut entry = Object::new();
                    entry.insert("xml_id".to_string(), Value::from(xml_id));
                    if let Some(noupdate) = &data.noupdate {
                        entry.insert("noupdate".to_string(), noupdate.clone());
                    }
                    // Python passes the record; a recordset cannot travel in a
                    // `Value` (contract 13), so the record id is passed
                    entry.insert("record".to_string(), record.id()?.to_value());
                    imd_data_list.push(entry);
                }
            }
        }

        // create or update XMLIDs
        imd.call(
            "_update_xmlids",
            &[Value::from_vec(imd_data_list), Value::from(update)],
            &Object::new(),
        )
        .await?;

        let mut loaded = Vec::with_capacity(load_data.len());
        for data in &load_data {
            if let Some(record) = &data.record {
                loaded.push(record.clone());
            }
        }
        let records = self.browse(()).concat(loaded)?;
        original_self.concat_one(&records)
    }
}

/// `xml_id.partition('.')`: the module name, whether there was a dot, and the
/// rest.
fn split_xml_id(xml_id: &str) -> (&str, bool, &str) {
    match xml_id.split_once('.') {
        Some((module, rest)) => (module, true, rest),
        None => (xml_id, false, ""),
    }
}

/// `self.env['ir.module.module'].sudo().search([]).mapped('name')`
/// (models.py:4703) - `search` is a base method of unit orm-search, called
/// through the chain like Python's dynamic lookup.
async fn existing_module_names(env: &crate::environments::Environment) -> OdooResult<Vec<String>> {
    let ret = env
        .model("ir.module.module")
        .sudo(true)
        .call("search", &[v!([])], &Object::new())
        .await?;
    let records = match ret {
        Ret::Records(records) => records,
        _ => return Err(OdooError::internal("search() did not return a recordset")),
    };
    let names = records.mapped("name").await?;
    Ok(names.iter().filter_map(Value::as_str).map(str::to_string).collect())
}

/// The `_inherits` model a field is inherited from (Python:
/// `field.related_field.model_name`): the comodel of the parent field the
/// related path starts with.
fn inherited_model_name(class: &ModelClass, field: &FieldDef) -> Option<String> {
    let related = field.related.as_ref()?;
    let parent_field = related.split('.').next()?;
    class
        .inherits
        .iter()
        .find(|(_model, f)| *f == parent_field)
        .map(|(model, _)| model.clone())
}

/// Whether ``field`` is in the `__precomputed__` set carried in the vals
/// (Python compares field objects; the port carries field names).
fn precomputed_is(precomputed: Value, field: &FieldDef) -> bool {
    precomputed
        .as_slice()
        .unwrap_or_default()
        .iter()
        .any(|name| name.as_str() == Some(field.name.as_str()))
}

/// The field update order (models.py:5561, `_fields_update_order__`):
/// `(write_sequence, field index)` - same key as models_write.rs.
fn update_order(class: &ModelClass, field: &FieldDef) -> (i64, usize) {
    let sequence = match field.ty {
        FieldType::Monetary | FieldType::Properties => 10,
        FieldType::One2many | FieldType::Many2many => 20,
        _ => 0,
    };
    (sequence, class.fields.get_index_of(&field.name).unwrap_or_default())
}

/// Whether the relational field bypasses the comodel search access
/// (`field.bypass_search_access`, fields_relational.py: default `True` for
/// stored fields, `False` otherwise).
fn bypass_search_access(field: &FieldDef) -> bool {
    match &field.args {
        FieldArgs::Many2one { bypass_search_access, .. }
        | FieldArgs::One2many { bypass_search_access, .. }
        | FieldArgs::Many2many { bypass_search_access, .. } => {
            bypass_search_access.unwrap_or(field.store == Some(true))
        }
        _ => false,
    }
}

/// `Field.convert_to_column_insert(value, record, values=None, validate=True)`
/// dispatched by type (fields.py:1135, with the BaseString and Monetary
/// overrides of fields_textual.py:75 and fields_numeric.py:247).
async fn convert_to_column_insert(
    field: &FieldDef,
    value: &Value,
    record: &Records,
    stored: &Object,
) -> OdooResult<Value> {
    match field.ty {
        FieldType::Char | FieldType::Text | FieldType::Html => {
            crate::fields_textual::base_string_convert_to_column_insert(field, value, record, Some(stored)).await
        }
        FieldType::Monetary => {
            crate::fields_numeric::monetary_convert_to_column_insert(field, value, record, Some(stored)).await
        }
        _ => {
            // the base Field.convert_to_column_insert (fields.py:1135):
            // convert_to_column, and the ir.default fallback for
            // company-dependent fields
            let column_value = field.convert_to_column(value, record, true).await?;
            if !field.company_dependent {
                return Ok(column_value);
            }
            todo!("TODO(port): models.py:4372 uses Field::convert_to_column_insert with ir.default fallbacks (fields.py:1143)")
        }
    }
}

/// `Field._update_cache(records, cache_value, dirty=False)` (fields.py:1783)
/// dispatched by type (the Binary and BaseString overrides). The port stores
/// the value through the transaction cache (`Cache::set`).
async fn field_update_cache(field: &FieldDef, record: &Records, cache_value: Value, dirty: bool) -> OdooResult<()> {
    match field.ty {
        FieldType::Binary | FieldType::Image => {
            crate::fields_binary::update_cache(field, record, cache_value, dirty).await
        }
        FieldType::Char | FieldType::Text | FieldType::Html => {
            crate::fields_textual::base_string_update_cache(field, record, &cache_value, dirty).await
        }
        _ => record.env().cache().set(record, field, cache_value, dirty).await,
    }
}

/// `Field.create(record_values)` (fields.py:1665) dispatched by type: the base
/// implementation writes each value; the x2many, Binary/Image and Properties
/// subclasses override it.
async fn field_create(field: &FieldDef, record_values: Vec<(Records, Value)>) -> OdooResult<()> {
    match field.ty {
        FieldType::One2many | FieldType::Many2many => crate::fields_relational::create(field, &record_values).await,
        FieldType::Binary => crate::fields_binary::create(field, &record_values).await,
        FieldType::Image => crate::fields_binary::image_create(field, &record_values).await,
        FieldType::Properties => {
            // Python: `Properties` has no `create` override; the base
            // `Field.create` (fields.py:1665) writes each value, reaching
            // `Properties.write` (the definition/container update)
            for (record, value) in &record_values {
                crate::fields_properties::write(field, record, value).await?;
            }
            Ok(())
        }
        // the base Field.create: `write()` every value
        _ => {
            for (record, value) in &record_values {
                crate::models_write::field_write_by_type(field, record, value).await?;
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// Call sites that need another porting unit: the stubs keep the Python call
// structure and tell exactly what is missing. The integrator replaces their
// bodies (see the status file, "For the integrator").
// ---------------------------------------------------------------------------

/// `self._add_missing_default_values(vals)` (models.py:4287) - unit orm-read
/// (`models_defaults.rs`).
async fn add_missing_default_values(recs: &Records, vals: Object) -> OdooResult<Object> {
    recs._add_missing_default_values(vals).await
}

/// `fields[0].determine_inverse(real_recs)` (models.py:4220): call the field's
/// inverse method (`fields.py:2109`, `determine` at fields.py:67). A named
/// inverse resolves through the method chain; a closure is called with the
/// recordset (the same shape as `_compute_field_value`).
async fn determine_inverse(field: &FieldDef, records: &Records) -> OdooResult<()> {
    let Some(inverse) = field.inverse.clone() else {
        return Err(OdooError::internal(format!(
            "{} has no inverse method",
            field.display_name(),
        )));
    };
    match inverse {
        MethodSpec::Name(name) => {
            records.call(name, &[], &Object::new()).await?;
            Ok(())
        }
        MethodSpec::Closure(func) => {
            let chain = Arc::new(MethodChain::from_methods(Vec::new()));
            let mut cx = MethodCtx::new(chain, 0);
            func(records, &[], &Object::new(), &mut cx).await?;
            Ok(())
        }
        MethodSpec::Static(_) | MethodSpec::Default(_) => Err(OdooError::internal(format!(
            "{}: inverse is not a method",
            field.display_name(),
        ))),
    }
}

/// `self.pool.field_inverses[field]` (models.py:4421) - whether the field has
/// inverse fields (registry_setup.rs, unit orm-registry).
fn field_inverses_of(registry: &Arc<crate::registry::Registry>, field: &FieldDef) -> bool {
    let key = crate::fields::field_key(&field.model_name, &field.name);
    registry
        .field_inverses()
        .map(|inverses| !inverses.get(&key).is_empty())
        .unwrap_or(false)
}

/// The key `determine_inverses` groups fields by - same canonicalization as
/// models_write.rs (Python groups by the `field.inverse` value).
fn inverse_key(inverse: &MethodSpec) -> String {
    match inverse {
        MethodSpec::Name(name) => (*name).to_string(),
        MethodSpec::Closure(func) => format!("<closure {:p}>", Arc::as_ptr(func)),
        MethodSpec::Static(_) | MethodSpec::Default(_) => "<static>".to_string(),
    }
}

/// Push the computed fields onto ``protected``, without duplicates (Python:
/// `protected.update(...)`).
fn push_computed(protected: &mut Vec<FieldDef>, computed: Vec<FieldDef>) {
    for field in computed {
        if !protected.iter().any(|f| f.name == field.name) {
            protected.push(field);
        }
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md 5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `create(vals_list)` (models.py:4090): create new records for the model.
    /// `@api.model_create_multi`: a single dict of values is accepted for
    /// backward compatibility and treated as a singleton list.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list = match vals_list {
            // backward compatibility: `vals_list` may be a dictionary
            Value::Object(_) => vec![Object::from_value(&vals_list)?],
            _ => {
                let items = Vec::<Value>::from_value(&vals_list)?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in items {
                    vals_list.push(Object::from_value(&item)?);
                }
                vals_list
            }
        };
        let records = recs.create(vals_list).await?;
        Ok(Ret::Records(records))
    }

    /// `_prepare_create_values(vals_list)` (models.py:4260).
    pub async fn _prepare_create_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut vals = Vec::with_capacity(vals_list.len());
        for item in vals_list {
            vals.push(Object::from_value(&item)?);
        }
        let result = recs._prepare_create_values(vals).await?;
        Ok(Ret::Value(Value::from_vec(result)))
    }

    /// `_add_precomputed_values(vals_list)` (models.py:4305).
    pub async fn _add_precomputed_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut vals = Vec::with_capacity(vals_list.len());
        for item in vals_list {
            vals.push(Object::from_value(&item)?);
        }
        recs._add_precomputed_values(&mut vals).await?;
        Ok(Ret::Value(Value::from_vec(vals)))
    }

    /// `_create(data_list)` (models.py:4349) - the port takes the stored values
    /// and rebuilds the classification (a `CreateData` cannot travel in a
    /// `Value`).
    pub async fn _create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("data_list", Vec::new())?;
        p.done()?;
        let mut data_list: Vec<CreateData> = Vec::with_capacity(vals_list.len());
        for item in vals_list {
            let stored = Object::from_value(&item)?;
            data_list.push(CreateData { stored, ..CreateData::default() });
        }
        let records = recs._create(&mut data_list).await?;
        Ok(Ret::Records(records))
    }

    /// `_compute_field_value(field)` (models.py:4454) - ``field`` is the field
    /// *name* (a `FieldDef` cannot travel in a `Value`).
    pub async fn _compute_field_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        p.done()?;
        let field = recs.class().get_field(&field_name)?;
        recs._compute_field_value(field).await?;
        Ok(Ret::None)
    }

    /// `_parent_store_create()` (models.py:4462).
    pub async fn _parent_store_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._parent_store_create().await?;
        Ok(Ret::None)
    }

    /// `_parent_store_update_prepare(vals_list)` (models.py:4486) - the port
    /// returns the record ids (Python returns a recordset).
    pub async fn _parent_store_update_prepare(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut vals = Vec::with_capacity(vals_list.len());
        for item in vals_list {
            vals.push(Object::from_value(&item)?);
        }
        let records = recs._parent_store_update_prepare(&vals).await?;
        Ok(Ret::Value(Value::from_vec(records.ids().iter().map(Id::to_value))))
    }

    /// `_parent_store_update()` (models.py:4521).
    pub async fn _parent_store_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._parent_store_update().await?;
        Ok(Ret::None)
    }

    /// `_clean_properties()` (models.py:4573).
    pub async fn _clean_properties(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._clean_properties().await?;
        Ok(Ret::None)
    }

    /// `_validate_properties_definition(properties_definition, field)`
    /// (models.py:4589) - ``field`` is the field *name* here.
    pub async fn _validate_properties_definition(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let properties_definition: Vec<Value> = p.get("properties_definition", Vec::new())?;
        let field_name: String = p.get("field", String::new())?;
        p.done()?;
        recs.validate_properties_definition(&mut properties_definition.clone(), &field_name).await?;
        Ok(Ret::None)
    }

    /// `_additional_allowed_keys_properties_definition()` (models.py:4592).
    pub async fn _additional_allowed_keys_properties_definition(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from_vec(recs.additional_allowed_keys_properties_definition())))
    }

    /// `_convert_to_cache_properties_definition(value)` (models.py:4596).
    pub async fn _convert_to_cache_properties_definition(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Vec<Value> = p.get("value", Vec::new())?;
        p.done()?;
        let converted = recs.convert_to_cache_properties_definition(value)?;
        Ok(Ret::Value(Value::from_vec(converted)))
    }

    /// `_convert_to_column_properties_definition(value)` (models.py:4600).
    pub async fn _convert_to_column_properties_definition(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Vec<Value> = p.get("value", Vec::new())?;
        p.done()?;
        let converted = recs.convert_to_column_properties_definition(value)?;
        Ok(Ret::Value(Value::from_vec(converted)))
    }

    /// `_load_records_write(values)` (models.py:4604).
    pub async fn _load_records_write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        recs._load_records_write(values).await?;
        Ok(Ret::None)
    }

    /// `_load_records_create(vals_list)` (models.py:4621).
    pub async fn _load_records_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut vals = Vec::with_capacity(vals_list.len());
        for item in vals_list {
            vals.push(Object::from_value(&item)?);
        }
        let records = recs._load_records_create(vals).await?;
        Ok(Ret::Records(records))
    }

    /// `_load_records(data_list, update=False)` (models.py:4627).
    pub async fn _load_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data_list: Vec<Value> = p.get("data_list", Vec::new())?;
        let update: bool = p.get("update", false)?;
        p.done()?;
        let mut data = Vec::with_capacity(data_list.len());
        for item in data_list {
            data.push(Object::from_value(&item)?);
        }
        let records = recs._load_records(data, update).await?;
        Ok(Ret::Records(records))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("create", create).model().create_multi(),
        Method::new("_prepare_create_values", _prepare_create_values).private(),
        Method::new("_add_precomputed_values", _add_precomputed_values).private(),
        Method::new("_create", _create).model().private(),
        Method::new("_compute_field_value", _compute_field_value).private(),
        Method::new("_parent_store_create", _parent_store_create).private(),
        Method::new("_parent_store_update_prepare", _parent_store_update_prepare).private(),
        Method::new("_parent_store_update", _parent_store_update).private(),
        Method::new("_clean_properties", _clean_properties).private(),
        Method::new("_validate_properties_definition", _validate_properties_definition).private(),
        Method::new(
            "_additional_allowed_keys_properties_definition",
            _additional_allowed_keys_properties_definition,
        )
        .private(),
        Method::new("_convert_to_cache_properties_definition", _convert_to_cache_properties_definition).private(),
        Method::new("_convert_to_column_properties_definition", _convert_to_column_properties_definition).private(),
        Method::new("_load_records_write", _load_records_write).private(),
        Method::new("_load_records_create", _load_records_create).private(),
        Method::new("_load_records", _load_records).private(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{MethodChain, ModelMeta};
    use crate::registry::Registry;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A `check_access` override that denies everything.
    fn deny_access<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
        -> crate::method::BoxedMethod<'a>
    {
        Box::pin(async { Err(OdooError::access("access denied by the test fixture")) })
    }

    /// An `ir.default` model whose `_get_model_defaults` returns an empty dict
    /// (the base addon is not ported; the defaults of `default_get` then come
    /// from the context and the field defaults only).
    fn register_empty_ir_default(registry: &mut Registry) {
        let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        crate::method! {
            async fn _get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Value(Value::Object(Object::new())))
            }
        }
        ir_default.methods.insert(
            "_get_model_defaults".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", _get_model_defaults)])),
        );
        registry.set_model("ir.default", Arc::new(ir_default));
    }

    /// A registry with `res.partner(name, active, compute_src)` where
    /// `compute_src` is a stored computed field computed by `_compute_src`
    /// (which copies `name`), and the base method chains installed. With
    /// `deny_access`, a `check_access` override denies everything (the port's
    /// `check_access` calls go through the chain, like Python's dynamic calls;
    /// the real `check_access` needs the base addon `ir.access`).
    fn test_env() -> (Environment, Arc<ModelClass>) {
        test_env_with(false)
    }

    fn test_env_with(deny: bool) -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields
            .insert("active".into(), defined("res.partner", FieldDef::boolean("active").store(true)));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        class.fields.insert(
            "compute_src".into(),
            defined("res.partner", FieldDef::char("compute_src").compute("_compute_src").store(true)),
        );
        let mut registry = Registry::init("test_db", Vec::new());
        // `default_get` consults `ir.default` (the base addon provides the
        // model); the stub returns no defaults
        register_empty_ir_default(&mut registry);
        registry.set_model("res.partner", Arc::new(class.clone()));
        // _load_records resolves ir.model.data (the base addon provides the
        // model); the empty class makes `env['ir.model.data']` resolve, the
        // `_lookup_xmlids` call is what fails
        registry.set_model(
            "ir.model.data",
            Arc::new(ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"))),
        );
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        // the compute method: copies `name` into `compute_src` (through the
        // cache directly: `Records::set` on a new record needs the computed
        // fields table of unit orm-registry)
        crate::method! {
            async fn _compute_src(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                let field = recs.class().get_field("compute_src")?;
                let name = recs.get("name").await?;
                recs.env().cache().set(recs, field, name, false).await?;
                Ok(Ret::None)
            }
        }
        chains
            .entry("_compute_src".to_string())
            .or_default()
            .push(Method::new("_compute_src", _compute_src));
        if deny {
            chains
                .entry("check_access".to_string())
                .or_default()
                .insert(0, Method::new("check_access", deny_access));
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.partner", Arc::new(class.clone()));
        (Environment::detached(Arc::new(registry)), Arc::new(class))
    }

    #[test]
    fn test_constants_and_helpers() {
        assert_eq!(INSERT_BATCH_SIZE, 100);
        // the inherited model of a field: through its related path and _inherits
        let mut class = ModelClass::new("res.user", ModelMeta::new("res.user"));
        class.inherits.insert("res.partner".to_string(), "partner_id".to_string());
        let field = FieldDef::char("name").related("partner_id.name");
        assert_eq!(inherited_model_name(&class, &field).as_deref(), Some("res.partner"));
        // an xml id splits on the first dot
        assert_eq!(split_xml_id("sale.order_x1"), ("sale", true, "order_x1"));
        assert_eq!(split_xml_id("plain"), ("plain", false, ""));
    }

    #[tokio::test]
    async fn test_create_empty_vals_list() {
        let (env, class) = test_env();
        let model = Records::new(env, class, ());
        // an empty vals list returns an empty recordset before any access check
        let records = model.create(Vec::new()).await.unwrap();
        assert!(records.is_empty());
        // the registered form too (a null value is an empty list)
        let ret = model.call("create", &[Value::Null], &Object::new()).await.unwrap();
        let Ret::Records(records) = ret else { panic!("expected records") };
        assert!(records.is_empty());
    }

    /// The access check blocks `create` on non-empty values (models.py:4119):
    /// the denial of the fixture `check_access` override propagates before
    /// anything else runs.
    #[tokio::test]
    async fn test_create_needs_check_access() {
        let (env, class) = test_env_with(true);
        let model = Records::new(env, class, ());
        let err = model.create(vec![vals! {"name": "x"}]).await.unwrap_err();
        assert!(matches!(err, OdooError::AccessError(_)), "{err}");
    }

    /// An unknown field in the values is refused after the access check - the
    /// access check still comes first (Python order).
    #[tokio::test]
    async fn test_create_unknown_field_checks_access_first() {
        let (env, class) = test_env_with(true);
        let model = Records::new(env, class, ());
        let err = model.create(vec![vals! {"nope": "x"}]).await.unwrap_err();
        assert!(matches!(err, OdooError::AccessError(_)), "{err}");
    }

    /// `_prepare_create_values` starts with `_add_missing_default_values`
    /// (models.py:4287, landed): the vals are completed with the defaults of
    /// the fields they do not mention (none here: no default on the fixture
    /// fields), and the magic `id` is discarded. `_log_access` is off so the
    /// magic columns stay out (they would need a database `now()`).
    #[tokio::test]
    async fn test_prepare_create_values_adds_defaults() {
        let mut registry = Registry::init("test_db_prepare", Vec::new());
        register_empty_ir_default(&mut registry);
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.meta.log_access = false;
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        registry.set_model("res.partner", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let model = env.model("res.partner");
        let prepared = model._prepare_create_values(vec![vals! {"name": "x", "id": 1}]).await.unwrap();
        assert_eq!(prepared.len(), 1);
        let vals = &prepared[0];
        assert_eq!(vals.get("name").and_then(Value::as_str), Some("x"));
        // the magic fields are removed (models.py:4290-4291)
        assert!(vals.get("id").is_none(), "{vals:?}");
        assert!(vals.get("parent_path").is_none(), "{vals:?}");
    }

    /// The registered form keeps the same flow.
    #[tokio::test]
    async fn test_prepare_create_values_registered_adds_defaults() {
        let mut registry = Registry::init("test_db_prepare_reg", Vec::new());
        register_empty_ir_default(&mut registry);
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.meta.log_access = false;
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        install_chains(&mut class);
        registry.set_model("res.partner", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let model = env.model("res.partner");
        let ret = model
            .call("_prepare_create_values", &[v!([v!({"name": "x"})])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        let first = value.idx(0).expect("one vals");
        assert_eq!(first.get("name").and_then(Value::as_str), Some("x"));
    }

    /// Install the base model method chains on a class (what the registry
    /// composition does), so that the registered forms can be called.
    fn install_chains(class: &mut ModelClass) {
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
    }

    /// `_add_precomputed_values` returns immediately when the model has no
    /// precompute field (models.py:4315).
    #[tokio::test]
    async fn test_add_precomputed_values_without_precompute_fields() {
        let (env, class) = test_env();
        let model = Records::new(env, class, ());
        let mut vals_list = vec![vals! {"name": "x"}];
        model._add_precomputed_values(&mut vals_list).await.unwrap();
        assert_eq!(vals_list.len(), 1);
        assert_eq!(vals_list[0].get("name").and_then(Value::as_str), Some("x"));
        assert!(vals_list[0].get("__precomputed__").is_none());
    }

    /// With a precompute field, giving one field of a same-compute group
    /// resets the others to `False` through the registry `field_computed`
    /// table (models.py:4322, landed).
    #[tokio::test]
    async fn test_add_precomputed_values_same_compute_group() {
        let mut registry = Registry::init("test_db_precompute", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert(
            "src".into(),
            defined(
                "res.partner",
                FieldDef::char("src").compute("_compute_src").store(true).precompute(true),
            ),
        );
        class.fields.insert(
            "other".into(),
            defined(
                "res.partner",
                FieldDef::char("other").compute("_compute_src").store(true).precompute(true),
            ),
        );
        registry.set_model("res.partner", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let model = env.model("res.partner");
        let mut vals_list = vec![vals! {"src": "x"}];
        model._add_precomputed_values(&mut vals_list).await.unwrap();
        // the same-compute sibling is set to False (models.py:4323)
        assert_eq!(vals_list[0].get("src").and_then(Value::as_str), Some("x"));
        assert_eq!(vals_list[0].get("other"), Some(&Value::Bool(false)), "{:?}", vals_list[0]);
    }

    /// `_create` on an abstract model is refused (models.py:4352).
    #[tokio::test]
    async fn test_create_refuses_abstract_model() {
        let mut registry = Registry::init("test_db_abstract", Vec::new());
        let mut class = ModelClass::new("x", ModelMeta::new("x").abstract_());
        class.fields.insert("id".into(), defined("x", FieldDef::id()));
        registry.set_model("x", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let model = env.model("x");
        let mut data_list = vec![CreateData::default()];
        data_list[0].stored.insert("id".to_string(), Value::Int(1));
        let err = model._create(&mut data_list).await.unwrap_err();
        assert!(err.to_string().contains("abstract model"), "{err}");
        // the empty data list is refused too (Python assert)
        let err = model._create(&mut Vec::new()).await.unwrap_err();
        assert!(err.to_string().contains("non-empty"), "{err}");
    }

    /// `_compute_field_value` runs the compute method through the chain.
    #[tokio::test]
    async fn test_compute_field_value_runs_compute() {
        let (env, class) = test_env();
        // a new record holds values in cache, so the compute reads `name`
        let record = Records::new(env.clone(), Arc::clone(&class), Vec::<Id>::new())
            .new_record(vals! {"name": "hello"}, None, None)
            .await
            .unwrap();
        let field = class.get_field("compute_src").unwrap();
        record._compute_field_value(field).await.unwrap();
        let computed = record.get("compute_src").await.unwrap();
        assert_eq!(computed.as_str(), Some("hello"));
        // the registered form passes the field name
        record.call("_compute_field_value", &[v!("compute_src")], &Object::new()).await.unwrap();
        let computed = record.get("compute_src").await.unwrap();
        assert_eq!(computed.as_str(), Some("hello"));
    }

    /// `_compute_field_value` on a stored field with real ids first runs the
    /// compute, whose `name` read fetches from the database (fields.py:1876,
    /// unit orm-read) — that fails on the connection-less cursor, before
    /// the validation is reached.
    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_compute_field_value_validates_on_real_records() {
        let (env, class) = test_env();
        let record = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let field = class.get_field("compute_src").unwrap();
        record._compute_field_value(field).await.unwrap();
    }

    /// `_parent_store_create` and `_parent_store_update` do nothing on a model
    /// without `_parent_store` / without records.
    #[tokio::test]
    async fn test_parent_store_noops() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        // the model has no _parent_store
        recs._parent_store_create().await.unwrap();
        // the empty recordset groups into nothing
        recs.browse(())._parent_store_update().await.unwrap();
        // the empty vals list prepares nothing
        let prepared = recs.browse(())._parent_store_update_prepare(&[]).await.unwrap();
        assert!(prepared.is_empty());
        let _ = env;
    }

    /// `_parent_store_update_prepare` flushes the parent field then queries the
    /// database - impossible on a detached cursor (needs PostgreSQL).
    #[tokio::test]
    async fn test_parent_store_update_prepare_needs_a_database() {
        let mut registry = Registry::init("test_db_parent", Vec::new());
        let mut class = ModelClass::new("res.category", ModelMeta::new("res.category").parent_store());
        class.fields.insert("id".into(), defined("res.category", FieldDef::id()));
        class.fields.insert(
            "parent_id".into(),
            defined("res.category", FieldDef::many2one("parent_id", "res.category").store(true)),
        );
        class.fields.insert(
            "parent_path".into(),
            defined("res.category", FieldDef::char("parent_path").store(true)),
        );
        registry.set_model("res.category", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let recs = env.model("res.category").browse(vec![Id::Db(1)]);
        // the detached cursor refuses the query
        assert!(recs._parent_store_update_prepare(&[vals! {"parent_id": 2}]).await.is_err());
    }

    /// `_clean_properties` does nothing on a model without properties fields.
    #[tokio::test]
    async fn test_clean_properties_without_properties() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        recs._clean_properties().await.unwrap();
    }

    /// The properties-definition hooks: the base implementations are
    /// transparent.
    #[tokio::test]
    async fn test_properties_definition_hooks() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, ());
        let mut definition = vec![v!({"name": "x", "type": "char"})];
        recs.validate_properties_definition(&mut definition, "prop").await.unwrap();
        assert_eq!(definition.len(), 1);
        assert!(recs.additional_allowed_keys_properties_definition().is_empty());
        let converted = recs.convert_to_cache_properties_definition(definition.clone()).unwrap();
        assert_eq!(converted.len(), 1);
        let converted = recs.convert_to_column_properties_definition(converted).unwrap();
        assert_eq!(converted.len(), 1);
        // the registered forms
        let ret = recs
            .call("_convert_to_cache_properties_definition", &[v!([v!({"name": "x"})])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.as_slice().map(<[Value]>::len), Some(1));
        let ret = recs
            .call("_additional_allowed_keys_properties_definition", &[], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!(value.as_slice().unwrap_or_default().is_empty());
    }

    /// `_load_records_write` requires a singleton (models.py:4605).
    #[tokio::test]
    async fn test_load_records_write_requires_singleton() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1), Id::Db(2)]);
        let err = recs._load_records_write(vals! {"name": "x"}).await.unwrap_err();
        assert!(err.to_string().contains("Expected singleton"), "{err}");
    }

    /// `_load_records` needs the `ir.model.data` methods (the `base` addon) -
    /// the `_lookup_xmlids` call fails on an empty registry, before any record
    /// work (models.py:4649).
    #[tokio::test]
    async fn test_load_records_needs_ir_model_data() {
        let (env, class) = test_env();
        let model = Records::new(env, class, ());
        let err = model
            ._load_records(vec![vals! {"values": v!({"name": "x"})}], false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("_lookup_xmlids"), "{err}");
        // the registered form
        let err = model
            .call("_load_records", &[v!([v!({"values": v!({"name": "x"})})])], &vals! {"update": false})
            .await
            .unwrap_err();
        assert!(err.to_string().contains("_lookup_xmlids"), "{err}");
    }

    /// `_load_records` with an unknown xml id fails the same way: the lookup
    /// runs before the record work (models.py:4649).
    #[tokio::test]
    async fn test_load_records_xml_id_needs_lookup() {
        let (env, class) = test_env();
        let model = Records::new(env, class, ());
        let err = model
            ._load_records(vec![vals! {"xml_id": "sale.x1", "values": v!({"name": "x"})}], false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("_lookup_xmlids"), "{err}");
    }
}
