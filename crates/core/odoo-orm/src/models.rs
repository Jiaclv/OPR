//! Port of `odoo/orm/models.py` lines 363-520, 5358-5367 and 6577-6590 — the
//! `BaseModel` class attributes, `_valid_field_parameter`, `__init__`, and the
//! `Model` / `AbstractModel` distinction (unit: orm-records).
//!
//! Python's `BaseModel` is a class with metaclass-built attributes; the Rust
//! port keeps those products in data structures (see `docs/ORM_DESIGN.md`):
//!
//! | Python attribute | Rust location |
//! |---|---|
//! | `_name`, `_description`, `_table`, `_order`, `_rec_name`, `_inherit`, `_inherits`, `_parent_name`, `_parent_store`, `_abstract`, `_transient`, `_log_access`, `_auto`, `_sql_constraints` | [`ModelMeta`] and the [`ModelClass`] accessors |
//! | `_fields` | [`ModelClass::fields`] |
//! | the methods of `BaseModel` | the method chains of [`ModelClass::methods`], seeded by [`base_model_methods`] |
//! | `id`, `display_name` (the magic fields) | fields of the same names, declared by the registry composition |
//! | `_register` | dropped: registration is the `AddonDef` list (contract §10) |
//! | `_module`, `_custom` | dropped here; the registry keeps them per model |
//! | `_rec_names_search`, `_fold_name`, `_check_company_auto`, `_allow_sudo_commands`, `_translate`, `_depends`, `_clear_cache_*`, `_check_inherits_access`, `_explanation` | read where they are used, by the units porting those features (models_search, models_read_group, models_write, ...) |
//! | `__init__(env, ids, prefetch_ids)` | [`crate::records::Records::new`] — the port stores the ids only, and prefetching works on the recordset's own ids (see the status file for `with_prefetch`) |
//!
//! `models.Model` (regular database-persisted models) and
//! `models.AbstractModel` (shared super classes) are expressed as the
//! constructors [`model_meta`] and [`abstract_model_meta`], which set the
//! `_abstract` / `_auto` flags exactly like the Python classes do.

// The prelude is the shared vocabulary of every ported file; this module's
// non-test code happens not to need it, the tests do through `super::*`.
#[allow(unused_imports)]

use odoo::prelude::*;

use crate::fields::FieldDef;
use crate::method::Method;
use crate::model_class::ModelMeta;

/// `BaseModel._valid_field_parameter(field, name)` (models.py:521): whether the
/// given parameter name is valid for the field. The base model accepts only
/// `related_sudo`; the field subclasses accept their own constructor
/// parameters, which the port folds into
/// [`FieldDef::valid_field_parameter`] (fields.rs) — the check the registry
/// composition actually calls.
pub fn valid_field_parameter(field: &FieldDef, name: &str) -> bool {
    let _ = field;
    name == "related_sudo"
}

/// `models.Model` (models.py:6577): the meta of a regular database-persisted
/// model (`_abstract = False`, `_transient = False`, `_auto = True`).
pub fn model_meta(name: impl Into<String>) -> ModelMeta {
    ModelMeta::new(name)
}

/// `models.AbstractModel` (models.py:6574, an alias of `BaseModel`): the meta
/// of an abstract super class (`_abstract = True`, `_auto = False` — the
/// `BaseModel` default, no database table).
pub fn abstract_model_meta(name: impl Into<String>) -> ModelMeta {
    let mut meta = ModelMeta::new(name).abstract_();
    meta.auto = false;
    meta
}

/// The methods of `BaseModel` ported by its units (`models_recordset.rs`,
/// `models_recompute.rs`, `models_misc.rs`, then the parts of the second wave):
/// the registry prepends them to the method chain of every model, most-derived
/// first, so that an addon method calling `super()` reaches them (contract §5).
/// Every part exposes `base_methods()`; a part not ported yet returns none.
pub fn base_model_methods() -> Vec<Method> {
    let mut methods = Vec::new();
    methods.extend(crate::models_recordset::base_methods());
    methods.extend(crate::models_recompute::base_methods());
    methods.extend(crate::models_misc::base_methods());
    methods.extend(crate::models_write::base_methods());
    methods.extend(crate::models_create::base_methods());
    methods.extend(crate::models_copy::base_methods());
    methods.extend(crate::models_schema::base_methods());
    methods.extend(crate::models_read::base_methods());
    methods.extend(crate::models_defaults::base_methods());
    methods.extend(crate::models_display_name::base_methods());
    methods.extend(crate::models_translations::base_methods());
    methods.extend(crate::models_fields_access::base_methods());
    methods.extend(crate::models_search::base_methods());
    methods.extend(crate::models_read_group::base_methods());
    methods.extend(crate::models_company::base_methods());
    methods.extend(crate::models_access::base_methods());
    methods.extend(crate::models_onchange::base_methods());
    methods.extend(crate::models_import_export::base_methods());
    methods
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_class::ModelClass;

    #[test]
    fn test_valid_field_parameter() {
        // the base model accepts only related_sudo
        let field = FieldDef::char("name");
        assert!(valid_field_parameter(&field, "related_sudo"));
        for name in ["string", "compute", "store", "digits", "comodel_name", "nonsense"] {
            assert!(!valid_field_parameter(&field, name), "{name}");
        }
        // the effective check folds the per-type parameters in
        assert!(FieldDef::float("rate").valid_field_parameter("digits"));
        assert!(FieldDef::many2one("p", "res.partner").valid_field_parameter("comodel_name"));
        assert!(FieldDef::char("name").valid_field_parameter("related_sudo"));
        assert!(!FieldDef::char("name").valid_field_parameter("digits"));
    }

    #[test]
    fn test_model_and_abstract_model_meta() {
        // models.Model: abstract=false, auto=true, transient=false
        let meta = model_meta("res.partner");
        assert_eq!(meta.name.as_deref(), Some("res.partner"));
        assert!(!meta.abstract_ && !meta.transient && meta.auto && meta.log_access);
        // models.AbstractModel: abstract=true, auto=false (the BaseModel default)
        let meta = abstract_model_meta("mail.thread");
        assert!(meta.abstract_);
        assert!(!meta.auto && !meta.transient);
        // the metas build classes the recordset machinery understands
        let class = ModelClass::new("x", abstract_model_meta("x"));
        assert!(class.is_abstract());
        let class = ModelClass::new("x", model_meta("x"));
        assert!(!class.is_abstract());
    }

    #[test]
    fn test_base_model_methods_listed() {
        // the base methods are registered by name, once each
        let methods = base_model_methods();
        let names: Vec<_> = methods.iter().map(|m| m.name).collect();
        assert!(names.contains(&"mapped"));
        assert!(names.contains(&"sorted"));
        assert!(names.contains(&"flush_model"));
        assert!(names.contains(&"_recompute_field"));
        assert!(names.contains(&"modified"));
        assert!(names.contains(&"action_archive"));
        assert!(names.contains(&"_validate_fields"));
        assert!(names.contains(&"new"));
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(names.len(), sorted.len(), "duplicate base method: {names:?}");
    }
}
