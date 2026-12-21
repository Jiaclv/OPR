//! Port of `odoo/tools/duplicate.py` (unit: tools-g).
//!
//! Database population via duplication: duplicate the records of the models
//! given in `model_factors` (name → factor), keeping referential integrity,
//! varying the fields that need it and disabling the constraint checks during
//! the bulk inserts.
//!
//! The Python code operates on ORM `Model`/`Field` objects and
//! `odoo.tools.sql.SQL` expressions; this crate cannot depend on the ORM or
//! on the `sql` unit, so:
//! - [`DuplicateField`] and [`DuplicateModel`] are minimal traits holding
//!   only the attributes the Python code reads (the ORM side implements them
//!   for its `FieldDef`/models — see the status file);
//! - [`DuplicateEnv`] stands in for `env[model_name]`;
//! - [`SqlExpr`] stands in for `SQL` / `SQL.identifier(name)` and renders to
//!   plain SQL text (identifiers quoted like psycopg2 does);
//! - the functions receiving `cr` are `async fn` on
//!   [`odoo::sql_db::Cursor`].

use std::cell::Cell;
use std::future::Future;
use std::sync::OnceLock;

use chrono::{Datelike as _, NaiveDate, NaiveDateTime};
use indexmap::IndexMap;

use odoo::exceptions::SqlErrorKind;
use odoo::prelude::*;
use odoo::sql_db::{quote_identifier, render_literal, Cursor};

/// Min value for a date/datetime field: January 1st, 4 years ago
/// (`MIN_DATETIME`, computed once at first use like the module load).
pub fn min_datetime() -> NaiveDateTime {
    min_max_datetime().0
}

/// Max value for a date/datetime field: now (`MAX_DATETIME`).
pub fn max_datetime() -> NaiveDateTime {
    min_max_datetime().1
}

fn min_max_datetime() -> &'static (NaiveDateTime, NaiveDateTime) {
    static MIN_MAX: OnceLock<(NaiveDateTime, NaiveDateTime)> = OnceLock::new();
    MIN_MAX.get_or_init(|| {
        let now = chrono::Local::now().naive_local();
        let min = NaiveDate::from_ymd_opt(now.year() - 4, 1, 1)
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .expect("a valid MIN_DATETIME");
        (min, now)
    })
}

/// A minimal stand-in for `odoo.tools.sql.SQL` (unit tools-sql): either a
/// quoted identifier (`SQL.identifier(name)`) or literal SQL text.
#[derive(Debug, Clone, PartialEq)]
pub enum SqlExpr {
    Identifier(String),
    Raw(String),
}

impl SqlExpr {
    /// The SQL text (identifiers quoted like psycopg2 does).
    pub fn render(&self) -> String {
        match self {
            SqlExpr::Identifier(name) => quote_identifier(name),
            SqlExpr::Raw(sql) => sql.clone(),
        }
    }
}

/// The attributes of a `Field` the duplication algorithm reads. The ORM
/// implements this for its field definition type.
pub trait DuplicateField {
    /// `field.name`
    fn name(&self) -> &str;
    /// `field.type`
    fn type_name(&self) -> &str;
    /// `field.comodel_name`
    fn comodel_name(&self) -> Option<&str>;
    /// `field.relation` (the relation table of a many2many)
    fn relation(&self) -> Option<&str>;
    /// `field.model_name` (the left side of a many2many)
    fn model_name(&self) -> Option<&str>;
    /// `field.column1`
    fn column1(&self) -> Option<&str>;
    /// `field.column2`
    fn column2(&self) -> Option<&str>;
    /// `field.base_field.column1`
    fn base_field_column1(&self) -> Option<&str>;
    /// `field.base_field.column2`
    fn base_field_column2(&self) -> Option<&str>;
    /// `field.company_dependent`
    fn company_dependent(&self) -> bool;
    /// `field.sql_column_type` (the SQL type used to cast values)
    fn sql_column_type(&self) -> &str;
    /// `field.translate`
    fn translate(&self) -> bool;
    /// `field.index` (`Some("trigram")` for a trigram index)
    fn index(&self) -> Option<&str>;
    /// `field.attachment`
    fn attachment(&self) -> bool;
    /// `field.store`
    fn store(&self) -> bool;
    /// `field.column_type`, truthy when the field has a column
    fn has_column_type(&self) -> bool;
    /// `field.copy`
    fn copy(&self) -> bool;
}

/// The subset of the ORM `Model` API the duplication algorithm reads. The
/// ORM models implement this (and so does [`Many2manyModelWrapper`]).
pub trait DuplicateModel {
    /// `_name`
    fn name(&self) -> &str;
    /// `_table`
    fn table(&self) -> &str;
    /// `_inherits`: the delegated model names
    fn inherits(&self) -> Vec<&str>;
    /// `_rec_name` ('' when unset)
    fn rec_name(&self) -> &str;
    /// `_rec_names_search`
    fn rec_names_search(&self) -> Vec<&str>;
    /// `_fields`, in definition order
    fn fields(&self) -> Vec<(&str, &dyn DuplicateField)>;
}

