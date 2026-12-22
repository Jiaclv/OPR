//! Port of `odoo/orm/models.py` lines 531-549 and 2396-2674 - the schema side
//! of `BaseModel`: `_table_sql`, `get_property_definition`,
//! `_parent_store_compute`, `_check_removed_columns`, `_init_column`,
//! `_table_has_rows`, `_auto_init`, `init`, `_check_parent_path`,
//! `_add_sql_constraints`, `_sql_error_to_message` and
//! `_sql_error_to_message_generic`, plus the module-level helper
//! `get_columns_from_sql_diagnostics` (models.py:6604) (unit: orm-crud).
//!
//! The Python `_logger` is `logging.getLogger('odoo.models')`; the port logs
//! with the target `odoo.models`.

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo::SqlErrorKind;
use odoo_tools::sql::{CursorSqlExt as _, SQL, SqlArg};

use crate::fields::FieldDef;
use crate::method::{Method, Params, Ret};
use crate::records::Records;
use crate::utils::check_object_name;

impl Records {
    /// `_table_sql` (models.py:531): return an [`SQL`] object that represents
    /// the SQL table identifier or table query.
    ///
    /// Python adds the model's `_depends` declarations (and their transitive
    /// closure) as flush metadata to the returned SQL. The port's
    /// [`ModelClass`] does not carry `_depends` yet (it is a rarely declared
    /// class attribute, merged by the registry composition, unit orm-registry);
    /// until it is carried, the table identifier is returned as is (the value
    /// every model without `_depends` gets).
    pub fn table_sql(&self) -> OdooResult<SQL> {
        SQL::identifier(&self.class().table())
    }

