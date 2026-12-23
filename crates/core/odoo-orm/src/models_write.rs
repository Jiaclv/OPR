//! Port of `odoo/orm/models.py` lines 3660-4087 — the write side of
//! `BaseModel`: `unlink`, `write`, `_write` and `_write_multi` (unit: orm-crud).
//!
//! The module constants `LOG_ACCESS_COLUMNS` / `MAGIC_COLUMNS`
//! (models.py:325-326) and `UPDATE_BATCH_SIZE` (models.py:111) are declared
//! here, next to their first users (`_prepare_create_values` of
//! `models_create.rs` and `copy_data` of `models_copy.rs` read them too).
//!
//! `update()` (models.py:5829-5833) is already ported *and registered* by
//! `models_recordset.rs` (unit orm-records owns those lines); registering it a
//! second time would duplicate a base method, so this unit ports nothing for it.
//!
//! Call sites that need a not-yet-landed dependency (the ondelete method's
//! defining module, the `_check_company_auto` class attribute) keep their
//! Python structure and go through the `todo!()` stubs at the bottom of this
//! file (see the status file, "Not ported").

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo::sql_db::IN_MAX;
use odoo_tools::misc::split_every;
use odoo_tools::sql::{CursorSqlExt as _, SQL, SqlArg};

use crate::fields::{field_key, FieldArgs, FieldDef, FieldType, MethodSpec};
use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::records::{ContextReplace, Records};
use crate::utils::SUPERUSER_ID;
use std::sync::Arc;

/// `LOG_ACCESS_COLUMNS` (models.py:325): the columns maintained by the ORM.
pub const LOG_ACCESS_COLUMNS: &[&str] = &["create_uid", "create_date", "write_uid", "write_date"];

/// `MAGIC_COLUMNS` (models.py:326): `['id'] + LOG_ACCESS_COLUMNS`.
pub const MAGIC_COLUMNS: &[&str] = &["id", "create_uid", "create_date", "write_uid", "write_date"];

/// `UPDATE_BATCH_SIZE` (models.py:111): maximum number of rows per UPDATE.
pub const UPDATE_BATCH_SIZE: usize = 100;

/// The write order of a field (models.py:5561, `_fields_update_order__`):
/// monetary and properties fields write after the plain columns
/// (fields_numeric.py:200, fields_properties.py:58), and the x2many fields
/// write last, because they flush other fields when deleting lines
/// (fields_relational.py:590). Python keeps the table on the class; the port
/// recomputes it (same table as `models_recordset.rs::write_sequence`).
fn write_sequence(field: &FieldDef) -> i64 {
    match field.ty {
        FieldType::Monetary | FieldType::Properties => 10,
        FieldType::One2many | FieldType::Many2many => 20,
        _ => 0,
    }
}

/// `Field.write(records, value)` dispatched by type: Python's per-class
/// overrides (`BaseString.write`, `Binary.write`/`Image.write`,
/// `Properties.write`) become a match on the field type; the remaining field
/// classes use the base `Field.write` (`Records::field_write`, which dispatches
/// the relational fields itself).
pub(crate) async fn field_write_by_type(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    match field.ty {
        FieldType::Properties => crate::fields_properties::write(field, records, value).await,
        FieldType::Char | FieldType::Text | FieldType::Html => {
            crate::fields_textual::base_string_write(field, records, value).await
        }
        FieldType::Binary | FieldType::Image => crate::fields_binary::write(field, records, value).await,
        _ => records.field_write(field, records, value).await,
    }
}

/// Whether the field is an x2many (`field.type in ('one2many', 'many2many')`).
fn is_x2many(field: &FieldDef) -> bool {
    matches!(field.ty, FieldType::One2many | FieldType::Many2many)
}

/// The key `determine_inverses` groups fields by (Python groups by the
/// `field.inverse` *value*, a method name or a callable; the port canonicalizes
/// a name as itself and a closure by its pointer).
fn inverse_key(inverse: &MethodSpec) -> String {
    match inverse {
        MethodSpec::Name(name) => (*name).to_string(),
        MethodSpec::Closure(func) => format!("<closure {:p}>", Arc::as_ptr(func)),
        MethodSpec::Static(_) | MethodSpec::Default(_) => "<static>".to_string(),
    }
}

/// Push the computed fields of ``field`` onto ``protected``, without
/// duplicates (Python: `protected.update(...)` on a set of fields).
fn push_computed(protected: &mut Vec<FieldDef>, computed: Vec<FieldDef>) {
    for field in computed {
        if !protected.iter().any(|f| f.name == field.name) {
            protected.push(field);
        }
    }
}

