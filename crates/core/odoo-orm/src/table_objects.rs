//! Port of `odoo/orm/table_objects.py` (unit: orm-tables).
//!
//! The named SQL objects attached to a model: [`TableObject`] and its concrete
//! forms `Constraint`, `Index` and `UniqueIndex`. Python declares one class per
//! kind and keeps the objects of a model in `ModelClass._table_object_definitions`;
//! the port keeps the common state in the [`TableObject`] struct and the
//! kind-specific data in [`TableObjectKind`], because the schema machinery
//! (models.py:2604) iterates a mixed list calling `apply_to_database` on each.
//!
//! Gaps imposed by the porting order (see `porting/status/orm-tables.md`):
//! * the callable forms of `ConstraintMessageType` / `IndexDefinitionType`
//!   are not carried (only the string forms);
//! * the `Registry`/`Environment` gap of the unit phase is closed at
//!   integration: the database-facing methods take the model recordset like
//!   Python, and `apply_to_database` goes through `Registry::post_constraint`.

use std::fmt;

use odoo::prelude::*;
use odoo::sql_db::{BoxFuture, Cursor};

use std::sync::Arc;

use crate::records::Records;

// The odoo-tools dependency: `odoo_tools` is an extern crate in the real crate
// (see crates/core/odoo-orm/Cargo.toml); the unit scratch crate provides it as
// a module instead, and the porting unit's lib.rs re-exports it as
// `crate::odoo_tools` so that this import works in both builds.
#[allow(unused_imports)]

use odoo_tools::sql::{
    constraint_definition, drop_constraint, drop_index, index_definition, make_identifier,
};

/// `ConstraintMessageType = str | Callable[[Environment, psycopg2.extensions.Diagnostics | None], str]`
/// (table_objects.py:17).
///
/// Only the string form is carried for now: the callable form is called with
/// the model environment and the diagnostics of the raised database error, and
/// `Environment` belongs to unit orm-core, which this unit cannot reference
/// yet. The empty string means "use the default message".
pub type ConstraintMessageType = String;

/// `IndexDefinitionType = str | Callable[[Registry], str]` (table_objects.py:21).
///
/// Only the string form is carried for now: the callable form resolves the
/// definition from the registry, and `Registry` belongs to unit orm-core (see
/// the module docs).
pub type IndexDefinitionType = String;

/// Port of the `TableObject` class (table_objects.py:27): declares a SQL object
/// related to the model.
///
/// The identifier of the SQL object will be `"{model._table}_{name}"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableObject {
    /// Python `name`: unique inside the model; `full_name` is in the database.
    /// In Python it is set from the class attribute name minus its leading
    /// underscore by `__set_name__`; the Rust constructors take it as their
    /// first argument.
    pub name: String,
    /// Python `message`: the message shown when the constraint is violated; an
    /// empty string means the default message.
    pub message: ConstraintMessageType,
    /// Python `_module`: the addon declaring the object. Python's
    /// `__set_name__` sets it from the definition class; the model class
    /// machinery of the Rust port must do the same when it collects the objects.
    pub module: String,
    /// The kind-specific data and behaviour: `Constraint`, or `Index`
    /// (`UniqueIndex` is an index with `unique = true`).
    pub kind: TableObjectKind,
}

/// The kind-specific data of a table object: Python's subclasses `Constraint`
/// (table_objects.py:88) and `Index` / `UniqueIndex` (table_objects.py:150,
/// 221).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TableObjectKind {
    /// Python class `Constraint`: a SQL table constraint. The definition of
    /// the constraint is used to `ADD CONSTRAINT` on the table.
    Constraint {
        /// Python `_definition`. Examples of constraint definitions:
        /// - `CHECK (x > 0)`
        /// - `FOREIGN KEY (abc) REFERENCES some_table(id)`
        /// - `UNIQUE (user_id)`
        definition: String,
    },
    /// Python class `Index`: ``CREATE INDEX ... ON model_table <definition>``.
    /// Python `UniqueIndex` is the same with `unique = true`.
    Index {
        /// Python `unique` class attribute (`false` on `Index`, `true` on
        /// `UniqueIndex`).
        unique: bool,
        /// Python `_index_definition`. Example of definition:
        /// - `(group_id, active) WHERE active IS TRUE`
        /// - `USING btree (group_id, user_id)`
        definition: IndexDefinitionType,
    },
}