    /// `get_property_definition(full_name)` (models.py:2396): return the
    /// definition of the given property.
    ///
    /// :param full_name: Name of the field / property (e.g. "property.integer")
    pub async fn get_property_definition(&self, full_name: &str) -> OdooResult<Value> {
        // self.browse().check_access("read") - unit orm-access
        crate::models_write::check_access(&self.browse(()), "read").await?;
        let Some((field_name, Some(property_name))) = crate::utils::parse_field_expr(full_name) else {
            return Err(OdooError::internal(format!(
                "Invalid field expression {full_name:?} on model {:?}",
                self.model_name(),
            )));
        };
        let field = self.class().get_field(&field_name)?;
        crate::fields_properties::check_property_field_value_name(&property_name)?;

        let definition_record = crate::fields_properties::definition_record(field).ok_or_else(|| {
            OdooError::internal(format!("{} has no definition record", field.display_name()))
        })?;
        let definition_record_field = crate::fields_properties::definition_record_field(field)
            .ok_or_else(|| {
                OdooError::internal(format!(
                    "{} has no definition record field",
                    field.display_name(),
                ))
            })?;
        let target_class = self.env().registry().get_model(definition_record)?;
        let definition_field = target_class.get_field(definition_record_field)?;
        let table = target_class.table();
        let sql = SQL::format(
            r#""" SELECT definition
                  FROM %s, jsonb_array_elements(%s) definition
                 WHERE %s IS NOT NULL AND definition->>'name' = %s
                 LIMIT 1 """#,
            [
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Sql(SQL::identifier(definition_record_field)?),
                SqlArg::Sql(SQL::identifier(definition_record_field)?),
                SqlArg::Value(Value::from(property_name.as_str())),
            ],
        )?;
        let _ = definition_field;
        let result = self.env().execute_query_dict(&sql).await?;
        Ok(match result.into_iter().next() {
            Some(row) => row.get("definition").cloned().unwrap_or(Value::Null),
            None => v!({}),
        })
    }

    /// `_parent_store_compute()` (models.py:2423): compute parent_path field
    /// from scratch.
    ///
    /// Each record is associated to a string 'parent_path', that represents the
    /// path from the record's root node to the record. The path is made of the
    /// node ids suffixed with a slash (see the Python comment). The final '/'
    /// is necessary to match subtrees correctly: '42/63' is a prefix of
    /// '42/630', but '42/63/' is not a prefix of '42/630/'.
    pub async fn _parent_store_compute(&self) -> OdooResult<()> {
        let class = self.class();
        if !class.meta.parent_store {
            return Ok(());
        }

        log::info!(target: "odoo.models", "Computing parent_path for table {}...", class.table());
        let table = class.table();
        let parent_name = class.parent_name();
        let parent_sql = SQL::identifier(parent_name)?;
        let sql = SQL::format(
            r#""" WITH RECURSIVE __parent_store_compute(id, parent_path) AS (
                    SELECT row.id, concat(row.id, '/')
                    FROM %s row
                    WHERE row.%s IS NULL
                UNION
                    SELECT row.id, concat(comp.parent_path, row.id, '/')
                    FROM %s row, __parent_store_compute comp
                    WHERE row.%s = comp.id
                )
                UPDATE %s row SET parent_path = comp.parent_path
                FROM __parent_store_compute comp
                WHERE row.id = comp.id """#,
            [
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Sql(parent_sql.clone()),
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Sql(parent_sql),
                SqlArg::Sql(SQL::identifier(&table)?),
            ],
        )?;
        self.env().cr().execute_sql(&sql).await?;
        self.invalidate_model(Some(&["parent_path"]), true).await
    }

    /// `_check_removed_columns(log=False)` (models.py:2462): iterate on the
    /// database columns to drop the NOT NULL constraints of fields which were
    /// required but have been removed (or will be added by another module).
    pub async fn _check_removed_columns(&self, log: bool) -> OdooResult<()> {
        let class = self.class();
        if class.is_abstract() {
            return Ok(());
        }
        let cr = self.env().cr();
        let table = class.table();
        let cols: Vec<&str> = class
            .fields
            .values()
            .filter(|field| field.store == Some(true) && field.column_type().is_some())
            .map(|field| field.name.as_str())
            .collect();
        let sql = SQL::format(
            r#""" SELECT a.attname, a.attnotnull
                  FROM pg_class c, pg_attribute a
                 WHERE c.relname=%s
                   AND c.relnamespace = current_schema::regnamespace
                   AND c.oid=a.attrelid
                   AND a.attisdropped=%s
                   AND pg_catalog.format_type(a.atttypid, a.atttypmod) NOT IN ('cid', 'tid', 'oid', 'xid')
                   AND a.attname NOT IN %s """#,
            [
                SqlArg::Value(Value::from(table.as_str())),
                SqlArg::Value(Value::Bool(false)),
                SqlArg::Value(Value::Tuple(cols.iter().map(|name| Value::from(*name)).collect())),
            ],
        )?;
        cr.execute_sql(&sql).await?;

        for row in cr.dictfetchall().await? {
            let attname = row.get("attname").and_then(Value::as_str).unwrap_or_default().to_string();
            let attnotnull = row.get("attnotnull").is_some_and(Value::is_truthy);
            if log {
                log::debug!(
                    target: "odoo.models",
                    "column {} is in the table {} but not in the corresponding object {}",
                    attname, table, self.model_name(),
                );
            }
            if attnotnull {
                odoo_tools::sql::drop_not_null(cr, &table, &attname).await?;
            }
        }
        Ok(())
    }

    /// `_init_column(column_name)` (models.py:2491): initialize the value of
    /// the given column for existing rows.
    ///
    /// Deprecated since 20.0: field initialization is defined in
    /// `Field.init_storage`; the port keeps the body and logs the deprecation
    /// (Python warns through `tools.func.deprecated`).
    pub async fn _init_column(&self, column_name: &str) -> OdooResult<()> {
        log::warn!(
            target: "odoo.models",
            "Since 20.0, field initialization is defined in Field.init_storage",
        );
        let field = self.class().get_field(column_name)?;
        let columns = odoo_tools::sql::table_columns(self.env().cr(), &self.class().table()).await?;
        let columns = object_of_maps(&columns)?;
        field.update_db(self, &columns).await?;
        Ok(())
    }

    /// `_table_has_rows()` (models.py:2499): return whether the model's table
    /// has rows. This method should only be used when updating the database
    /// schema (`_auto_init`).
    ///
    /// Deprecated since 20.0 (Python warns through `tools.func.deprecated`).
    pub async fn _table_has_rows(&self) -> OdooResult<bool> {
        log::warn!(target: "odoo.models", "Since 20.0, _table_has_rows is removed");
        let sql = SQL::format(
            "SELECT 1 FROM %s LIMIT 1",
            [SqlArg::Sql(SQL::identifier(&self.class().table())?)],
        )?;
        self.env().cr().execute_sql(&sql).await?;
        let rowcount = self.env().cr().rowcount().await;
        Ok(rowcount != 0)
    }

    /// `_auto_init()` (models.py:2506): initialize the database schema of
    /// ``self``: create the corresponding table, create/update the necessary
    /// columns/tables for fields, initialize new columns on existing rows, add
    /// the SQL constraints given on the model, and add the indexes on indexed
    /// fields. Also prepare post-init stuff to: add foreign key constraints,
    /// reflect models, fields, relations and constraints, and mark fields to
    /// recompute on existing records.
    ///
    /// Note: you should not override this method. Instead, you can modify the
    /// model's database schema by overriding method `init`, which is called
    /// right after this one.
    pub async fn _auto_init(&self) -> OdooResult<()> {
        let class = self.class();
        if !check_object_name(self.model_name()) {
            // Python: raise_on_invalid_object_name(self._name)
            return Err(OdooError::internal(format!(
                "Invalid object name {:?}",
                self.model_name(),
            )));
        }

        // This prevents anything called by this method (in particular default
        // values) from prefetching a field for which the corresponding column
        // has not been added in database yet!
        let this = self.with_context(vals! {"prefetch_fields": false});

        let cr = self.env().cr();
        let update_custom_fields = self
            .env()
            .context()
            .get("update_custom_fields")
            .is_some_and(Value::is_truthy);
        let table = class.table();
        let must_create_table = !odoo_tools::sql::table_exists(cr, &table).await?;
        let mut parent_path_compute = false;

        if class.is_auto() {
            if must_create_table {
                let make_type = |field: &FieldDef| -> OdooResult<SQL> {
                    // Python: field.stored_sql_column_type - the column spec
                    let spec = field.column_type().map(|column| column.spec).unwrap_or_default();
                    let typ = SQL::new(spec)?;
                    if field.required == Some(true) {
                        return SQL::format("%s NOT NULL", [SqlArg::Sql(typ)]);
                    }
                    Ok(typ)
                };
                let mut columns: Vec<(String, &FieldDef)> = class
                    .fields
                    .values()
                    .filter(|field| field.name != "id" && field.store == Some(true) && field.column_type().is_some())
                    .map(|field| (field.name.clone(), field))
                    .collect();
                columns.sort_by_key(|(name, field)| {
                    let column_order = match field.column_type() {
                        Some(column_type) => odoo_tools::sql::sql_order_by_type(&column_type.ident),
                        None => 0,
                    };
                    (column_order, class.fields.get_index_of(name).unwrap_or_default())
                });
                let column_specs = columns
                    .iter()
                    .map(|(name, field)| Ok((name.as_str(), make_type(field)?, field.string.as_deref())))
                    .collect::<OdooResult<Vec<_>>>()?;
                odoo_tools::sql::create_model_table(
                    cr,
                    &table,
                    if class.description().is_empty() { None } else { Some(class.description()) },
                    &column_specs,
                )
                .await?;
                if random_serial() && !self.model_name().starts_with("test") {
                    // Randomize first sequence number to avoid having records
                    // with similar ids when testing. For example, avoid having
                    // first res_users and res_partner sharing the same id.
                    // Just using the number of existing tables multiplied by a
                    // prime.
                    let sql = SQL::format(
                        r#"
                        SELECT setval(
                            pg_get_serial_sequence(%s, 'id'),
                            abs(hashtext(%s)) %% 97 + 103)"#,
                        [
                            SqlArg::Value(Value::from(table.as_str())),
                            SqlArg::Value(Value::from(table.as_str())),
                        ],
                    )?;
                    cr.execute_sql(&sql).await?;
                }
            }

            if class.meta.parent_store {
                if !odoo_tools::sql::column_exists(cr, &table, "parent_path").await? {
                    odoo_tools::sql::create_column(cr, &table, "parent_path", "varchar".into(), None).await?;
                    parent_path_compute = true;
                }
                this._check_parent_path()?;
            }

            if !must_create_table {
                this._check_removed_columns(false).await?;
            }

            // update the database schema for fields
            let columns = odoo_tools::sql::table_columns(cr, &table).await?;
            let columns_object = object_of_maps(&columns)?;
            let mut sorted_fields: Vec<&FieldDef> = class.fields.values().collect();
            sorted_fields.sort_by_key(|field| {
                let column_order = match field.column_type() {
                    Some(column_type) => odoo_tools::sql::sql_order_by_type(&column_type.ident),
                    None => 0,
                };
                (column_order, class.fields.get_index_of(&field.name).unwrap_or_default())
            });
            for field in sorted_fields {
                if field.store != Some(true) {
                    continue;
                }
                if field.manual && !update_custom_fields {
                    continue; // don't update custom fields
                }
                field.update_db(&this, &columns_object).await?;
            }
        }

        if class.is_auto() {
            this._add_sql_constraints().await?;
        }

        if parent_path_compute {
            this._parent_store_compute().await?;
        }
        Ok(())
    }

    /// `init()` (models.py:2587): this method is called after `_auto_init`,
    /// and may be overridden to create or modify a model's database schema.
    /// The base implementation does nothing.
    pub fn init(&self) -> OdooResult<()> {
        Ok(())
    }

    /// `_check_parent_path()` (models.py:2592): verify that the model declares
    /// an indexed `parent_path` field (log messages only).
    pub fn _check_parent_path(&self) -> OdooResult<()> {
        let class = self.class();
        match class.field("parent_path") {
            None => {
                log::error!(
                    target: "odoo.models",
                    "add a field parent_path on model {:?}: `parent_path = fields.Char(index=True)`.",
                    self.model_name(),
                );
            }
            Some(field) => {
                let indexed = !matches!(field.index, None | Some(crate::fields::IndexSpec::None));
                if !indexed {
                    log::error!(
                        target: "odoo.models",
                        "parent_path field on model {:?} should be indexed! Add index=True to the field definition.",
                        self.model_name(),
                    );
                }
            }
        }
        Ok(())
    }

    /// `_add_sql_constraints()` (models.py:2599): modify this model's database
    /// table objects so they match the one in `_table_objects`. The table
    /// objects are collected on the model composition by the registry
    /// composition (model_classes.py, unit orm-registry).
    pub async fn _add_sql_constraints(&self) -> OdooResult<()> {
        // Python: `for obj in self._table_objects.values(): obj.apply_to_database(self)`
        let objects: Vec<crate::table_objects::TableObject> = {
            let compositions = self.env().registry().models_meta();
            match compositions.get(self.model_name()) {
                Some(composition) => composition.table_objects.values().cloned().collect(),
                None => Vec::new(),
            }
        };
        for object in &objects {
            object.apply_to_database(self).await?;
        }
        Ok(())
    }

    /// `_sql_error_to_message(exc)` (models.py:2607): convert a database
    /// exception to a user error message depending on the model.
    ///
    /// Note that the cursor on self has to be in a valid state.
    pub async fn _sql_error_to_message(&self, exc: &SqlError) -> OdooResult<String> {
        if let Some(constraint_name) = &exc.constraint_name {
            if let Some(cons) = table_object(self, constraint_name) {
                let domain = Value::from_vec(vec![
                    Value::from_vec(vec![
                        Value::from("name"),
                        Value::from("="),
                        Value::from(constraint_name.as_str()),
                    ]),
                    Value::from_vec(vec![
                        Value::from("model.model"),
                        Value::from("="),
                        Value::from(self.model_name()),
                    ]),
                ]);
                let ret = self
                    .env()
                    .model("ir.model.constraint")
                    .sudo(true)
                    .call(
                        "search_fetch",
                        &[domain, v!(["message"])],
                        &vals! {"limit": 1},
                    )
                    .await?;
                let cons_rec = match ret {
                    Ret::Records(recs) => recs,
                    _ => self.browse(()),
                };
                match cons_rec.get("message").await {
                    Ok(message) if message.is_truthy() => return Ok(message.to_string()),
                    _ => {}
                }
                // get the message from the object
                let message = cons.get_error_message();
                if !message.is_empty() {
                    return Ok(message.to_string());
                }
            }
        }
        self._sql_error_to_message_generic(exc).await
    }

    /// `_sql_error_to_message_generic(exc)` (models.py:2625): convert a
    /// database exception to a generic user error message.
    pub async fn _sql_error_to_message_generic(&self, exc: &SqlError) -> OdooResult<String> {
        let class = self.class();
        let unknown = "Unknown"; // env._('Unknown')
        let model_string = match self
            .env()
            .model("ir.model")
            .call("_get", &[Value::from(self.model_name())], &Object::new())
            .await?
        {
            Ret::Records(recs) => {
                let name = recs.get("name").await?;
                if name.is_truthy() {
                    name.to_string()
                } else {
                    class.description().to_string()
                }
            }
            _ => class.description().to_string(),
        };
        let mut info = vals! {
            "model_display": format!("'{}' ({})", model_string, self.model_name()),
            "table_name": exc.table_name.clone().map(Value::from).unwrap_or(Value::Null),
            "constraint_name": exc.constraint_name.clone().map(Value::from).unwrap_or(Value::Null),
        };
        let columns = if class.table() == exc.table_name.as_deref().unwrap_or_default() {
            get_columns_from_sql_diagnostics(self.env().cr(), exc, true).await?
        } else {
            info.insert(
                "model_display".to_string(),
                Value::from(unknown),
            );
            get_columns_from_sql_diagnostics(self.env().cr(), exc, false).await?
        };

        // the field display: the known field, or the formatted column list
        let field_display = if columns.is_empty() {
            unknown.to_string()
        } else if columns.len() == 1 {
            match class.field(&columns[0]) {
                Some(field) => {
                    // Python: field._description_string(self.env) - the string
                    // parameter, or the capitalized field name
                    let field_string = field
                        .string
                        .clone()
                        .unwrap_or_else(|| py_capitalize(&field.name));
                    format!("'{}' ({})", field_string, field.name)
                }
                None => format!("'{}'", format_list(&columns)),
            }
        } else {
            format!("'{}'", format_list(&columns))
        };
        info.insert("field_display".to_string(), Value::from(field_display));

        // Python: "No good message can be created for
        // psycopg2.errors.CheckViolation" and the like — `return
        // exception_to_unicode(exc)`, the message of the exception
        let message = sql_error_message_for_kind(exc.kind.clone(), &columns, &info, exc.detail.as_deref());
        Ok(if message.is_empty() { exc.message.clone() } else { message })
    }
}

/// `RANDOM_SERIAL` (odoo/modules/db.py:46): randomize the first sequence
/// number when running the runbot or the test suite. Python imports it from
/// `odoo.modules.db`, a crate *above* odoo-orm; the port reads the same
/// environment variables (the literal definition of the constant).
fn random_serial() -> bool {
    std::env::var("ODOO_RUNBOT").is_ok() || std::env::var("ODOO_TEST").is_ok()
}

/// The `columns` of `sql.table_columns` as a dict of dicts (`Value` form),
/// the shape `field.update_db` reads.
fn object_of_maps(columns: &indexmap::IndexMap<String, Object>) -> OdooResult<Object> {
    let mut object = Object::new();
    for (name, config) in columns {
        object.insert(name.clone(), Value::Object(config.clone()));
    }
    Ok(object)
}

/// `_table_objects.get(constraint_name)` (models.py:2612): the table object of
/// the model named ``constraint_name`` - collected on the model composition by
/// the registry composition (model_classes.py, unit orm-registry).
fn table_object(recs: &Records, constraint_name: &str) -> Option<crate::table_objects::TableObject> {
    let compositions = recs.env().registry().models_meta();
    compositions.get(recs.model_name())?.table_objects.get(constraint_name).cloned()
}

/// `capitalize(name)` of `_description_string` (fields.py:1092).
fn py_capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// `format_list(self.env, columns)` (tools/misc.py): the quoted, comma
/// separated list; the translation nuances of the Python helper are dropped.
fn format_list(columns: &[String]) -> String {
    columns.iter().map(|column| format!("'{}'", column)).collect::<Vec<_>>().join(", ")
}

/// The message templates of `_sql_error_to_message_generic` (models.py:2648),
/// factored out of the async body so they can be tested without a database.
/// The fallback is `exception_to_unicode(exc)` - the error message itself.
fn sql_error_message_for_kind(
    kind: SqlErrorKind,
    columns: &[String],
    info: &Object,
    detail: Option<&str>,
) -> String {
    let get = |key: &str| info.get(key).map(Value::to_string).unwrap_or_default();
    match kind {
        SqlErrorKind::NotNullViolation => format!(
            "Missing required field {field_display} for model {model_display}",
            field_display = get("field_display"),
            model_display = get("model_display"),
        ),
        // Python also matches psycopg2.errors.RestrictViolation (SQLSTATE
        // 23001), which the port's SqlErrorKind has no variant for (it maps to
        // `Other`)
        SqlErrorKind::ForeignKeyViolation => {
            let mut field_display = get("field_display");
            if columns.len() != 1 {
                // Python: info['field_display'] = info['constraint_name']
                field_display = get("constraint_name");
            }
            format!(
                "Another model is using the record you are trying to delete.\n\n\
                 The troublemaker is: {model_display}\n\
                 Thanks to the following constraint: {field_display}\n\
                 How about archiving the record instead?",
                model_display = get("model_display"),
                field_display = field_display,
            )
        }
        SqlErrorKind::UniqueViolation if !columns.is_empty() => {
            let detail = detail.unwrap_or_default();
            format!(
                "The value for {field_display} already exists.\n\nDetail: {detail}\n",
                field_display = get("field_display"),
                detail = detail,
            )
        }
        // No good message can be created for psycopg2.errors.CheckViolation
        _ => get("message"),
    }
}

/// `get_columns_from_sql_diagnostics(cr, diagnostics, check_registry=False)`
/// (models.py:6604): given the diagnostics of an error, return the affected
/// column names by the constraint. Return an empty list if we cannot determine
/// the columns.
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
        r#"""
        SELECT
            ARRAY(
                SELECT attname FROM pg_attribute
                WHERE attrelid = conrelid
                AND attnum = ANY(conkey)
            ) as "columns"
        FROM pg_constraint
        JOIN pg_class t ON t.oid = conrelid
        WHERE conname = %s
            AND t.relname = %s
            AND t.relnamespace = current_schema::regnamespace
    "#,
        [
            SqlArg::Value(
                diagnostics
                    .constraint_name
                    .clone()
                    .map(Value::from)
                    .unwrap_or(Value::Null),
            ),
            SqlArg::Value(
                diagnostics.table_name.clone().map(Value::from).unwrap_or(Value::Null),
            ),
        ],
    )?;
    cr.execute_sql(&sql).await?;
    let columns = cr.fetchone().await?;
    Ok(columns
        .and_then(|row| row.into_iter().next())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|column| column.as_str().map(str::to_string))
        .collect())
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md 5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `get_property_definition(full_name)` (models.py:2396): the definition of
    /// the given property (a JSON dict).
    pub async fn get_property_definition(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let full_name: String = p.get("full_name", String::new())?;
        p.done()?;
        let definition = recs.get_property_definition(&full_name).await?;
        Ok(Ret::Value(definition))
    }