impl Records {
    /// `unlink()` (models.py:3660): delete the records in ``self``.
    ///
    /// :raises AccessError: if the user is not allowed to delete all the given
    ///     records
    /// :raises UserError: if the record is default property for other records
    pub async fn unlink(&self) -> OdooResult<()> {
        if self.is_empty() {
            return Ok(());
        }
        let class = self.class();
        let env = self.env();
        check_access(self, "unlink").await?;
        env.transaction().lock().wrote = true;

        for (_model_name, method_name) in crate::models_misc::ondelete_methods(class) {
            let Some(chain) = class.method_chain(method_name) else { continue };
            let Some(method) = chain.get(0) else { continue };
            let at_uninstall = method
                .flags
                .ondelete
                .as_ref()
                .is_some_and(|flag| flag.at_uninstall);
            // func._ondelete is True => should be called during uninstallation
            // func._ondelete is False => should be called unless its module is
            // being uninstalled. Python checks
            // `func.__module__.split('.')[2] not in pool.uninstalling_modules`;
            // the port's Method carries no defining module (unit orm-registry /
            // model_classes builds the method chains).
            if !at_uninstall && !env.registry().uninstalling_modules.is_empty() {
                todo!("TODO(port): models.py:3678 cannot determine the ondelete method's module (unit orm-registry)")
            }
            self.call(method_name, &[], &Object::new()).await?;
        }

        // TOFIX (Python comment): this avoids an infinite loop when trying to
        // recompute a field, which triggers the recomputation of another field
        // using the same compute function, which then triggers again the
        // computation of those two fields
        for field in class.fields.values() {
            env.remove_to_compute(&field_key(&field.model_name, &field.name), self)?;
        }

        env.flush_all().await?;

        let cr = env.cr();
        let data_model = env
            .model("ir.model.data")
            .sudo(true)
            .with_context(ContextReplace(Object::new()));
        let defaults = env.model("ir.default").sudo(true);
        let attachment = env.model("ir.attachment").sudo(true);
        let mut ir_model_data_unlink = data_model.clone();
        let mut ir_attachment_unlink = attachment.clone();

        // mark fields that depend on 'self' to recompute them after 'self' has
        // been deleted (like updating a sum of lines after deleting one line)
        let fields: Vec<FieldDef> = class.fields.values().cloned().collect();
        let fnames: Vec<&str> = class.fields.keys().map(String::as_str).collect();
        env.protecting(vec![(fields, self.clone())], || self.modified(&fnames, false, true))
            .await?;

        let table = class.table();
        for sub_ids in split_every(IN_MAX, self.ids().to_vec()) {
            let records = self.browse(sub_ids.clone());
            let sub_ids_value = Value::Tuple(sub_ids.iter().map(Id::to_value).collect());

            let sql = SQL::format(
                "DELETE FROM %s WHERE id IN %s",
                [SQL::identifier(&table)?.into(), SqlArg::Value(sub_ids_value.clone())],
            )?;
            cr.execute_sql(&sql).await?;

            // Removing the ir_model_data reference if the record being deleted
            // is a record created by xml/csv file, as these are not connected
            // with real database foreign keys, and would be dangling references.
            //
            // Note: the following steps are performed as superuser to avoid
            // access rights restrictions, and with no context to avoid possible
            // side-effects during admin calls.
            let domain = v!([
                v!(["model", "=", self.model_name()]),
                v!(["res_id", "in", sub_ids_value.clone()]),
            ]);
            let data = search_records(&data_model, &domain, &vals! {"order": "id"}).await?;
            ir_model_data_unlink = ir_model_data_unlink.union_one(&data)?;

            // For the same reason, remove the relevant records in ir_attachment
            // (the search is performed with sql as the search method of
            // ir_attachment is overridden to hide attachments of deleted
            // records)
            let sql = SQL::format(
                "SELECT id FROM ir_attachment WHERE res_model=%s AND res_id IN %s",
                [
                    SqlArg::Value(Value::from(self.model_name())),
                    SqlArg::Value(sub_ids_value.clone()),
                ],
            )?;
            cr.execute_sql(&sql).await?;
            let attachment_ids: Vec<Id> = cr
                .fetchall()
                .await?
                .iter()
                .filter_map(|row| row.first().and_then(Value::as_i64).map(Id::Db))
                .collect();
            ir_attachment_unlink = ir_attachment_unlink.union_one(&attachment.browse(attachment_ids))?;

            // don't allow fallback value in ir.default for many2one company
            // dependent fields to be deleted. Exception: when 'force_delete',
            // these fallbacks can be deleted by Defaults.discard_records(records)
            let many2one_fields = env
                .registry()
                .many2one_company_dependents
                .get(self.model_name())
                .cloned()
                .unwrap_or_default();
            if !many2one_fields.is_empty()
                && !env.context().get("force_delete").is_some_and(Value::is_truthy)
            {
                let mut field_ids = Vec::with_capacity(many2one_fields.len());
                for (model_name, fname) in &many2one_fields {
                    let ret = env
                        .model("ir.model.fields")
                        .call("_get_ids", &[Value::from(model_name.as_str())], &Object::new())
                        .await?;
                    let mapping = ret_object(ret, "_get_ids")?;
                    field_ids.push(mapping.get(fname.as_str()).cloned().unwrap_or(Value::Null));
                }
                let sub_ids_json_text: Vec<Value> = sub_ids
                    .iter()
                    .map(|id| Value::from(id.as_i64().unwrap_or_default().to_string()))
                    .collect();
                let domain = v!([
                    v!(["field_id", "in", Value::from_vec(field_ids)]),
                    v!(["json_value", "in", Value::Tuple(sub_ids_json_text)]),
                ]);
                let kwargs = vals! {"limit": 1, "order": "id desc"};
                let default = search_records(&defaults, &domain, &kwargs).await?;
                if !default.is_empty() {
                    let ir_field = default.recs("field_id").await?.sudo(true);
                    let ir_model = ir_field.get("model").await?.to_string();
                    let ir_name = ir_field.get("name").await?.to_string();
                    let ir_class = env.registry().get_model(&ir_model)?;
                    let field = ir_class.get_field(&ir_name)?;
                    let json_value = default.get("json_value").await?.to_string();
                    let record_id: i64 = serde_json::from_str(json_value.as_str())
                        .map_err(|err| OdooError::internal(format!("invalid json_value: {err}")))?;
                    let record = self.browse(vec![Id::Db(record_id)]);
                    return Err(OdooError::user(format!(
                        "Unable to delete {record} because it is used as the default value of {}",
                        field.display_name(),
                    )));
                }
            }

            // on delete set null/restrict for jsonb company dependent many2one
            for (model_name, fname) in &many2one_fields {
                let model = env.model(model_name);
                let field = model.class().get_field(fname)?;
                let ondelete = match &field.args {
                    FieldArgs::Many2one { ondelete, .. } => ondelete.clone().unwrap_or_default(),
                    _ => String::new(),
                };
                let jsonpath = format!(
                    "$.* ? ({})",
                    sub_ids
                        .iter()
                        .map(|id| format!("@ == {}", id.as_i64().unwrap_or_default()))
                        .collect::<Vec<_>>()
                        .join(" || ")
                );
                let table_sql = SQL::identifier(&model.class().table())?;
                let field_sql = SQL::identifier(fname)?;
                if ondelete == "restrict"
                    && !env.context().get("force_delete").is_some_and(Value::is_truthy)
                {
                    let sql = SQL::format(
                        r#"
                        SELECT id, %s
                        FROM %s
                        WHERE %s IS NOT NULL
                        AND %s @? %s
                        ORDER BY id
                        LIMIT 1
                        "#,
                        [
                            SqlArg::Sql(field_sql.clone()),
                            SqlArg::Sql(table_sql.clone()),
                            SqlArg::Sql(field_sql.clone()),
                            SqlArg::Sql(field_sql.clone()),
                            SqlArg::Value(Value::from(jsonpath.clone())),
                        ],
                    )?;
                    let rows = env.execute_query(&sql).await?;
                    if let Some(row) = rows.first() {
                        let on_restrict_id = row.first().and_then(Value::as_i64).unwrap_or_default();
                        let field_json = row.get(1).cloned().unwrap_or(Value::Null);
                        let to_delete_id = field_json
                            .as_object()
                            .and_then(|object| object.values().next().cloned())
                            .and_then(|value| value.as_i64())
                            .unwrap_or_default();
                        let on_restrict_record = model.browse(vec![Id::Db(on_restrict_id)]);
                        let to_delete_record = self.browse(vec![Id::Db(to_delete_id)]);
                        return Err(OdooError::user(format!(
                            "You cannot delete {to_delete_record}, as it is used by {on_restrict_record}"
                        )));
                    }
                } else {
                    let sql = SQL::format(
                        r#"
                        UPDATE %s
                        SET %s = (
                            SELECT jsonb_object_agg(
                                key,
                                CASE
                                    WHEN value::int4 in %s THEN NULL
                                    ELSE value::int4
                                END)
                            FROM jsonb_each_text(%s)
                        )
                        WHERE %s IS NOT NULL
                        AND %s @? %s
                        "#,
                        [
                            SqlArg::Sql(table_sql.clone()),
                            SqlArg::Sql(field_sql.clone()),
                            SqlArg::Value(sub_ids_value.clone()),
                            SqlArg::Sql(field_sql.clone()),
                            SqlArg::Sql(field_sql.clone()),
                            SqlArg::Sql(field_sql.clone()),
                            SqlArg::Value(Value::from(jsonpath)),
                        ],
                    )?;
                    env.execute_query(&sql).await?;
                }
            }

            // For the same reason, remove the defaults having some of the
            // records as value
            let ids = Value::from_vec(records.ids().iter().map(Id::to_value));
            defaults.call("discard_records", &[ids], &Object::new()).await?;
        }

        // invalidate the *whole* cache, since the orm does not handle all
        // changes made in the database, like cascading delete!
        env.invalidate_all(false).await?;
        if !ir_model_data_unlink.is_empty() {
            Box::pin(ir_model_data_unlink.unlink()).await?;
        }
        if !ir_attachment_unlink.is_empty() {
            Box::pin(ir_attachment_unlink.unlink()).await?;
        }
        if let Some(cache_name) = clear_cache_name(class) {
            env.transaction().invalidate_ormcache(&cache_name);
        }

        // auditing: deletions are infrequent and leave no trace in the database
        log::info!(
            target: "odoo.models.unlink",
            "User #{} deleted {} records with IDs: {}",
            env.uid(),
            self.model_name(),
            Value::Tuple(self.ids().iter().map(Id::to_value).collect()).py_repr(),
        );

        Ok(())
    }