/// The subset of the `Environment` used here (`env[name]` and the registry
/// iteration of `infer_many2many_model`).
pub trait DuplicateEnv {
    /// `env[name]`: the model registered with this `_name`.
    fn model(&self, name: &str) -> OdooResult<&dyn DuplicateModel>;
    /// `env.registry`: the name of the model whose `_table` is `table`, if
    /// any (`for model_name, model_class in env.registry.items(): if
    /// model_class._table == field.relation`).
    fn model_name_for_table(&self, table: &str) -> Option<&str>;
}

/// A real model or the [`Many2manyModelWrapper`] returned by
/// [`infer_many2many_model`].
pub enum ModelRef<'a> {
    Real(&'a dyn DuplicateModel),
    Wrapper(Many2manyModelWrapper),
}

impl ModelRef<'_> {
    pub fn as_dyn(&self) -> &dyn DuplicateModel {
        match self {
            ModelRef::Real(model) => *model,
            ModelRef::Wrapper(wrapper) => wrapper,
        }
    }
}

/// `get_field_variation_date(model, field, factor, series_alias)`: distribute
/// the duplication series evenly between [field-total_days, field]. We use a
/// hard limit of (MAX_DATETIME - MIN_DATETIME) years in the past to avoid
/// setting duplicated records too far back in the past.
pub fn get_field_variation_date(_model: &dyn DuplicateModel, field: &dyn DuplicateField, factor: i64, series_alias: &str) -> SqlExpr {
    let total_days = ((max_datetime() - min_datetime()).num_days()).min(factor);
    let cast_type = field.sql_column_type();
    let series = quote_identifier(series_alias);

    let redistribute = |value: String| -> String {
        format!(
            "({value} - ({factor} - {series}) * ({total_days}::float/{factor}) * interval '1 days')::{cast_type}"
        )
    };

    if !field.company_dependent() {
        return SqlExpr::Raw(redistribute(quote_identifier(field.name())));
    }
    // company_dependent -> jsonb
    SqlExpr::Raw(format!(
        "(SELECT jsonb_object_agg(key, {}) FROM jsonb_each_text({}))",
        redistribute(format!("value::{cast_type}")),
        quote_identifier(field.name()),
    ))
}

/// `get_field_variation_char(field, postfix=None)`: append the `postfix`
/// string to a char|text field. If no postfix is provided, returns no
/// variation. The `postfix` is either an identifier (like the series alias)
/// or a literal SQL text (like `CHR(...)`).
pub fn get_field_variation_char(field: &dyn DuplicateField, postfix: Option<SqlExpr>) -> SqlExpr {
    let Some(postfix) = postfix else {
        return SqlExpr::Identifier(field.name().to_string());
    };
    let field_ident = quote_identifier(field.name());
    let postfix = postfix.render();
    // if the field is translatable, it's a JSONB column, we vary all values
    // for each key
    if field.translate() {
        SqlExpr::Raw(format!(
            "(SELECT jsonb_object_agg(key, value || {postfix})\nFROM jsonb_each_text({field_ident}))"
        ))
    } else {
        // no postfix for fields that are an '' (no point to) or '/' (default
        // /draft name for many model's records)
        SqlExpr::Raw(format!(
            "CASE\nWHEN {field_ident} IS NULL OR {field_ident} IN ('/', '')\nTHEN {field_ident}\nELSE {field_ident} || {postfix}\nEND"
        ))
    }
}

/// `field_needs_variation(model, field)`: return True/False depending on if
/// the field needs to be varied (unique constraints, date distribution,
/// `_rec_names_search`, trigram index). The `is_unique` lookup reads the
/// PostgreSQL catalogs, so the cursor is needed.
pub async fn field_needs_variation(cr: &Cursor, model: &dyn DuplicateModel, field: &dyn DuplicateField) -> OdooResult<bool> {
    // Many2one fields are not considered, as a name_search would resolve it
    // to the _rec_names_search of the related model
    let in_names_search = model.rec_names_search().contains(&field.name());
    let in_name = !model.rec_name().is_empty() && field.name() == model.rec_name();
    if (in_name || in_names_search) && field.type_name() != "many2one" {
        return Ok(true);
    }
    if matches!(field.type_name(), "date" | "datetime") {
        return Ok(true);
    }
    if field.index() == Some("trigram") {
        return Ok(true);
    }
    is_unique(cr, model, field).await
}

/// `is_unique`: an unique constraint is enforced by Postgres as an unique
/// index, whether it's defined as a constraint on the table, or as a manual
/// unique index. Both type of constraint are present in the index catalog.
async fn is_unique(cr: &Cursor, model: &dyn DuplicateModel, field: &dyn DuplicateField) -> OdooResult<bool> {
    cr.execute(
        "SELECT EXISTS(SELECT 1\nFROM pg_index idx\nJOIN pg_class t ON t.oid = idx.indrelid\nJOIN pg_class i ON i.oid = idx.indexrelid\nJOIN pg_attribute a ON a.attnum = ANY (idx.indkey) AND a.attrelid = t.oid\nWHERE t.relname = %s  -- tablename\nAND a.attname = %s  -- column\nAND t.relnamespace = current_schema::regnamespace\nAND idx.indisunique = TRUE) AS is_unique;",
        &[Value::from(model.table()), Value::from(field.name())],
    )
    .await?;
    let row = cr.fetchone().await?.ok_or_else(|| OdooError::internal("is_unique returned no row"))?;
    Ok(row.first().and_then(Value::as_bool).unwrap_or(false))
}