    /// `_parent_store_compute()` (models.py:2423).
    pub async fn _parent_store_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._parent_store_compute().await?;
        Ok(Ret::None)
    }

    /// `_check_removed_columns(log=False)` (models.py:2462).
    pub async fn _check_removed_columns(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let log: bool = p.get("log", false)?;
        p.done()?;
        recs._check_removed_columns(log).await?;
        Ok(Ret::None)
    }

    /// `_init_column(column_name)` (models.py:2491).
    pub async fn _init_column(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let column_name: String = p.get("column_name", String::new())?;
        p.done()?;
        recs._init_column(&column_name).await?;
        Ok(Ret::None)
    }

    /// `_table_has_rows()` (models.py:2499) - `@api.ormcache()`.
    pub async fn _table_has_rows(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let has_rows = recs._table_has_rows().await?;
        Ok(Ret::Value(Value::from(has_rows)))
    }

    /// `_auto_init()` (models.py:2506).
    pub async fn _auto_init(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._auto_init().await?;
        Ok(Ret::None)
    }

    /// `init()` (models.py:2587) - `@api.private`.
    pub async fn init(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.init()?;
        Ok(Ret::None)
    }

    /// `_check_parent_path()` (models.py:2592).
    pub async fn _check_parent_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._check_parent_path()?;
        Ok(Ret::None)
    }

    /// `_add_sql_constraints()` (models.py:2599).
    pub async fn _add_sql_constraints(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._add_sql_constraints().await?;
        Ok(Ret::None)
    }

    /// `_sql_error_to_message(exc)` (models.py:2607) - `@api.model`: the user
    /// message for the database error (the port takes the `SqlError` fields).
    pub async fn _sql_error_to_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let exc: Object = p.get("exc", Object::new())?;
        p.done()?;
        let exc = sql_error_of(&exc)?;
        let message = recs._sql_error_to_message(&exc).await?;
        Ok(Ret::Value(Value::from(message)))
    }

    /// `_sql_error_to_message_generic(exc)` (models.py:2625) - `@api.model`.
    pub async fn _sql_error_to_message_generic(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let exc: Object = p.get("exc", Object::new())?;
        p.done()?;
        let exc = sql_error_of(&exc)?;
        let message = recs._sql_error_to_message_generic(&exc).await?;
        Ok(Ret::Value(Value::from(message)))
    }
}

