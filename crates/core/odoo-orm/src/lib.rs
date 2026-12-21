//! Port of the `odoo.orm` package: domains, fields, records, environments,
//! registry, models. The contract between all of it and every model is
//! `docs/ORM_DESIGN.md`; the calling convention is in `method`.

pub mod addon;
pub mod cache;
pub mod commands;
pub mod decorators;
pub mod domains;
pub mod environments;
pub mod fields;
pub mod fields_binary;
pub mod fields_misc;
pub mod fields_numeric;
pub mod fields_properties;
pub mod fields_reference;
pub mod fields_relational;
pub mod fields_selection;
pub mod fields_temporal;
pub mod fields_textual;
pub mod identifiers;
pub mod method;
pub mod model_class;
pub mod model_classes;
pub mod models;
pub mod models_access;
pub mod models_cached;
pub mod models_company;
pub mod models_copy;
pub mod models_create;
pub mod models_defaults;
pub mod models_display_name;
pub mod models_fields_access;
pub mod models_import_export;
pub mod models_misc;
pub mod models_onchange;
pub mod models_read;
pub mod models_read_group;
pub mod models_recompute;
pub mod models_recordset;
pub mod models_schema;
pub mod models_search;
pub mod models_transient;
pub mod models_translations;
pub mod models_write;
pub mod query;
pub mod records;
pub mod registry;
pub mod registry_init;
pub mod registry_setup;
pub mod table_objects;
pub mod types;
pub mod utils;

/// Everything a port of a model usually imports.
pub mod prelude {
    pub use odoo::prelude::*;
}