/// `get_field_variation(model, field, factor, series_alias)`: return a
/// variation of the source field, to avoid unique constraint, or better
/// distribute data.
pub fn get_field_variation(model: &dyn DuplicateModel, field: &dyn DuplicateField, factor: i64, series_alias: &str) -> SqlExpr {
    match field.type_name() {
        "char" | "text" => get_field_variation_char(field, Some(SqlExpr::Identifier(series_alias.to_string()))),
        "date" | "datetime" => get_field_variation_date(model, field, factor, series_alias),
        "html" => {
            // For the sake of simplicity we don't vary html fields
            SqlExpr::Identifier(field.name().to_string())
        }
        _ => {
            log::warn!(
                "The field {} of type {} was marked to be varied, but no variation branch was found! Defaulting to a raw copy.",
                field.name(),
                field.type_name()
            );
            // fallback on a raw copy
            SqlExpr::Identifier(field.name().to_string())
        }
    }
}

/// `fetch_last_id(model)`.
pub async fn fetch_last_id(cr: &Cursor, model: &dyn DuplicateModel) -> OdooResult<i64> {
    cr.execute_raw(format!(
        "SELECT id FROM {} ORDER BY id DESC LIMIT 1",
        quote_identifier(model.table())
    ))
    .await?;
    let row = cr.fetchone().await?.ok_or_else(|| OdooError::internal("fetch_last_id returned no row"))?;
    row.first().and_then(Value::as_i64).ok_or_else(|| OdooError::internal("fetch_last_id returned no id"))
}

/// `duplicate_field(model, field, duplicated, factors, table_alias='t',
/// series_alias='s')`: return the source expression for copying the field.
/// `table_alias` and `series_alias` are the identifiers used to reference the
/// currently being duplicated table and its series, respectively.
#[allow(clippy::too_many_arguments)]
pub async fn duplicate_field(
    cr: &Cursor,
    model: &dyn DuplicateModel,
    field: &dyn DuplicateField,
    duplicated: &mut IndexMap<String, i64>,
    factors: &IndexMap<String, i64>,
    table_alias: &str,
    series_alias: &str,
) -> OdooResult<Option<SqlExpr>> {
    let model_name = model.name().to_string();
    if field.name() == "id" {
        let last_id = fetch_last_id(cr, model).await?;
        duplicated.insert(model_name, last_id);
        return Ok(Some(SqlExpr::Raw(format!(
            "id + {last_id} * {}",
            quote_identifier(series_alias)
        ))));
    }
    match field.type_name() {
        // there is nothing to copy, as its value is implicitly read from the
        // inverse Many2one / the m2m is copied through its relation table
        "one2many" | "many2many" => Ok(None),
        "many2one" => {
            // if the comodel was priorly duplicated, remap the many2one to the
            // new copies
            let comodel_name = field
                .comodel_name()
                .ok_or_else(|| OdooError::internal(format!("field {} has no comodel", field.name())))?
                .to_string();
            if let Some(&comodel_max_id) = duplicated.get(&comodel_name) {
                let factor = factors
                    .get(&comodel_name)
                    .copied()
                    .ok_or_else(|| OdooError::internal(format!("no factor for model {comodel_name}")))?;
                // we use MOD() instead of %, because % cannot be correctly
                // escaped, it's a limitation of the SQL wrapper
                return Ok(Some(SqlExpr::Raw(format!(
                    "{}.{} + {comodel_max_id} * (MOD({} - 1, {factor}) + 1)",
                    quote_identifier(table_alias),
                    quote_identifier(field.name()),
                    quote_identifier(series_alias),
                ))));
            }
            Ok(Some(copy(cr, model, field, factors, series_alias).await?))
        }
        // TODO of the Python source: in the case of a reference field, there
        // is no comodel, but it's specified as the value of the field
        // specified by model_field; for now we raw-copy it
        "many2one_reference" => Ok(Some(copy(cr, model, field, factors, series_alias).await?)),
        // copy only binary field that are inlined in the table
        "binary" if field.attachment() => Ok(None),
        _ => Ok(Some(copy(cr, model, field, factors, series_alias).await?)),
    }
}