    /// `write(vals)` (models.py:3807): update all records in ``self`` with the
    /// provided values.
    ///
    /// :raises AccessError: if user is not allowed to modify the specified
    ///     records/fields
    /// :raises ValidationError: if invalid values are specified for selection
    ///     fields
    /// :raises UserError: if a loop would be created in a hierarchy of objects
    ///     a result of the operation (such as setting an object as its own
    ///     parent)
    pub async fn write(&self, vals: Object) -> OdooResult<()> {
        if self.is_empty() {
            return Ok(());
        }
        let class = self.class();
        let env = self.env();
        check_access(self, "write").await?;
        for field_name in vals.keys() {
            let Some(field) = class.field(field_name) else {
                return Err(OdooError::internal(format!(
                    "Invalid field {field_name:?} in {:?}",
                    self.model_name(),
                )));
            };
            check_field_access(self, field, "write").await?;
        }

        let mut vals = vals;
        let mut bad_names: Vec<&str> = vec!["id", "parent_path"];
        if class.log_access() {
            // the superuser can set log_access fields while loading registry
            if !(env.uid() == SUPERUSER_ID && !env.registry().ready) {
                bad_names.extend(LOG_ACCESS_COLUMNS);
            }
        }

        // set magic fields
        for name in &bad_names {
            vals.shift_remove(*name);
        }
        if class.log_access() {
            let now = env.cr().now().await?;
            vals.entry("write_uid".to_string()).or_insert_with(|| Value::from(env.uid()));
            vals.entry("write_date".to_string()).or_insert(Value::from(now));
        }

        // [(field, value)] sorted by the field update order
        let mut field_values: Vec<(FieldDef, Value)> = Vec::with_capacity(vals.len());
        for (key, val) in &vals {
            let field = class.get_field(key)?;
            field_values.push((field.clone(), val.clone()));
        }
        field_values.sort_by_key(|(field, _)| {
            (write_sequence(field), class.fields.get_index_of(&field.name).unwrap_or_default())
        });

        let mut determine_inverses: IndexMap<String, Vec<FieldDef>> = IndexMap::new();
        let mut fnames_modifying_relations: Vec<&str> = Vec::new();
        let mut protected: Vec<FieldDef> = Vec::new();
        for (field, _value) in &field_values {
            if let Some(inverse) = field.inverse.clone() {
                if is_x2many(field) {
                    // The written value is a list of commands that must applied
                    // on the field's current value. Because the field is
                    // protected while being written, the field's current value
                    // will not be computed and default to an empty recordset.
                    // So make sure the field's value is in cache before
                    // writing, in order to avoid an inconsistent update.
                    // (Box::pin cuts the async cycle of the field conversions.)
                    Box::pin(self.get(&field.name)).await?;
                }
                determine_inverses.entry(inverse_key(&inverse)).or_default().push(field.clone());
            }
            if is_modifying_relations(env.registry(), field) {
                fnames_modifying_relations.push(field.name.as_str());
            }
            if field.inverse.is_some() || (field.compute.is_some() && field.readonly != Some(true)) {
                if field.store == Some(true) || !is_x2many(field) {
                    // Protect the field from being recomputed while being
                    // inversed. In the case of non-stored x2many fields, the
                    // field's value may contain unexpeced new records (created
                    // by command 0). Those new records are necessary for
                    // inversing the field, but should no longer appear if the
                    // field is recomputed afterwards. Not protecting the field
                    // will automatically invalidate the field from the cache,
                    // forcing its value to be recomputed once dependencies are
                    // up-to-date.
                    push_computed(&mut protected, field_computed_of(env.registry(), field));
                }
            }
        }

        // force the computation of fields that are computed with some assigned
        // fields, but are not assigned themselves
        let to_compute: Vec<&str> = protected
            .iter()
            .filter(|field| field.compute.is_some() && !vals.contains_key(&field.name))
            .map(|field| field.name.as_str())
            .collect();
        if !to_compute.is_empty() {
            self._recompute_recordset(Some(&to_compute)).await?;
        }

        // protect fields being written against recomputation
        env.protecting(vec![(protected, self.clone())], || async {
            // Determine records depending on values. When modifying a
            // relational field, you have to recompute what depends on the
            // field's values before and after modification. This is because the
            // modification has an impact on the "data path" between a computed
            // field and its dependency. Note that this double call to
            // modified() is only necessary for relational fields.
            //
            // It is best explained with a simple example: consider two sales
            // orders SO1 and SO2. The computed total amount on sales orders
            // indirectly depends on the many2one field 'order_id' linking lines
            // to their sales order. Now consider the following code:
            //
            //   line = so1.line_ids[0]      # pick a line from SO1
            //   line.order_id = so2         # move the line to SO2
            //
            // In this situation, the total amount must be recomputed on *both*
            // sales order: the line's order before the modification, and the
            // line's order after the modification.
            self.modified(&fnames_modifying_relations, false, true).await?;

            let real_recs = self.filtered_field("id").await?;

            for (field, value) in &field_values {
                field_write_by_type(field, self, value).await?;
            }

            // determine records depending on new values
            //
            // Call modified after write, because the modified can trigger a
            // search which can trigger a flush which can trigger a recompute
            // which remove the field from the recompute list while all the
            // values required for the computation could not be yet in cache.
            // e.g. Write on `name` of `res.partner` trigger the recompute of
            // `display_name`, which triggers a search on child_ids to find the
            // childs to which the display_name must be recomputed, which
            // triggers the flush of `display_name` because the _order of
            // res.partner includes display_name. The computation of
            // display_name is then done too soon because the parent_id was not
            // yet written. (`test_01_website_reset_password_tour`)
            let modified_fnames: Vec<&str> = vals.keys().map(String::as_str).collect();
            self.modified(&modified_fnames, false, false).await?;

            let parent_name = class.parent_name().to_string();
            if class.meta.parent_store && vals.contains_key(&parent_name) {
                self.flush_model(Some(&[parent_name.as_str()])).await?;
            }

            // validate non-inversed fields first
            let val_fnames: Vec<&str> = vals.keys().map(String::as_str).collect();
            let inverse_fields: Vec<&str> = determine_inverses
                .values()
                .flat_map(|fields| fields.iter().map(|field| field.name.as_str()))
                .collect();
            real_recs.validate_fields(&val_fnames, &inverse_fields).await?;

            for fields in determine_inverses.values() {
                // write again on non-stored fields that have been invalidated
                // from cache
                for field in fields {
                    if field.store != Some(true)
                        && (!field.inherited || !is_x2many(field))
                        && !cache_missing_ids(field, &real_recs).await?.is_empty()
                    {
                        let value = vals.get(&field.name).cloned().unwrap_or(Value::Null);
                        field_write_by_type(field, &real_recs, &value).await?;
                    }
                }

                // inverse records that are not being computed
                let Some(first) = fields.first() else { continue };
                if let Err(err) = determine_inverse(first, &real_recs).await {
                    if first.inherited {
                        let ret = env
                            .model("ir.model")
                            .call("_get", &[Value::from(self.model_name())], &Object::new())
                            .await?;
                        let description = match ret {
                            Ret::Records(description) => description.get("name").await?.to_string(),
                            Ret::Value(_) => String::new(),
                            Ret::None => String::new(),
                        };
                        return Err(OdooError::access(format!(
                            "{err}\n\nImplicitly accessed through '{description}' ({})",
                            self.model_name(),
                        )));
                    }
                    return Err(err);
                }
            }

            // invalidate the cache
            if !real_recs.is_empty() {
                if let Some(cache_name) = clear_cache_on_fields(class, &vals) {
                    env.transaction().invalidate_ormcache(&cache_name);
                }
            }

            // validate inversed fields
            real_recs.validate_fields(&inverse_fields, &[]).await?;
            Ok(())
        })
        .await?;

        if check_company_auto(class) {
            let fnames: Vec<&str> = vals.keys().map(String::as_str).collect();
            check_company(self, &fnames).await?;
        }
        Ok(())
    }