impl TableObject {
    /// Python `Constraint(definition, message='')` (table_objects.py:94): a SQL
    /// table constraint.
    ///
    /// The definition is the SQL that will be used to add the constraint.
    /// If the constraint is violated, we will show the message to the user
    /// or an empty string to get a default message.
    ///
    /// In Python the object name is the class attribute name minus its leading
    /// underscore (`_amount_positive` gives `amount_positive`); here it is the
    /// `name` argument. A name ending with `_not_null` warns, as
    /// `Constraint.__set_name__` (table_objects.py:118) does: in PostgreSQL 18
    /// that suffix is used automatically for the NOT NULL constraints of
    /// columns.
    pub fn constraint(
        name: impl Into<String>,
        definition: impl Into<String>,
        message: impl Into<ConstraintMessageType>,
    ) -> TableObject {
        let name = name.into();
        if name.ends_with("_not_null") {
            log::warn!(
                "The Constraint \"{name}\" ends with _not_null. In PostgreSQL 18, this suffix \
                 is used automatically for NOT NULL column (required).To avoid any name \
                 clashing, please change the Constraint name."
            );
        }
        let message = message.into();
        TableObject {
            name,
            // Python: `if message: self.message = message` (default: '')
            message: if message.is_empty() { String::new() } else { message },
            module: String::new(),
            kind: TableObjectKind::Constraint { definition: definition.into() },
        }
    }

    /// Python `Index(definition)` (table_objects.py:157): an index in SQL.
    ///
    /// The name of the SQL object will be `"{model._table}_{name}"`. The
    /// definition is the SQL that will be used to create the constraint.
    pub fn index(name: impl Into<String>, definition: impl Into<IndexDefinitionType>) -> TableObject {
        TableObject {
            name: name.into(),
            message: String::new(),
            module: String::new(),
            kind: TableObjectKind::Index { unique: false, definition: definition.into() },
        }
    }

    /// Python `UniqueIndex(definition, message='')` (table_objects.py:228): a
    /// unique index in SQL.
    ///
    /// The name of the SQL object will be `"{model._table}_{name}"`. The
    /// definition is the SQL that will be used to create the constraint.
    /// You can also specify a message to be used when constraint is violated.
    pub fn unique_index(
        name: impl Into<String>,
        definition: impl Into<IndexDefinitionType>,
        message: impl Into<ConstraintMessageType>,
    ) -> TableObject {
        let message = message.into();
        TableObject {
            name: name.into(),
            // Python: `if message: self.message = message` (default: '')
            message: if message.is_empty() { String::new() } else { message },
            module: String::new(),
            kind: TableObjectKind::Index { unique: true, definition: definition.into() },
        }
    }

    /// Port of `TableObject.get_definition` (table_objects.py:53), overridden by
    /// the concrete kinds:
    ///
    /// * `Constraint.get_definition` (table_objects.py:115) returns the
    ///   definition given at construction;
    /// * `Index.get_definition` (table_objects.py:170) returns
    ///   `"UNIQUE INDEX <definition>"` for a unique index, `"INDEX <definition>"`
    ///   otherwise, and an empty string when nothing is declared (e.g. a
    ///   conditional index disabled for this registry).
    ///
    /// The `registry` parameter of the Python methods is only used to resolve
    /// the callable index definitions, which this unit does not carry yet.
    pub fn get_definition(&self) -> String {
        match &self.kind {
            TableObjectKind::Constraint { definition } => definition.clone(),
            TableObjectKind::Index { unique, definition } => {
                if definition.is_empty() {
                    return String::new();
                }
                format!("{}INDEX {definition}", if *unique { "UNIQUE " } else { "" })
            }
        }
    }

