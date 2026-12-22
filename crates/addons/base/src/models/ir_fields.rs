//! Port of `odoo/addons/base/models/ir_fields.py` (unit base-ir-fields).
//!
//! `ir.fields.converter` is the abstract model the import machinery
//! (`models.py::load`, unit orm-access) uses to turn import values (mostly
//! strings) into the values `write()` accepts: `for_model` builds a
//! per-model converter from the per-field converters -- the
//! `_str_to_<fromtype>_to_<field.type>` methods, which either return
//! `(value, warnings)` or raise a `ValueError`.
//!
//! The Python file is split here by topic:
//!
//! | Python                           | Here                                  |
//! |----------------------------------|---------------------------------------|
//! | `REFERENCING_FIELDS`, ref helpers, `IrFieldsConverter` | this module     |
//! | `ImportWarning`, `ConversionNotFound`, `_format_import_error` | [`errors`] |
//! | `FakeField`, the `Field` arguments of the converters | [`field_ref`]     |
//! | the `_str_to_*` converters and their dispatch | [`converters`]          |
//! | `for_model`, `db_id_for`, translations, tz | [`records`]                |
//! | the registered methods           | [`methods`]                           |

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

// Explicit `#[path]` so the submodules resolve the same way both in the real
// crate (models.rs → src/models/ir_fields.rs) and in the unit scratch crate,
// which loads ir_fields.rs through `#[path = ".../ir_fields.rs"]`.
#[path = "ir_fields/converters.rs"]
pub mod converters;
#[path = "ir_fields/errors.rs"]
pub mod errors;
#[path = "ir_fields/field_ref.rs"]
pub mod field_ref;
#[path = "ir_fields/methods.rs"]
pub mod methods;
#[path = "ir_fields/records.rs"]
pub mod records;

pub use errors::{ConverterError, ConverterResult, ImportError};
pub use field_ref::{FakeField, FieldRef};

/// `REFERENCING_FIELDS = {None, 'id', '.id'}`: the keys of an import record
/// that reference an existing record instead of giving values. Python uses
/// the `None` key for the display-name reference (`_extract_records` builds
/// `{None: 'Mitchell Admin'}` for a many2one); the port represents it as the
/// empty string -- the only string key a `Value::Object` can hold.
pub const REFERENCING_FIELDS: &[&str] = &["", "id", ".id"];

/// `only_ref_fields(record)` (ir_fields.py:16): the referencing entries of
/// an import record.
pub fn only_ref_fields(record: &Object) -> Object {
    record
        .iter()
        .filter(|(key, _)| REFERENCING_FIELDS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `exclude_ref_fields(record)` (ir_fields.py:18): the value entries of an
/// import record.
pub fn exclude_ref_fields(record: &Object) -> Object {
    record
        .iter()
        .filter(|(key, _)| !REFERENCING_FIELDS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `IrFieldsConverter` (a `models.AbstractModel`): the import converters.
pub struct IrFieldsConverter;

impl ModelDef for IrFieldsConverter {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.fields.converter")            // _name
            .abstract_()                                  // models.AbstractModel
            .description("Fields Converter")              // _description
    }

    fn fields(&self) -> Vec<odoo_orm::fields::FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        methods::methods()
    }
}

/// The classes of this unit file, for `models::all()` (the order of the
/// Python file: `IrFieldsConverter` only).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrFieldsConverter)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `test_only_ref_fields` / `test_exclude_ref_fields`: the referencing
    /// keys are the empty string (Python's `None`), `id` and `.id`.
    #[test]
    fn test_ref_field_helpers() {
        let record = vals!({
            "": "Mitchell Admin",
            "id": "base.res_partner_2",
            ".id": "14",
            "name": "Mitchell",
        });

        let refs = only_ref_fields(&record);
        assert_eq!(refs.len(), 3);
        assert_eq!(refs.get("").and_then(Value::as_str), Some("Mitchell Admin"));
        assert_eq!(refs.get("id").and_then(Value::as_str), Some("base.res_partner_2"));
        assert_eq!(refs.get(".id").and_then(Value::as_str), Some("14"));
        assert_eq!(refs.get("name"), None);

        let values = exclude_ref_fields(&record);
        assert_eq!(values.len(), 1);
        assert_eq!(values.get("name").and_then(Value::as_str), Some("Mitchell"));

        // an empty record has neither
        let empty = only_ref_fields(&Object::new());
        assert!(empty.is_empty());
    }
}