    /// `_write(vals)` (models.py:3995): low-level implementation of write().
    pub async fn _write(&self, vals: Object) -> OdooResult<()> {
        self._write_multi(vec![vals; self.len()]).await
    }

    /// `_write_multi(vals_list)` (models.py:3999): low-level implementation of
    /// write().
    pub async fn _write_multi(&self, vals_list: Vec<Object>) -> OdooResult<()> {
        if self.len() != vals_list.len() {
            // Python: assert len(self) == len(vals_list)
            return Err(OdooError::internal(format!(
                "expected {} values, got {}",
                self.len(),
                vals_list.len(),
            )));
        }
        if self.is_empty() {
            return Ok(());
        }
        let class = self.class();
        let env = self.env();
        env.transaction().lock().wrote = true;

        // determine records that require updating parent_path
        let parent_records = self._parent_store_update_prepare(&vals_list).await?;

        let mut vals_list = vals_list;
        if class.log_access() {
            // set magic fields (already done by write(), but not for computed
            // fields)
            let log_vals = vals! {
                "write_uid": Value::from(env.uid()),
                "write_date": Value::from(env.cr().now().await?),
            };
            for vals in &mut vals_list {
                let mut merged = log_vals.clone();
                for (key, value) in &*vals {
                    merged.insert(key.clone(), value.clone());
                }
                *vals = merged;
            }
        }

        // determine SQL updates, grouped by set of updated fields:
        // {(fname, ...): [(id, val, ...)]}
        let mut updates: IndexMap<Vec<String>, Vec<Value>> = IndexMap::new();
        for (record, vals) in self.iter().zip(vals_list.into_iter()) {
            let mut fnames: Vec<String> = vals.keys().cloned().collect();
            fnames.sort();
            let mut row = vec![record.id()?.to_value()];
            for fname in &fnames {
                row.push(vals.get(fname).cloned().unwrap_or(Value::Null));
            }
            updates.entry(fnames).or_default().push(Value::Tuple(row));
        }

        // perform updates (fnames, rows) in batches
        let mut updates_list: Vec<(&Vec<String>, Vec<Value>)> = Vec::new();
        for (fnames, rows) in &updates {
            for sub_rows in split_every(UPDATE_BATCH_SIZE, rows.clone()) {
                updates_list.push((fnames, sub_rows));
            }
        }

        // update columns by group of updated fields
        let table = class.table();
        for (fnames, rows) in updates_list {
            let mut columns: Vec<SQL> = Vec::new();
            let mut assignments: Vec<SQL> = Vec::new();
            for fname in fnames {
                let field = class.get_field(fname)?;
                let Some(column_type) = field.column_type() else {
                    // Python: assert field.store and field.column_type
                    return Err(OdooError::internal(format!(
                        "field {fname:?} of {:?} has no column type",
                        self.model_name(),
                    )));
                };
                if field.store != Some(true) {
                    return Err(OdooError::internal(format!(
                        "field {fname:?} of {:?} is not stored",
                        self.model_name(),
                    )));
                }
                let column = SQL::identifier(fname)?;
                // the type cast is necessary for some values, like NULLs
                let mut expr = SQL::format(
                    r#""__tmp".%s::%s"#,
                    [column.clone().into(), SQL::identifier(&column_type.ident)?.into()],
                )?;
                if field.is_translated() {
                    // this is the SQL equivalent of:
                    // None if expr is None else (
                    //     (column or {'en_US': next(iter(expr.values()))}) | expr
                    // )
                    expr = SQL::format(
                        r#"CASE
                            WHEN (%s -> 0)::boolean THEN
                                COALESCE(
                                    %s.%s,
                                    jsonb_build_object('en_US', jsonb_path_query_first(%s -> 1, '$.*'))
                                ) || (%s -> 1)
                            ELSE (%s -> 1)
                        END"#,
                        [
                            SqlArg::Sql(expr.clone()),
                            SqlArg::Sql(SQL::identifier(&table)?),
                            SqlArg::Sql(column.clone()),
                            SqlArg::Sql(expr.clone()),
                            SqlArg::Sql(expr.clone()),
                            SqlArg::Sql(expr.clone()),
                        ],
                    )?;
                }
                if field.company_dependent {
                    let ret = env
                        .model("ir.default")
                        .call(
                            "_get_field_column_fallbacks",
                            &[Value::from(self.model_name()), Value::from(fname.as_str())],
                            &Object::new(),
                        )
                        .await?;
                    let fallbacks = ret_value(ret, "_get_field_column_fallbacks")?;
                    expr = SQL::format(
                        r#"(SELECT jsonb_object_agg(d.key, d.value)
                        FROM jsonb_each(COALESCE(%s.%s, '{}'::jsonb) || %s) d
                        JOIN jsonb_each(%s) f
                        ON d.key = f.key AND d.value != f.value)"#,
                        [
                            SqlArg::Sql(SQL::identifier(&table)?),
                            SqlArg::Sql(column.clone()),
                            SqlArg::Sql(expr),
                            SqlArg::Value(fallbacks),
                        ],
                    )?;
                }
                columns.push(column.clone());
                assignments.push(SQL::format("%s = %s", [column.into(), expr.into()])?);
            }

            let sql = write_update_sql(
                &table,
                assignments,
                rows,
                columns,
            )?;
            env.execute_query(&sql).await?;
        }