    /// Port of `TableObject.full_name` (table_objects.py:56): the database name
    /// of the SQL object, `"{model._table}_{name}"` passed through
    /// [`make_identifier`]. The Python method takes the model recordset; the
    /// port takes the model's table name, the only thing it uses.
    pub fn full_name(&self, table: &str) -> OdooResult<String> {
        if self.name.is_empty() {
            // Python: assert self.name, f"The table object is not named ({definition})"
            return Err(OdooError::internal(format!(
                "The table object is not named ({})",
                self.get_definition(),
            )));
        }
        Ok(make_identifier(&format!("{table}_{}", self.name)))
    }

    /// Port of `TableObject.get_error_message` (table_objects.py:61): build an
    /// error message for the object/constraint.
    ///
    /// :param model: Optional model on which the constraint is defined
    /// :param diagnostics: Optional diagnostics from the raised exception
    /// :return: Translated error for the user
    ///
    /// The Python method calls the message when it is callable, with the model
    /// environment and the diagnostics; only static messages are carried in
    /// this unit (see the module docs), so the model and diagnostics parameters
    /// are not needed yet.
    pub fn get_error_message(&self) -> &str {
        &self.message
    }

    /// Port of `Constraint.apply_to_database` (table_objects.py:128) /
    /// `Index.apply_to_database` (table_objects.py:179): make the database
    /// match the declaration. The Python methods take the model recordset and
    /// use its cursor, table name and registry; so does the port now that the
    /// registry is reachable.
    pub async fn apply_to_database(&self, model: &Records) -> OdooResult<()> {
        let cr = model.env().cr();
        let table = model.class().table();
        let registry = model.env().registry();
        let conname = self.full_name(&table)?;
        match &self.kind {
            TableObjectKind::Constraint { definition } => {
                let current_definition = constraint_definition(&cr, &table, &conname).await?;
                if current_definition.as_deref() == Some(definition.as_str()) {
                    return Ok(());
                }
                if current_definition.as_deref().is_some_and(|d| !d.is_empty()) {
                    // constraint exists but its definition may have changed
                    drop_constraint(&cr, &table, &conname).await?;
                }
                // Python: model.pool.post_constraint(cr, lambda cr:
                //     sql.add_constraint(cr, model._table, conname, definition), conname)
                // (`odoo_tools::sql::add_constraint`). `Registry.post_constraint`
                // (registry.py:790) runs the function now inside a savepoint, or
                // queues it for `finalize_constraints` when it fails during an
                // upgrade.
                let conname_for_fn = conname.clone();
                let table_for_fn = table.clone();
                let definition_for_fn = definition.clone();
                registry
                    .post_constraint(
                        &cr,
                        Arc::new(move |cr: Cursor| {
                            let conname = conname_for_fn.clone();
                            let table = table_for_fn.clone();
                            let definition = definition_for_fn.clone();
                            Box::pin(async move {
                                odoo_tools::sql::add_constraint(&cr, &table, &conname, &definition).await
                            }) as BoxFuture<'static, OdooResult<()>>
                        }),
                        &conname,
                    )
                    .await
            }
            TableObjectKind::Index { unique, .. } => {
                let definition = self.get_definition();
                let (db_definition, db_comment) = index_definition(&cr, &conname).await?;
                if index_up_to_date(&definition, db_definition.as_deref(), db_comment.as_deref()) {
                    // keep when the definition matches the comment in the database
                    // or if we have an index without a comment (this is used by support to tweak indexes)
                    return Ok(());
                }
                if db_definition.as_deref().is_some_and(|d| !d.is_empty()) {
                    // constraint exists but its definition may have changed
                    drop_index(&cr, &conname, &table).await?;
                }
                // Python re-resolves the definition clause (`Callable` or string);
                // only the string form is carried, so it is the same value.
                let definition_clause = definition.clone();
                if definition_clause.is_empty() {
                    // Don't create index with an empty definition
                    return Ok(());
                }
                // Python: model.pool.post_constraint(cr, lambda cr: sql.add_index(
                //     cr, conname, model._table, comment=definition,
                //     definition=definition_clause, unique=self.unique), conname)
                // (`odoo_tools::sql::add_index`), as above for the constraint.
                let conname_for_fn = conname.clone();
                let table_for_fn = table.clone();
                let definition_for_fn = definition.clone();
                let definition_clause_for_fn = definition_clause.clone();
                let unique = *unique;
                registry
                    .post_constraint(
                        &cr,
                        Arc::new(move |cr: Cursor| {
                            let conname = conname_for_fn.clone();
                            let table = table_for_fn.clone();
                            let definition = definition_for_fn.clone();
                            let definition_clause = definition_clause_for_fn.clone();
                            Box::pin(async move {
                                odoo_tools::sql::add_index(
                                    &cr,
                                    &conname,
                                    &table,
                                    odoo_tools::sql::StrOrSql::Str(definition_clause),
                                    unique,
                                    Some(&definition),
                                )
                                .await
                            }) as BoxFuture<'static, OdooResult<()>>
                        }),
                        &conname,
                    )
                    .await
            }
        }
    }