/// The inner `copy(field_)` of the Python `duplicate_field`: vary the field
/// when needed, raw-copy it otherwise.
async fn copy(
    cr: &Cursor,
    model: &dyn DuplicateModel,
    field: &dyn DuplicateField,
    factors: &IndexMap<String, i64>,
    series_alias: &str,
) -> OdooResult<SqlExpr> {
    if field_needs_variation(cr, model, field).await? {
        let factor = factors
            .get(model.name())
            .copied()
            .ok_or_else(|| OdooError::internal(format!("no factor for model {}", model.name())))?;
        Ok(get_field_variation(model, field, factor, series_alias))
    } else {
        Ok(SqlExpr::Identifier(field.name().to_string()))
    }
}

/// `DuplicateContext`: holds the state of the two context managers.
pub struct DuplicateContext {
    /// Python: plain attribute mutated on `InsufficientPrivilege`; a `Cell`
    /// so both context managers can borrow the context immutably.
    has_session_replication_role: Cell<bool>,
}

impl Default for DuplicateContext {
    fn default() -> Self {
        Self::new()
    }
}

fn is_insufficient_privilege(error: &OdooError) -> bool {
    matches!(error, OdooError::Sql(sql) if sql.kind == SqlErrorKind::InsufficientPrivilege)
}

impl DuplicateContext {
    pub fn new() -> Self {
        DuplicateContext { has_session_replication_role: Cell::new(true) }
    }