/// The `SqlError` carried by the registered form of `_sql_error_to_message`:
/// the diagnostics of Python's `psycopg2.Error.diag` (a `SqlError` cannot
/// travel in a `Value`).
fn sql_error_of(exc: &Object) -> OdooResult<SqlError> {
    let get = |key: &str| -> Option<String> {
        exc.get(key).and_then(Value::as_str).map(str::to_string)
    };
    let message = get("message").unwrap_or_default();
    let code = get("code").unwrap_or_default();
    Ok(SqlError {
        message,
        code: code.clone(),
        kind: SqlErrorKind::from_sqlstate(&code),
        constraint_name: get("constraint_name"),
        table_name: get("table_name"),
        column_name: get("column_name"),
        detail: get("detail"),
        hint: get("hint"),
    })
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("get_property_definition", get_property_definition).private(),
        Method::new("_parent_store_compute", _parent_store_compute).private(),
        Method::new("_check_removed_columns", _check_removed_columns).private(),
        Method::new("_init_column", _init_column).private(),
        Method::new("_table_has_rows", _table_has_rows)
            .ormcache("default", &[])
            .private(),
        Method::new("_auto_init", _auto_init).private(),
        Method::new("init", init).private(),
        Method::new("_check_parent_path", _check_parent_path).private(),
        Method::new("_add_sql_constraints", _add_sql_constraints).private(),
        Method::new("_sql_error_to_message", _sql_error_to_message).model().private(),
        Method::new("_sql_error_to_message_generic", _sql_error_to_message_generic).model().private(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::identifiers::Id;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with `res.partner(name)` and `res.category(parent_id,
    /// parent_path)`, and the base method chains.
    fn test_registry() -> (Arc<Registry>, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        let mut category = ModelClass::new("res.category", ModelMeta::new("res.category").parent_store());
        category.fields.insert("id".into(), defined("res.category", FieldDef::id()));
        category.fields.insert(
            "parent_id".into(),
            defined("res.category", FieldDef::many2one("parent_id", "res.category").store(true)),
        );
        category.fields.insert(
            "parent_path".into(),
            defined("res.category", FieldDef::char("parent_path").store(true).index(true)),
        );
        let mut registry = Registry::init("test_db", Vec::new());
        let class = Arc::new(install_base_methods(class));
        registry.set_model("res.partner", Arc::clone(&class));
        registry.set_model("res.category", Arc::new(install_base_methods(category)));
        // _sql_error_to_message_generic resolves ir.model (the base addon
        // provides the model); the stub `_get` returns an empty recordset
        let mut ir_model = install_base_methods(ModelClass::new("ir.model", ModelMeta::new("ir.model")));
        ir_model.fields.insert("name".into(), defined("ir.model", FieldDef::char("name")));
        crate::method! {
            async fn ir_model_get(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Records(recs.browse(())))
            }
        }
        ir_model.methods.insert(
            "_get".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get", ir_model_get)])),
        );
        registry.set_model("ir.model", Arc::new(ir_model));
        (Arc::new(registry), class)
    }

    fn test_env() -> (Environment, Arc<ModelClass>) {
        let (registry, class) = test_registry();
        (Environment::detached(registry), class)
    }

    /// The same registry on a `Cursor::null`: the diagnostics lookups of
    /// `_sql_error_to_message_generic` succeed and select nothing.
    fn null_env() -> (Environment, Arc<ModelClass>) {
        let (registry, class) = test_registry();
        (Environment::null_cursor(registry), class)
    }

    /// Install the BaseModel method chains on a model class, like the registry
    /// composition does.
    fn install_base_methods(mut class: ModelClass) -> ModelClass {
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    #[test]
    fn test_table_sql() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        // the table identifier, without the _depends metadata
        let sql = recs.table_sql().unwrap();
        assert_eq!(sql.sql_tuple(), (r#""res_partner""#.to_string(), Vec::new()));
    }

    /// `_parent_store_compute` and `_check_parent_path` do nothing on a model
    /// without `_parent_store`.
    #[tokio::test]
    async fn test_parent_store_compute_noop_without_parent_store() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        recs._parent_store_compute().await.unwrap();
        // the registered form
        recs.call("_parent_store_compute", &[], &Object::new()).await.unwrap();
        // _check_parent_path runs on any model (logs only)
        recs._check_parent_path().unwrap();
        let _ = env;
    }

    /// `_check_parent_path` logs when the parent_path field is missing or not
    /// indexed (models.py:2594-2597); the call itself does not fail.
    #[tokio::test]
    async fn test_check_parent_path() {
        let (env, class) = test_env();
        // res.category has an indexed parent_path: no error
        let categories = env.model("res.category");
        categories._check_parent_path().unwrap();
        // res.partner has no parent_path field: the error is logged only
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        recs._check_parent_path().unwrap();
        // the registered form
        categories.call("_check_parent_path", &[], &Object::new()).await.unwrap();

        // a non-indexed parent_path field logs too
        let mut registry = Registry::init("test_db_path", Vec::new());
        let mut class = ModelClass::new("res.bank", ModelMeta::new("res.bank").parent_store());
        class.fields.insert("id".into(), defined("res.bank", FieldDef::id()));
        class.fields.insert(
            "parent_path".into(),
            defined("res.bank", FieldDef::char("parent_path").store(true)),
        );
        registry.set_model("res.bank", Arc::new(install_base_methods(class)));
        let env = Environment::detached(Arc::new(registry));
        env.model("res.bank")._check_parent_path().unwrap();
    }

    /// `_parent_store_compute` on a real `_parent_store` model needs the
    /// database (the parent_path update runs on the cursor).
    #[tokio::test]
    async fn test_parent_store_compute_needs_a_database() {
        let (env, _) = test_env();
        let recs = env.model("res.category").browse(vec![Id::Db(1)]);
        // the detached cursor refuses the query (needs PostgreSQL)
        assert!(recs._parent_store_compute().await.is_err());
        assert!(recs.call("_parent_store_compute", &[], &Object::new()).await.is_err());
    }

    /// `_check_removed_columns` and `_table_has_rows` need the database.
    #[tokio::test]
    async fn test_schema_checks_need_a_database() {
        let (env, _) = test_env();
        let recs = env.model("res.category").browse(vec![Id::Db(1)]);
        assert!(recs._check_removed_columns(false).await.is_err());
        assert!(recs._table_has_rows().await.is_err());
    }

    /// `init()` is a no-op (models.py:2587).
    #[tokio::test]
    async fn test_init_is_a_noop() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        recs.init().unwrap();
        recs.call("init", &[], &Object::new()).await.unwrap();
    }

    /// `_auto_init` refuses an invalid model name (models.py:2523,
    /// `raise_on_invalid_object_name`).
    #[tokio::test]
    async fn test_auto_init_refuses_an_invalid_name() {
        let mut registry = Registry::init("test_db_name", Vec::new());
        let mut class = ModelClass::new("bad name!", ModelMeta::new("bad name!"));
        class.fields.insert("id".into(), defined("bad name!", FieldDef::id()));
        registry.set_model("bad name!", Arc::new(install_base_methods(class)));
        let env = Environment::detached(Arc::new(registry));
        let recs = env.model("bad name!");
        let err = recs._auto_init().await.unwrap_err();
        assert!(err.to_string().contains("Invalid object name"), "{err}");
    }

    /// `get_property_definition` refuses a field without a definition record,
    /// after the access check (models.py:2406, landed; the fixture env is
    /// superuser, so the check passes).
    #[tokio::test]
    async fn test_get_property_definition_refuses_plain_field() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        // 'name' is not a properties field: no definition record
        let err = recs.get_property_definition("name.x").await.unwrap_err();
        assert!(err.to_string().contains("no definition record"), "{err}");
        // the registered form too
        let err = recs.call("get_property_definition", &[v!("name.x")], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("no definition record"), "{err}");
    }

    /// `_add_sql_constraints` applies the table objects collected on the model
    /// composition (models.py:2603, landed); without any, nothing runs.
    #[tokio::test]
    async fn test_add_sql_constraints_without_table_objects() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        // the fixture registry carries no ModelComposition: no table objects
        recs._add_sql_constraints().await.unwrap();
        recs.call("_add_sql_constraints", &[], &Object::new()).await.unwrap();
    }

    /// `_sql_error_to_message` falls back on the generic message when the
    /// constraint is not one of the model's table objects (models.py:2622).
    #[tokio::test]
    async fn test_sql_error_to_message_generic_fallback() {
        let (env, class) = null_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let exc = SqlError {
            message: "duplicate key".into(),
            code: "23505".into(),
            kind: SqlErrorKind::UniqueViolation,
            constraint_name: Some("res_partner_name_uniq".into()),
            table_name: Some("res_partner".into()),
            column_name: None,
            detail: None,
            hint: None,
        };
        // no matching table object, and the diagnostics lookup of the null
        // cursor yields no column: the generic message falls back on the
        // exception text
        let message = recs._sql_error_to_message(&exc).await.unwrap();
        assert_eq!(message, "duplicate key");
        // the registered form carries the diagnostics as a dict (a `SqlError`
        // cannot travel in a `Value`) and returns the same message
        let exc_value = vals! {
            "message": "duplicate key",
            "code": "23505",
            "constraint_name": "res_partner_name_uniq",
            "table_name": "res_partner",
        };
        let ret = recs
            .call("_sql_error_to_message", &[exc_value.into()], &Object::new())
            .await
            .unwrap();
        let Ret::Value(same) = ret else { panic!("expected a value") };
        assert_eq!(same.as_str(), Some("duplicate key"));
    }

    /// `_sql_error_to_message_generic` resolves `ir.model._get` (the stub of
    /// the fixture returns an empty recordset, so the model display is the
    /// description), then formats the NotNullViolation with the field
    /// display (models.py:2648).
    #[tokio::test]
    async fn test_sql_error_to_message_generic_not_null() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let exc = SqlError {
            message: 'x'.into(),
            code: "23502".into(),
            kind: SqlErrorKind::NotNullViolation,
            constraint_name: None,
            table_name: Some("res_partner".into()),
            column_name: Some("name".into()),
            detail: None,
            hint: None,
        };
        let message = recs._sql_error_to_message_generic(&exc).await.unwrap();
        assert_eq!(
            message,
            "Missing required field 'Name' (name) for model 'res.partner' (res.partner)"
        );
    }

    /// `get_columns_from_sql_diagnostics` (models.py:6604): the column name of
    /// the diagnostics, else the registry lookup (database), else empty.
    #[tokio::test]
    async fn test_get_columns_from_sql_diagnostics() {
        let (env, _) = test_env();
        let cr = env.cr();
        let with_column = SqlError {
            message: "x".into(),
            code: "23502".into(),
            kind: SqlErrorKind::NotNullViolation,
            constraint_name: None,
            table_name: Some("res_partner".into()),
            column_name: Some("name".into()),
            detail: None,
            hint: None,
        };
        assert_eq!(get_columns_from_sql_diagnostics(cr, &with_column, false).await.unwrap(), vec!["name"]);
        assert_eq!(get_columns_from_sql_diagnostics(cr, &with_column, true).await.unwrap(), vec!["name"]);
        // no column and no registry check: nothing
        let without_column = SqlError { column_name: None, ..with_column };
        assert!(get_columns_from_sql_diagnostics(cr, &without_column, false).await.unwrap().is_empty());
        // with the registry check: the pg_constraint query needs the database
        assert!(get_columns_from_sql_diagnostics(cr, &without_column, true).await.is_err());
    }

    /// The message templates of `_sql_error_to_message_generic`
    /// (models.py:2648-2674).
    #[test]
    fn test_sql_error_message_for_kind() {
        let info = vals! {
            "model_display": "'Partner' (res.partner)",
            "field_display": "'Name' (name)",
            "constraint_name": "res_partner_name_uniq",
        };
        // NotNullViolation
        let message =
            sql_error_message_for_kind(SqlErrorKind::NotNullViolation, &["name".to_string()], &info, None);
        assert_eq!(message, "Missing required field 'Name' (name) for model 'Partner' (res.partner)");
        // ForeignKeyViolation
        let message =
            sql_error_message_for_kind(SqlErrorKind::ForeignKeyViolation, &["name".to_string()], &info, None);
        assert!(message.contains("Another model is using the record you are trying to delete."), "{message}");
        assert!(message.contains("The troublemaker is: 'Partner' (res.partner)"), "{message}");
        // a multi-column constraint shows the constraint name instead
        let message = sql_error_message_for_kind(
            SqlErrorKind::ForeignKeyViolation,
            &["a".to_string(), "b".to_string()],
            &info,
            None,
        );
        assert!(message.contains("res_partner_name_uniq"), "{message}");
        // UniqueViolation
        let message = sql_error_message_for_kind(
            SqlErrorKind::UniqueViolation,
            &["name".to_string()],
            &info,
            Some("Key (name)=(foo) already exists."),
        );
        assert!(message.starts_with("The value for 'Name' (name) already exists."), "{message}");
        assert!(message.contains("Detail: Key (name)=(foo) already exists."), "{message}");
        // a UniqueViolation without columns falls through to the raw message
        let message = sql_error_message_for_kind(SqlErrorKind::UniqueViolation, &[], &info, None);
        assert_eq!(message, "");
        // CheckViolation and the other kinds: the fallback
        let message = sql_error_message_for_kind(SqlErrorKind::CheckViolation, &[], &info, None);
        assert_eq!(message, "");
    }

    /// The registered form passes the diagnostics as a dict (a `SqlError`
    /// cannot travel in a `Value`) and returns the same message.
    #[tokio::test]
    async fn test_sql_error_to_message_generic_registered() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let kwargs = vals! {
            "exc": v!({
                "message": "null value",
                "code": "23502",
                "table_name": "res_partner",
                "column_name": "name",
            })
        };
        let ret = recs.call("_sql_error_to_message_generic", &[], &kwargs).await.unwrap();
        let Ret::Value(message) = ret else { panic!("expected a value") };
        assert_eq!(
            message.as_str(),
            Some("Missing required field 'Name' (name) for model 'res.partner' (res.partner)")
        );
    }
}