    /// Port of `Constraint.matches_database` (table_objects.py:143) /
    /// `Index.matches_database` (table_objects.py:209): whether the object
    /// already exists in the database with the declared definition.
    pub async fn matches_database(&self, model: &Records) -> OdooResult<bool> {
        let cr = model.env().cr();
        let table = model.class().table();
        match &self.kind {
            TableObjectKind::Constraint { definition } => {
                let conname = self.full_name(&table)?;
                let current_definition = constraint_definition(&cr, &table, &conname).await?;
                Ok(current_definition.as_deref() == Some(definition.as_str()))
            }
            TableObjectKind::Index { .. } => {
                let definition = self.get_definition();
                if definition.is_empty() {
                    // nothing is declared (e.g. a conditional index disabled for this
                    // registry), so there is nothing to enforce
                    return Ok(true);
                }
                let conname = self.full_name(&table)?;
                let (db_definition, db_comment) = index_definition(&cr, &conname).await?;
                // same "up to date" condition as apply_to_database: the comment matches
                // the declaration, or an uncommented index exists (tweaked by support)
                Ok(index_up_to_date(&definition, db_definition.as_deref(), db_comment.as_deref()))
            }
        }
    }
}

/// The "up to date" condition shared by `Index.apply_to_database` and
/// `Index.matches_database` (table_objects.py:184 and 218): the comment in the
/// database matches the declaration, or an index without a comment exists
/// (tweaked by support). Python truthiness: `not db_comment` accepts both
/// `None` and an empty comment.
fn index_up_to_date(definition: &str, db_definition: Option<&str>, db_comment: Option<&str>) -> bool {
    db_comment == Some(definition)
        || (db_comment.map_or(true, str::is_empty) && db_definition.is_some_and(|d| !d.is_empty()))
}