    /// The `__enter__` of `ignore_fkey_constraints(model)`: disable Fkey
    /// constraints checks by setting the session to replica. Returns `Ok(true)`
    /// when the role was set (`Ok(false)` when it is already disabled, i.e.
    /// the context manager yields immediately). On `InsufficientPrivilege` the
    /// transaction is reset, the role switching is disabled for good and
    /// nothing was entered.
    pub async fn ignore_fkey_constraints_enter(&self, cr: &Cursor) -> OdooResult<bool> {
        if !self.has_session_replication_role.get() {
            return Ok(false);
        }
        match cr.execute_raw("SET session_replication_role TO replica").await {
            Ok(()) => Ok(true),
            Err(error) if is_insufficient_privilege(&error) => {
                self.ignore_fkey_constraints_retry(cr).await?;
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// The `except InsufficientPrivilege` branch: warn, reset the transaction
    /// and disable the role switching for good (the `with` body runs again
    /// without it — see `process`).
    pub async fn ignore_fkey_constraints_retry(&self, cr: &Cursor) -> OdooResult<()> {
        log::warn!(
            "Cannot ignore Fkey constraints during insertion due to insufficient privileges for current pg_role. \
             Resetting transaction and retrying to duplicate without dropping the check on Fkey constraints. \
             The bulk insertion will be vastly slower than anticipated."
        );
        cr.rollback().await?;
        self.has_session_replication_role.set(false);
        Ok(())
    }

    /// The `__exit__` of `ignore_fkey_constraints`: reset the role back
    /// (skipped when nothing was entered or when the body failed — the Python
    /// generator then ends without running the `RESET`).
    pub async fn ignore_fkey_constraints_exit(&self, cr: &Cursor, entered: bool) -> OdooResult<()> {
        if entered {
            cr.execute_raw("RESET session_replication_role").await?;
        }
        Ok(())
    }

    /// The `__enter__` of `ignore_indexes(model)`: temporarily drop the
    /// indexes on the table to speed up insertion (PKey and Unique indexes
    /// are kept for constraints). Returns the dropped indexes; empty when
    /// there was nothing to drop (the context manager yields immediately).
    pub async fn ignore_indexes_enter(&self, cr: &Cursor, model: &dyn DuplicateModel) -> OdooResult<Vec<Object>> {
        cr.execute(
            "SELECT indexname AS name, indexdef AS definition\nFROM pg_indexes\nWHERE tablename = %s\nAND schemaname = current_schema\nAND indexname NOT LIKE %s\nAND indexdef NOT LIKE %s",
            &[Value::from(model.table()), Value::from("%pkey"), Value::from("%UNIQUE%")],
        )
        .await?;
        let indexes = cr.dictfetchall().await?;
        if indexes.is_empty() {
            return Ok(Vec::new());
        }
        log::info!("Dropping indexes on table {}...", model.table());
        for index in &indexes {
            let name = index.str("name")?;
            cr.execute_raw(format!("DROP INDEX {} CASCADE", quote_identifier(name))).await?;
        }
        Ok(indexes)
    }

    /// The `__exit__` of `ignore_indexes`: add the indexes back (the
    /// definitions come from the database).
    pub async fn ignore_indexes_exit(&self, cr: &Cursor, model: &dyn DuplicateModel, indexes: &[Object]) -> OdooResult<()> {
        if indexes.is_empty() {
            return Ok(());
        }
        log::info!("Adding indexes back on table {}...", model.table());
        for index in indexes {
            // definition comes from the database
            cr.execute_raw(index.str("definition")?).await?;
        }
        let _ = model;
        Ok(())
    }
}

/// `duplicate_model(model, duplicated, factors, separator_code)`: duplicate
/// the records of one model with a bulk `INSERT ... SELECT`.
pub async fn duplicate_model(
    cr: &Cursor,
    model: &dyn DuplicateModel,
    duplicated: &mut IndexMap<String, i64>,
    factors: &IndexMap<String, i64>,
    separator_code: i64,
) -> OdooResult<()> {
    if duplicated.contains_key(model.name()) {
        return Err(OdooError::internal(format!(
            "We do not duplicate a model ({}) that has already been duplicated.",
            model.name()
        )));
    }
    log::info!("Duplicating model {} {} times...", model.name(), factors.get(model.name()).copied().unwrap_or(0));
    let mut dest_fields: Vec<String> = Vec::new();
    let mut src_fields: Vec<String> = Vec::new();
    let mut update_fields: Vec<&dyn DuplicateField> = Vec::new();
    let table_alias = "t";
    let series_alias = "s";
    // process all stored fields (that has a respective column), if the model
    // has an 'id', it's processed first
    let mut fields = model.fields();
    fields.sort_by_key(|(name, _)| *name != "id");
    for (_, field) in fields {
        let has_column = field.store() && field.has_column_type();
        if has_column {
            let needs_variation = field_needs_variation(cr, model, field).await?;
            if needs_variation && matches!(field.type_name(), "char" | "text") {
                update_fields.push(field);
            }
            let src = duplicate_field(cr, model, field, duplicated, factors, table_alias, series_alias).await?;
            if let Some(src) = src {
                dest_fields.push(quote_identifier(field.name()));
                src_fields.push(src.render());
            }
        }
    }
    // Update char/text fields for existing rows, to allow re-entrance
    if !update_fields.is_empty() {
        let src_columns: Vec<String> = update_fields.iter().map(|field| quote_identifier(field.name())).collect();
        let dest_columns: Vec<String> = update_fields
            .iter()
            .map(|field| get_field_variation_char(*field, Some(SqlExpr::Raw(format!("CHR({separator_code})")))).render())
            .collect();
        cr.execute_raw(format!(
            "UPDATE {} SET ({}) = ROW({})",
            quote_identifier(model.table()),
            src_columns.join(", "),
            dest_columns.join(", "),
        ))
        .await?;
    }
    let factor = factors
        .get(model.name())
        .copied()
        .ok_or_else(|| OdooError::internal(format!("no factor for model {}", model.name())))?;
    cr.execute_raw(format!(
        "INSERT INTO {} ({})\nSELECT {} FROM {} {},\nGENERATE_SERIES(1, {factor}) {}",
        quote_identifier(model.table()),
        dest_fields.join(", "),
        src_fields.join(", "),
        quote_identifier(model.table()),
        quote_identifier(table_alias),
        quote_identifier(series_alias),
    ))
    .await?;
    // normally copying the 'id' will set the model entry in the duplicated
    // dict, but for the case of a table with no 'id' (ex: Many2many), we add
    // manually, by reading the key and having the defaultdict do the
    // insertion, with a default value of 0
    let entry = duplicated.entry(model.name().to_string()).or_insert(0);
    if *entry != 0 {
        // in case we duplicated a model with an 'id', we update the sequence
        let last_id = fetch_last_id(cr, model).await?;
        let sequence = render_literal(&Value::from(format!("{}_id_seq", model.table())));
        cr.execute_raw(format!("SELECT SETVAL({sequence}, {last_id}, TRUE)")).await?;
    }
    Ok(())
}

/// A `Many2one` field of the wrapped relation table (`Many2oneFieldWrapper`).
#[derive(Debug, Clone)]
pub struct Many2oneFieldWrapper {
    name: String,
    comodel_name: String,
}

impl Many2oneFieldWrapper {
    pub fn new(field_name: &str, comodel_name: &str) -> Self {
        Many2oneFieldWrapper { name: field_name.to_string(), comodel_name: comodel_name.to_string() }
    }
}

impl DuplicateField for Many2oneFieldWrapper {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &str {
        "many2one"
    }
    fn comodel_name(&self) -> Option<&str> {
        Some(&self.comodel_name)
    }
    fn relation(&self) -> Option<&str> {
        None
    }
    fn model_name(&self) -> Option<&str> {
        None
    }
    fn column1(&self) -> Option<&str> {
        None
    }
    fn column2(&self) -> Option<&str> {
        None
    }
    fn base_field_column1(&self) -> Option<&str> {
        None
    }
    fn base_field_column2(&self) -> Option<&str> {
        None
    }
    fn company_dependent(&self) -> bool {
        false
    }
    fn sql_column_type(&self) -> &str {
        "int4"
    }
    fn translate(&self) -> bool {
        false
    }
    fn index(&self) -> Option<&str> {
        None
    }
    fn attachment(&self) -> bool {
        false
    }
    fn store(&self) -> bool {
        true
    }
    fn has_column_type(&self) -> bool {
        true
    }
    fn copy(&self) -> bool {
        false
    }
}

/// A fake duck-typed model for the duplication algorithm, built around the
/// implicit relation table of an ORM-generated many2many
/// (`Many2manyModelWrapper`).
#[derive(Debug, Clone)]
pub struct Many2manyModelWrapper {
    name: String,
    column1_field: Many2oneFieldWrapper,
    column2_field: Many2oneFieldWrapper,
}

impl Many2manyModelWrapper {
    /// `__init__(env, field)`: a m2m doesn't have a `_name`, so we use the
    /// tablename. column1 refers to the model, while column2 refers to the
    /// comodel.
    pub fn new(field: &dyn DuplicateField) -> Self {
        let relation = field.relation().unwrap_or_default().to_string();
        // if the field is inherited, the column attributes are defined on the
        // base_field
        let column1 = field.column1().or(field.base_field_column1()).unwrap_or_default();
        let column2 = field.column2().or(field.base_field_column2()).unwrap_or_default();
        Many2manyModelWrapper {
            name: relation.clone(),
            column1_field: Many2oneFieldWrapper::new(column1, field.model_name().unwrap_or_default()),
            column2_field: Many2oneFieldWrapper::new(column2, field.comodel_name().unwrap_or_default()),
        }
    }
}

impl DuplicateModel for Many2manyModelWrapper {
    fn name(&self) -> &str {
        &self.name
    }
    fn table(&self) -> &str {
        &self.name
    }
    fn inherits(&self) -> Vec<&str> {
        Vec::new()
    }
    fn rec_name(&self) -> &str {
        ""
    }
    fn rec_names_search(&self) -> Vec<&str> {
        Vec::new()
    }
    fn fields(&self) -> Vec<(&str, &dyn DuplicateField)> {
        vec![
            (self.column1_field.name.as_str(), &self.column1_field as &dyn DuplicateField),
            (self.column2_field.name.as_str(), &self.column2_field as &dyn DuplicateField),
        ]
    }
}

/// `infer_many2many_model(env, field)`: returns the relation model used for
/// the m2m — if it's a custom model, return the model; if it's an implicit
/// table generated by the ORM, return a wrapped model.
pub fn infer_many2many_model<'a>(env: &'a dyn DuplicateEnv, field: &dyn DuplicateField) -> OdooResult<ModelRef<'a>> {
    // check if the relation is an existing model
    let relation = field.relation().unwrap_or_default();
    if let Some(model_name) = env.model_name_for_table(relation) {
        return Ok(ModelRef::Real(env.model(model_name)?));
    }
    // the relation is a relational table, return a wrapped version
    Ok(ModelRef::Wrapper(Many2manyModelWrapper::new(field)))
}

/// `duplicate_models(model_factors, separator_code)`: create `factor` new
/// records using existing records as templates. If a dependency is found for
/// a specific model, but it isn't specified by the user, it will inherit the
/// factor of the dependant model.
///
/// (The Python version takes `dict[Model, int]`; here the models are keyed by
/// `_name` and resolved through [`DuplicateEnv`].)
pub async fn duplicate_models(
    cr: &Cursor,
    env: &dyn DuplicateEnv,
    model_factors: &mut IndexMap<String, i64>,
    separator_code: i64,
) -> OdooResult<()> {
    let mut duplicated: IndexMap<String, i64> = IndexMap::new();
    let ctx = DuplicateContext::new();
    let model_names: Vec<String> = model_factors.keys().cloned().collect();
    for model_name in model_names {
        let model = env.model(&model_name)?;
        process(cr, env, ModelRef::Real(model), &mut duplicated, model_factors, separator_code, &ctx).await?;
    }
    Ok(())
}

/// The recursive `process(model_)` closure of the Python `duplicate_models`.
#[allow(clippy::too_many_arguments)]
fn process<'a>(
    cr: &'a Cursor,
    env: &'a dyn DuplicateEnv,
    model: ModelRef<'a>,
    duplicated: &'a mut IndexMap<String, i64>,
    model_factors: &'a mut IndexMap<String, i64>,
    separator_code: i64,
    ctx: &'a DuplicateContext,
) -> std::pin::Pin<Box<dyn Future<Output = OdooResult<()>> + 'a>> {
    Box::pin(async move {
        let model = model.as_dyn();
        if duplicated.contains_key(model.name()) {
            return Ok(());
        }
        // if there are no records, there is nothing to duplicate
        if !has_records(cr, model).await? {
            duplicated.insert(model.name().to_string(), 0);
            return Ok(());
        }

        // if the model has _inherits, the delegated models need to have been
        // duplicated before the current one
        for inherit_name in model.inherits() {
            let inherit = env.model(inherit_name)?;
            process(cr, env, ModelRef::Real(inherit), duplicated, model_factors, separator_code, ctx).await?;
        }

        // with ctx.ignore_fkey_constraints(model_), ctx.ignore_indexes(model_):
        //     duplicate_model(model_, duplicated, model_factors, separator_code)
        // The Python @contextmanager re-yields the whole `with` body when the
        // duplication fails with InsufficientPrivilege, so the retry loop is
        // written out here around the enter/exit pairs.
        let mut entered_role = ctx.ignore_fkey_constraints_enter(cr).await?;
        loop {
            let indexes = ctx.ignore_indexes_enter(cr, model).await?;
            let result = duplicate_model(cr, model, &mut *duplicated, &mut *model_factors, separator_code).await;
            let indexes_exit = ctx.ignore_indexes_exit(cr, model, &indexes).await;
            match (result, indexes_exit) {
                (Ok(()), Ok(())) => break,
                (_, Err(error)) => return Err(error),
                (Err(error), _) => {
                    if entered_role && is_insufficient_privilege(&error) {
                        // the outer context manager retries the body without
                        // the replica role
                        ctx.ignore_fkey_constraints_retry(cr).await?;
                        entered_role = false;
                        continue;
                    }
                    // any other error propagates: the generator ends without
                    // running the RESET
                    return Err(error);
                }
            }
        }
        ctx.ignore_fkey_constraints_exit(cr, entered_role).await?;

        // models on the other end of X2many relation should also be
        // duplicated (ex: to avoid SO with no SOL)
        for (_, field) in model.fields() {
            if field.store() && field.copy() {
                match field.type_name() {
                    "one2many" => {
                        let comodel_name = field
                            .comodel_name()
                            .ok_or_else(|| OdooError::internal(format!("field {} has no comodel", field.name())))?;
                        if comodel_name != model.name() {
                            let factor = model_factors
                                .get(model.name())
                                .copied()
                                .ok_or_else(|| OdooError::internal(format!("no factor for model {}", model.name())))?;
                            model_factors.insert(comodel_name.to_string(), factor);
                            let comodel = env.model(comodel_name)?;
                            process(cr, env, ModelRef::Real(comodel), duplicated, model_factors, separator_code, ctx).await?;
                        }
                    }
                    "many2many" => {
                        let m2m_model = infer_many2many_model(env, field)?;
                        let factor = model_factors
                            .get(model.name())
                            .copied()
                            .ok_or_else(|| OdooError::internal(format!("no factor for model {}", model.name())))?;
                        let m2m_name = m2m_model.as_dyn().name().to_string();
                        model_factors.insert(m2m_name.clone(), factor);
                        process(cr, env, m2m_model, duplicated, model_factors, separator_code, ctx).await?;
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    })
}

/// `has_records(model_)`.
async fn has_records(cr: &Cursor, model: &dyn DuplicateModel) -> OdooResult<bool> {
    cr.execute_raw(format!("SELECT EXISTS (SELECT 1 FROM {})", quote_identifier(model.table()))).await?;
    let row = cr.fetchone().await?.ok_or_else(|| OdooError::internal("has_records returned no row"))?;
    Ok(row.first().and_then(Value::as_bool).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A configurable field for the tests.
    #[derive(Debug, Default, Clone)]
    struct TestField {
        name: &'static str,
        type_name: &'static str,
        comodel_name: Option<&'static str>,
        model_name: Option<&'static str>,
        relation: Option<&'static str>,
        column1: Option<&'static str>,
        column2: Option<&'static str>,
        base_field_column1: Option<&'static str>,
        base_field_column2: Option<&'static str>,
        translate: bool,
        company_dependent: bool,
        sql_column_type: &'static str,
        index: Option<&'static str>,
        attachment: bool,
    }

    impl DuplicateField for TestField {
        fn name(&self) -> &str {
            self.name
        }
        fn type_name(&self) -> &str {
            self.type_name
        }
        fn comodel_name(&self) -> Option<&str> {
            self.comodel_name
        }
        fn relation(&self) -> Option<&str> {
            self.relation
        }
        fn model_name(&self) -> Option<&str> {
            self.model_name
        }
        fn column1(&self) -> Option<&str> {
            self.column1
        }
        fn column2(&self) -> Option<&str> {
            self.column2
        }
        fn base_field_column1(&self) -> Option<&str> {
            self.base_field_column1
        }
        fn base_field_column2(&self) -> Option<&str> {
            self.base_field_column2
        }
        fn company_dependent(&self) -> bool {
            self.company_dependent
        }
        fn sql_column_type(&self) -> &str {
            self.sql_column_type
        }
        fn translate(&self) -> bool {
            self.translate
        }
        fn index(&self) -> Option<&str> {
            self.index
        }
        fn attachment(&self) -> bool {
            self.attachment
        }
        fn store(&self) -> bool {
            true
        }
        fn has_column_type(&self) -> bool {
            true
        }
        fn copy(&self) -> bool {
            true
        }
    }

    #[derive(Debug, Default)]
    struct TestModel;

    impl DuplicateModel for TestModel {
        fn name(&self) -> &str {
            "test.model"
        }
        fn table(&self) -> &str {
            "test_model"
        }
        fn inherits(&self) -> Vec<&str> {
            Vec::new()
        }
        fn rec_name(&self) -> &str {
            ""
        }
        fn rec_names_search(&self) -> Vec<&str> {
            Vec::new()
        }
        fn fields(&self) -> Vec<(&str, &dyn DuplicateField)> {
            Vec::new()
        }
    }

    #[test]
    fn sql_expr_renders() {
        assert_eq!(SqlExpr::Identifier("name".to_string()).render(), "\"name\"");
        assert_eq!(SqlExpr::Raw("id + 3 * \"s\"".to_string()).render(), "id + 3 * \"s\"");
        assert_eq!(quote_identifier("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn char_variation() {
        let model = TestModel;
        let field = TestField { name: "name", type_name: "char", ..Default::default() };
        // no postfix: the raw identifier
        assert_eq!(get_field_variation_char(&field, None), SqlExpr::Identifier("name".to_string()));
        // the series alias as postfix identifier
        let variation = get_field_variation_char(&field, Some(SqlExpr::Identifier("s".to_string()))).render();
        assert_eq!(
            variation,
            "CASE\nWHEN \"name\" IS NULL OR \"name\" IN ('/', '')\nTHEN \"name\"\nELSE \"name\" || \"s\"\nEND"
        );
        // a CHR() literal postfix
        let variation = get_field_variation_char(&field, Some(SqlExpr::Raw("CHR(88)".to_string()))).render();
        assert!(variation.ends_with("ELSE \"name\" || CHR(88)\nEND"), "{variation}");
        // translatable fields are jsonb, every key is varied
        let field = TestField { name: "label", type_name: "char", translate: true, ..Default::default() };
        let variation = get_field_variation_char(&field, Some(SqlExpr::Identifier("s".to_string()))).render();
        assert_eq!(
            variation,
            "(SELECT jsonb_object_agg(key, value || \"s\")\nFROM jsonb_each_text(\"label\"))"
        );
        let _ = &model;
    }

    #[test]
    fn date_variation() {
        let model = TestModel;
        let field = TestField { name: "date", type_name: "date", sql_column_type: "date", ..Default::default() };
        let factor = 3;
        let variation = get_field_variation_date(&model, &field, factor, "s").render();
        let total_days = (max_datetime() - min_datetime()).num_days().min(factor);
        assert_eq!(
            variation,
            format!("(\"date\" - (3 - \"s\") * ({total_days}::float/3) * interval '1 days')::date")
        );
        // company_dependent fields are jsonb: every key is redistributed
        let field = TestField { name: "amount", type_name: "float", company_dependent: true, sql_column_type: "double precision", ..Default::default() };
        let variation = get_field_variation_date(&model, &field, factor, "s").render();
        assert_eq!(
            variation,
            format!(
                "(SELECT jsonb_object_agg(key, (value::double precision - (3 - \"s\") * ({total_days}::float/3) * interval '1 days')::double precision) FROM jsonb_each_text(\"amount\"))"
            )
        );
    }

    #[test]
    fn field_variation_dispatch() {
        let model = TestModel;
        // html fields are not varied
        let field = TestField { name: "body", type_name: "html", ..Default::default() };
        assert_eq!(get_field_variation(&model, &field, 2, "s"), SqlExpr::Identifier("body".to_string()));
        // unknown types fall back on a raw copy
        let field = TestField { name: "flag", type_name: "boolean", ..Default::default() };
        assert_eq!(get_field_variation(&model, &field, 2, "s"), SqlExpr::Identifier("flag".to_string()));
        // char fields use the char variation with the series alias
        let field = TestField { name: "name", type_name: "char", ..Default::default() };
        let variation = get_field_variation(&model, &field, 2, "s").render();
        assert!(variation.starts_with("CASE"), "{variation}");
    }

    #[test]
    fn many2many_wrapper() {
        let field = TestField {
            name: "tag_ids",
            type_name: "many2many",
            comodel_name: Some("res.partner"),
            model_name: Some("test.model"),
            relation: Some("test_model_res_partner_rel"),
            base_field_column1: Some("test_model_id"),
            base_field_column2: Some("partner_id"),
            ..Default::default()
        };
        let wrapper = Many2manyModelWrapper::new(&field);
        // _name and _table are the relation table
        assert_eq!(wrapper.name(), "test_model_res_partner_rel");
        assert_eq!(wrapper.table(), "test_model_res_partner_rel");
        assert!(wrapper.inherits().is_empty());
        assert_eq!(wrapper.rec_name(), "");
        // the two many2one columns, with their comodels
        let fields = wrapper.fields();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].0, "test_model_id");
        assert_eq!(fields[0].1.type_name(), "many2one");
        assert_eq!(fields[0].1.comodel_name(), Some("test.model"));
        assert_eq!(fields[1].0, "partner_id");
        assert_eq!(fields[1].1.comodel_name(), Some("res.partner"));
        assert!(fields[1].1.store() && fields[1].1.has_column_type());
        // the direct columns are used when defined
        let field = TestField {
            name: "tag_ids",
            type_name: "many2many",
            model_name: Some("test.model"),
            column1: Some("c1"),
            column2: Some("c2"),
            ..Default::default()
        };
        let wrapper = Many2manyModelWrapper::new(&field);
        let fields = wrapper.fields();
        assert_eq!(fields[0].0, "c1");
        assert_eq!(fields[1].0, "c2");
        // the wrapper m2o fields are not copied by the X2many loop
        assert!(!fields[0].1.copy());
    }
}