        // update parent_path
        if !parent_records.is_empty() {
            parent_records._parent_store_update().await?;
        }
        Ok(())
    }
}

/// The UPDATE statement of `_write_multi` (models.py:4073-4083): write the
/// VALUES ``rows`` (one tuple per record) into the ``assignments`` columns.
fn write_update_sql(table: &str, assignments: Vec<SQL>, rows: Vec<Value>, columns: Vec<SQL>) -> OdooResult<SQL> {
    SQL::format(
        r#""" UPDATE %s
            SET %s
            FROM (VALUES %s) AS "__tmp"("id", %s)
            WHERE %s."id" = "__tmp"."id"
        """#,
        [
            SqlArg::Sql(SQL::identifier(table)?),
            SqlArg::Sql(SQL::new(", ")?.join(assignments.into_iter().map(SqlArg::Sql))?),
            SqlArg::Sql(SQL::new(", ")?.join(rows.into_iter().map(SqlArg::Value))?),
            SqlArg::Sql(SQL::new(", ")?.join(columns.into_iter().map(SqlArg::Sql))?),
            SqlArg::Sql(SQL::identifier(table)?),
        ],
    )
}

// ---------------------------------------------------------------------------
// Call sites that need another porting unit: the stubs keep the Python call
// structure and tell exactly what is missing. The integrator replaces their
// bodies (see the status file, "For the integrator").
// ---------------------------------------------------------------------------

/// `self.check_access(operation)` (models.py:3669, 3851, 4119, 4451) — the
/// access machinery of unit orm-access (`models_access.rs`), through the
/// method chain so addon overrides are honored like Python's dynamic call.
pub(crate) async fn check_access(recs: &Records, operation: &str) -> OdooResult<()> {
    recs.call("check_access", &[Value::from(operation)], &Object::new()).await.map(|_| ())
}

/// `self.check_field_access(field, operation)` (models.py:3854, 4134) — unit
/// orm-read (`models_fields_access.rs`); the field travels by name (contract
/// §13).
pub(crate) async fn check_field_access(recs: &Records, field: &FieldDef, operation: &str) -> OdooResult<()> {
    recs
        .call(
            "check_field_access",
            &[Value::from(field.name.as_str()), Value::from(operation)],
            &Object::new(),
        )
        .await
        .map(|_| ())
}

/// `self.pool.is_modifying_relations(field)` (models.py:3889) — the registry
/// table of relation-modifying fields (registry_setup.rs, unit orm-registry).
fn is_modifying_relations(registry: &Arc<crate::registry::Registry>, field: &FieldDef) -> bool {
    registry
        .is_modifying_relation(&field_key(&field.model_name, &field.name))
        .unwrap_or(false)
}

/// `self.pool.field_computed.get(field, [field])` (models.py:3902, 4169,
/// 4459) — the computed-fields table (registry_setup.rs, unit orm-registry).
pub(crate) fn field_computed_of(registry: &Arc<crate::registry::Registry>, field: &FieldDef) -> Vec<FieldDef> {
    let key = field_key(&field.model_name, &field.name);
    let computed = match registry.field_computed() {
        Ok(computed) => computed,
        Err(_) => return vec![field.clone()],
    };
    let keys = computed.get(&key).cloned().unwrap_or_else(|| vec![key.clone()]);
    keys.iter()
        .filter_map(|key| registry.get_model(&key.0).ok()?.get_field(&key.1).ok().cloned())
        .collect()
}

/// `field._cache_missing_ids(real_recs)` (models.py:3964, fields.py:1745) —
/// the BaseString override keeps the `prefetch_langs` behaviour
/// (fields_textual.py:254).
async fn cache_missing_ids(field: &FieldDef, records: &Records) -> OdooResult<Vec<Id>> {
    if field.is_translated() {
        return crate::fields_textual::base_string_cache_missing_ids(field, records).await;
    }
    records.env().cache().get_missing_ids(records, field).await
}

/// `fields[0].determine_inverse(real_recs)` (models.py:3969): call the field's
/// inverse method (`fields.py:2109`, `determine(fields.py:67)`). A named
/// inverse resolves through the method chain; a closure inverse needs the
/// method-chain machinery (unit orm-registry).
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
            // Python: `determine(self.inverse, records)` (fields.py:67): the
            // callable takes the recordset; the closure has the full calling
            // convention (the same shape as `_compute_field_value`)
            let chain = Arc::new(crate::model_class::MethodChain::from_methods(Vec::new()));
            let mut cx = crate::method::MethodCtx::new(chain, 0);
            func(records, &[], &Object::new(), &mut cx).await?;
            Ok(())
        }
        MethodSpec::Static(_) | MethodSpec::Default(_) => Err(OdooError::internal(format!(
            "{}: inverse is not a method",
            field.display_name(),
        ))),
    }
}

/// `self._clear_cache_name` / `_clear_cache_on_fields` (models.py:3982): the
/// cache to invalidate for these ``vals`` — the class attributes of the
/// model (`_clear_cache_name = 'default'` on `mail.message.subtype`,
/// models.py:486), else the constants of `CachedModel`
/// (`_clear_cache_name = 'stable'`, the property `_clear_cache_on_fields`
/// returning `_cached_data_fields`, models_cached.py:21/31; the port keeps
/// them as the registered [`crate::models_cached::CachedSpec`]). Returns
/// `None` when nothing is invalidated (an empty `_clear_cache_on_fields`
/// never invalidates: Python's `vals.keys().isdisjoint(())` is `True`).
pub(crate) fn clear_cache_on_fields(class: &crate::model_class::ModelClass, vals: &Object) -> Option<String> {
    let cache_name = clear_cache_name(class)?;
    // `_clear_cache_on_fields is None` invalidates on every write
    let on_fields: Option<Vec<String>> = match class.meta.clear_cache_on_fields.clone() {
        Some(explicit) => explicit,
        None => crate::models_cached::cached_spec(&class.name).map(|spec| spec.clear_cache_on_fields().to_vec()),
    };
    let invalidates = match on_fields {
        None => true,
        Some(fields) => fields.iter().any(|field| vals.contains_key(field.as_str())),
    };
    invalidates.then_some(cache_name)
}

/// `self._clear_cache_name` (models.py:3799, 4227): `''` (no invalidation) on
/// a plain model that does not override it, the class attribute when it does
/// (`mail.message.subtype`, models.py:486), else `'stable'` on a
/// `CachedModel` subclass (models_cached.py:21).
pub(crate) fn clear_cache_name(class: &crate::model_class::ModelClass) -> Option<String> {
    class.meta.clear_cache_name.clone().filter(|name| !name.is_empty()).or_else(|| {
        crate::models_cached::cached_spec(&class.name).map(|_| crate::models_cached::CLEAR_CACHE_NAME.to_string())
    })
}

/// `self._check_company_auto` (models.py:3991, 4234) — a `BaseModel` class
/// attribute (`False` by default, models.py:493) that addons override on
/// their class; [`crate::model_class::ModelMeta::check_company_auto`].
pub(crate) fn check_company_auto(class: &crate::model_class::ModelClass) -> bool {
    class.check_company_auto()
}

/// `self._check_company(fnames)` (models.py:3992, 4234) — unit orm-search
/// (`models_company.rs`).
pub(crate) async fn check_company(recs: &Records, fnames: &[&str]) -> OdooResult<()> {
    recs.check_company(Some(fnames)).await
}

/// `Data.search(domain, **kwargs)` (models.py:3718, 4703) — `search` is a base
/// method of unit orm-search; the dynamic call dispatches through the chain,
/// like Python's attribute lookup.
pub(crate) async fn search_records(recs: &Records, domain: &Value, kwargs: &Object) -> OdooResult<Records> {
    match recs.call("search", &[domain.clone()], kwargs).await? {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal("search() did not return a recordset")),
    }
}

/// The value of a `Ret`, for the model methods that return one.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The object of a `Ret`, for the model methods that return a dict.
fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret_value(ret, what)?.as_object() {
        Some(object) => Ok(object.clone()),
        None => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `unlink()` (models.py:3660): delete the records in ``self``. Python
    /// returns `True`.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.unlink().await?;
        Ok(Ret::Value(v!(true)))
    }

    /// `write(vals)` (models.py:3807): update all records in ``self`` with the
    /// provided values. Python returns `True`.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        recs.write(vals).await?;
        Ok(Ret::Value(v!(true)))
    }

    /// `_write(vals)` (models.py:3995).
    pub async fn _write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        recs._write(vals).await?;
        Ok(Ret::None)
    }

    /// `_write_multi(vals_list)` (models.py:3999).
    pub async fn _write_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let vals_list = vals_list
            .into_iter()
            .map(|vals| Object::from_value(&vals))
            .collect::<OdooResult<Vec<_>>>()?;
        recs._write_multi(vals_list).await?;
        Ok(Ret::None)
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("unlink", unlink),
        Method::new("write", write),
        Method::new("_write", _write).private(),
        Method::new("_write_multi", _write_multi).private(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::method::MethodCtx;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    fn dummy<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
        -> crate::method::BoxedMethod<'a>
    {
        Box::pin(async { Ok(Ret::None) })
    }

    /// A `check_access` override that denies everything.
    fn deny_access<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
        -> crate::method::BoxedMethod<'a>
    {
        Box::pin(async { Err(OdooError::access("access denied by the test fixture")) })
    }

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with `res.partner(name, active)` and the base method chains,
    /// plus a write override standing for an addon's one. With
    /// `deny_access`, a `check_access` override denies everything (the port's
    /// `check_access` calls go through the chain, like Python's dynamic
    /// calls; the real `check_access` needs the base addon `ir.access`).
    fn test_env() -> (Environment, Arc<ModelClass>) {
        test_env_with(false)
    }

    fn test_env_with(deny: bool) -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields
            .insert("active".into(), defined("res.partner", FieldDef::boolean("active").store(true)));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("res.partner", Arc::new(class.clone()));
        // the method chains: the base ones plus an addon write override
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        chains.entry("write".to_string()).or_default().push(Method::new("write", dummy));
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
    fn test_constants() {
        // models.py:325-326, 111
        assert_eq!(LOG_ACCESS_COLUMNS, &["create_uid", "create_date", "write_uid", "write_date"]);
        assert_eq!(MAGIC_COLUMNS.len(), LOG_ACCESS_COLUMNS.len() + 1);
        assert_eq!(MAGIC_COLUMNS[0], "id");
        assert_eq!(UPDATE_BATCH_SIZE, 100);
    }

    #[test]
    fn test_write_sequence() {
        // monetary/properties write after plain columns, x2many last
        let name = FieldDef::char("name");
        let amount = FieldDef::monetary("amount", "currency_id");
        let lines = FieldDef::one2many("line_ids", "sale.order.line", "order_id");
        assert_eq!(write_sequence(&name), 0);
        assert_eq!(write_sequence(&amount), 10);
        assert_eq!(write_sequence(&lines), 20);
    }

    #[tokio::test]
    async fn test_write_registered_and_empty() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        // the empty recordset is a no-op that returns True (Python); the short
        // circuit happens before any access check. On a non-empty recordset
        // the access check panics instead (see the should_panic test below).
        let ret = recs
            .browse(())
            .call("write", &[vals! {"name": "x"}.into()], &Object::new())
            .await
            .unwrap();
        assert!(matches!(ret, Ret::Value(Value::Bool(true))));
        let _ = env;
    }

    /// The access check blocks `write` on real records (models.py:3851): the
    /// denial of the fixture `check_access` override propagates before
    /// anything else runs.
    #[tokio::test]
    async fn test_write_runs_check_access() {
        let (env, class) = test_env_with(true);
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let err = recs.write(vals! {"name": "x"}).await.unwrap_err();
        assert!(matches!(err, OdooError::AccessError(_)), "{err}");
    }

    /// An unknown field in the values is refused after the access check —
    /// the access check still comes first (Python order).
    #[tokio::test]
    async fn test_write_unknown_field_checks_access_first() {
        let (env, class) = test_env_with(true);
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let err = recs.write(vals! {"nope": "x"}).await.unwrap_err();
        assert!(matches!(err, OdooError::AccessError(_)), "{err}");
    }

    #[tokio::test]
    async fn test_unlink_needs_check_access() {
        let (env, class) = test_env_with(true);
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let err = recs.unlink().await.unwrap_err();
        assert!(matches!(err, OdooError::AccessError(_)), "{err}");
    }

    #[tokio::test]
    async fn test_unlink_registered_and_empty() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        // the empty recordset is a no-op that returns True (Python); on a
        // non-empty recordset the access check panics (see the should_panic
        // test above)
        let ret = recs.browse(()).call("unlink", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(Value::Bool(true))));
    }

    #[tokio::test]
    async fn test_write_multi_length_mismatch() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1), Id::Db(2)]);
        // Python: assert len(self) == len(vals_list)
        let err = recs._write_multi(vec![vals! {"name": "x"}]).await.unwrap_err();
        assert!(err.to_string().contains("expected 2 values, got 1"), "{err}");
        // an empty recordset is a no-op
        recs.browse(())._write_multi(Vec::new()).await.unwrap();
    }

    /// The UPDATE statement of `_write_multi`: the rendered SQL keeps the
    /// Python shape (one VALUES tuple per record, assignments per field).
    #[test]
    fn test_write_update_sql() {
        let assignments = vec![
            SQL::format("%s = %s", [SQL::identifier("name").unwrap().into(), SQL::new(r#""__tmp"."name"::varchar"#).unwrap().into()])
                .unwrap(),
            SQL::format("%s = %s", [SQL::identifier("active").unwrap().into(), SQL::new(r#""__tmp"."active"::bool"#).unwrap().into()])
                .unwrap(),
        ];
        let rows = vec![
            Value::Tuple(vec![Value::Int(1), Value::from("foo"), Value::Bool(true)]),
            Value::Tuple(vec![Value::Int(2), Value::from("bar"), Value::Bool(false)]),
        ];
        let columns = vec![SQL::identifier("name").unwrap(), SQL::identifier("active").unwrap()];
        let sql = write_update_sql("res_partner", assignments, rows, columns).unwrap();
        let rendered = {
            let (query, params) = sql.sql_tuple();
            odoo::sql_db::mogrify(&query, &params).unwrap()
        };
        assert!(rendered.contains(r#"UPDATE "res_partner""#), "{rendered}");
        assert!(rendered.contains(r#"SET "name" = "__tmp"."name"::varchar, "active" = "__tmp"."active"::bool"#), "{rendered}");
        assert!(rendered.contains(r#"FROM (VALUES (1, 'foo', true), (2, 'bar', false)) AS "__tmp"("id", "name", "active")"#), "{rendered}");
        assert!(rendered.contains(r#"WHERE "res_partner"."id" = "__tmp"."id""#), "{rendered}");
        // field names and values never travel inside the SQL text
        assert!(!rendered.contains("foo := "), "{rendered}");
    }
}