impl fmt::Display for TableObject {
    /// Port of `__str__` (table_objects.py:79): `(<name>=<definition>, <message>)`
    /// with Python reprs of the strings. Python resolves the definition without
    /// a registry and falls back to `'...'` when it cannot (callable
    /// definitions); the carried string definitions always resolve.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let definition = self.get_definition();
        write!(f, "('{}'='{}', '{}')", self.name, definition, self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Python: `_amount_positive = Constraint("CHECK (amount > 0)")` — the
    /// attribute name minus its leading `_` is the object name; the message
    /// defaults to the empty string.
    #[test]
    fn constraint_defaults() {
        let cons = TableObject::constraint("amount_positive", "CHECK (amount > 0)", "");
        assert_eq!(cons.name, "amount_positive");
        assert_eq!(cons.message, "");
        assert_eq!(cons.module, "");
        assert_eq!(cons.get_definition(), "CHECK (amount > 0)");
        assert_eq!(cons.get_error_message(), "");
    }

    /// Python `__init__`: `if message: self.message = message` — a non-empty
    /// message is kept.
    #[test]
    fn constraint_message() {
        let cons = TableObject::constraint("x", "CHECK (x > 0)", "The amount must be positive");
        assert_eq!(cons.get_error_message(), "The amount must be positive");
    }

    /// `Index.get_definition` / `UniqueIndex`: `UNIQUE INDEX <definition>`,
    /// and an empty string for an empty definition.
    #[test]
    fn index_definitions() {
        let index = TableObject::index("group_active", "(group_id, active) WHERE active IS TRUE");
        assert_eq!(index.get_definition(), "INDEX (group_id, active) WHERE active IS TRUE");
        let unique = TableObject::unique_index(
            "group_active",
            "(group_id, active) WHERE active IS TRUE",
            "The group must be unique",
        );
        assert_eq!(unique.get_definition(), "UNIQUE INDEX (group_id, active) WHERE active IS TRUE");
        assert_eq!(unique.message, "The group must be unique");
        let disabled = TableObject::index("disabled", "");
        assert_eq!(disabled.get_definition(), "");
    }

    /// `full_name`: `"{model._table}_{name}"` through `sql.make_identifier`.
    #[test]
    fn full_name() {
        let cons = TableObject::constraint("amount_positive", "CHECK (amount > 0)", "");
        assert_eq!(cons.full_name("res_partner").unwrap(), "res_partner_amount_positive");
        // names longer than PostgreSQL's 63-character identifier limit are
        // truncated and hashed by make_identifier
        let long_table = "a_very_long_model_table_name_exceeding_the_identifier_limit";
        let long = TableObject::index("index_on_some_long_column_name", "(x)");
        let made = long.full_name(long_table).unwrap();
        assert!(made.chars().count() <= 63);
        assert_eq!(made, make_identifier(&format!("{long_table}_index_on_some_long_column_name")));
    }

    /// Python: `assert self.name, f"The table object is not named ({definition})"`.
    #[test]
    fn full_name_requires_a_name() {
        let unnamed = TableObject {
            name: String::new(),
            message: String::new(),
            module: String::new(),
            kind: TableObjectKind::Constraint { definition: "CHECK (x > 0)".into() },
        };
        let err = unnamed.full_name("res_partner").unwrap_err().to_string();
        assert!(err.contains("The table object is not named"), "{err}");
        assert!(err.contains("CHECK (x > 0)"), "{err}");
    }

    /// Python `__str__`: `('x'='CHECK (x > 0)', 'bad')`.
    #[test]
    fn display_matches_python_str() {
        let cons = TableObject::constraint("x", "CHECK (x > 0)", "bad");
        assert_eq!(cons.to_string(), "('x'='CHECK (x > 0)', 'bad')");
        let index = TableObject::index("x", "(x) WHERE active IS TRUE");
        assert_eq!(index.to_string(), "('x'='INDEX (x) WHERE active IS TRUE', '')");
    }

    /// Python table objects have no `__eq__` (identity); the port compares by
    /// value, which is what the schema machinery needs.
    #[test]
    fn equality_is_by_value() {
        let a = TableObject::constraint("x", "CHECK (x > 0)", "");
        let b = TableObject::constraint("x", "CHECK (x > 0)", "");
        let c = TableObject::constraint("x", "CHECK (y > 0)", "");
        let d = TableObject::unique_index("x", "(x)", "");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
    }

    /// The truthiness table of the Python condition
    /// `db_comment == definition or (not db_comment and db_definition)`.
    #[test]
    fn index_up_to_date_truthiness() {
        let db_def = Some("INDEX (x)");
        // the comment matches the declaration
        assert!(index_up_to_date("INDEX (x)", Some("whatever"), Some("INDEX (x)")));
        // an uncommented index exists (tweaked by support)
        assert!(index_up_to_date("INDEX (x)", db_def, None));
        assert!(index_up_to_date("INDEX (x)", db_def, Some("")));
        // a comment is present but different: not up to date
        assert!(!index_up_to_date("INDEX (x)", db_def, Some("other comment")));
        // no index at all
        assert!(!index_up_to_date("INDEX (x)", None, None));
        // an index with an empty definition cannot exist; still not up to date
        assert!(!index_up_to_date("INDEX (x)", Some(""), None));
    }
}
