//! The `field` parameter of the converters of `ir_fields.py`: Python passes
//! live `Field` objects (`model._fields[name]`) or a `FakeField` named tuple;
//! the port carries the attributes the converters actually read -- `name`,
//! `type`, `model_name`, `comodel_name`, `selection` being callable, and the
//! `FieldDef` for the ORM-level conversions (`convert_to_cache`,
//! `_description_selection`).

use odoo::prelude::*;

use odoo_orm::fields::{FieldArgs, FieldDef, SelectionSpec};
use odoo_orm::records::Records;

/// `FakeField(comodel_name=..., name=...)` (ir_fields.py:30): a named tuple
/// standing in for a `Field` when `_str_to_properties` resolves the records
/// of a `many2one` / `many2many` property (only `name` and `comodel_name`
/// are read, through `db_id_for`).
#[derive(Clone, Debug, PartialEq)]
pub struct FakeField {
    /// The comodel of the property.
    pub comodel_name: String,
    /// The label of the property (`property_dict['string']`).
    pub name: String,
}

impl FakeField {
    /// `FakeField(comodel_name=..., name=...)`.
    pub fn new(comodel_name: impl Into<String>, name: impl Into<String>) -> FakeField {
        FakeField { comodel_name: comodel_name.into(), name: name.into() }
    }
}

/// The `field` argument of a converter call.
#[derive(Clone)]
pub enum FieldRef {
    /// A field of the target model (`model._fields[name]`).
    Def(FieldDef),
    /// A `FakeField` built by `_str_to_properties` (not a field of the
    /// model: it has no `type`, `model_name` or `FieldDef`).
    Fake(FakeField),
}

impl FieldRef {
    /// A real field (`model._fields[name]`).
    pub fn def(field: FieldDef) -> FieldRef {
        FieldRef::Def(field)
    }

    /// Resolve the `field` argument of a registered converter method: a
    /// field name (resolved on ``model``'s composed class), or a
    /// `{comodel_name, name}` dict (the `FakeField` shape).
    pub fn from_value(value: &Value, model: &Records) -> OdooResult<FieldRef> {
        match value {
            Value::Str(name) => Ok(FieldRef::Def(model.class().get_field(name)?.clone())),
            Value::Object(object) if object.contains_key("comodel_name") => {
                Ok(FieldRef::Fake(FakeField::new(object.string("comodel_name")?, object.string("name")?)))
            }
            other => Err(OdooError::internal(format!(
                "expected a field name or a {{comodel_name, name}} dict, got {}",
                other.py_repr()
            ))),
        }
    }

    /// `field.name`.
    pub fn name(&self) -> &str {
        match self {
            FieldRef::Def(field) => &field.name,
            FieldRef::Fake(fake) => &fake.name,
        }
    }

    /// `field.model_name` -- a `FakeField` has none (Python: `AttributeError`,
    /// as `db_id_for` is the only user of fake fields).
    pub fn model_name(&self) -> OdooResult<&str> {
        match self {
            FieldRef::Def(field) => Ok(&field.model_name),
            FieldRef::Fake(_) => Err(OdooError::internal(
                "FakeField has no attribute 'model_name'",
            )),
        }
    }

    /// `field.comodel_name`, `None` for a non-relational field.
    pub fn comodel_name(&self) -> Option<&str> {
        match self {
            FieldRef::Def(field) => field.comodel(),
            FieldRef::Fake(fake) => Some(&fake.comodel_name),
        }
    }

    /// `field.type` -- the Python type string the dispatch of `to_field`
    /// looks up (`_str_to_<fromtype>_to_<type>`). A `FakeField` has none
    /// (it never goes through the dispatch).
    pub fn type_name(&self) -> Option<&'static str> {
        match self {
            FieldRef::Def(field) => Some(field.ty.python_name()),
            FieldRef::Fake(_) => None,
        }
    }

    /// The `FieldDef` of a real field, for the ORM-level conversions
    /// (`convert_to_cache`, `_description_selection`); a `FakeField` has
    /// none (Python: `AttributeError`).
    pub fn field_def(&self) -> OdooResult<&FieldDef> {
        match self {
            FieldRef::Def(field) => Ok(field),
            FieldRef::Fake(_) => Err(OdooError::internal(
                "FakeField has no field definition (it is not a field of the model)",
            )),
        }
    }

    /// `callable(field.selection)`: whether the selection is computed by a
    /// method (`SelectionSpec::Method`) rather than a static list -- the
    /// branch `_str_to_selection` takes to gather the labels.
    pub fn selection_is_callable(&self) -> bool {
        matches!(
            self.field_def().map(|field| &field.args),
            Ok(FieldArgs::Selection { selection: Some(SelectionSpec::Method(_)), .. })
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::fields::FieldDef;
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// A registry with a `res.partner`-like class, for `FieldRef::from_value`.
    fn partner_class() -> Arc<odoo_orm::model_class::ModelClass> {
        let mut class = odoo_orm::model_class::ModelClass::new(
            "res.partner",
            odoo_orm::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("name".into(), FieldDef::char("name"));
        class.fields.insert(
            "state".into(),
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![("draft".into(), "Draft".into())]),
            ),
        );
        class.fields.insert("parent_id".into(), FieldDef::many2one("parent_id", "res.partner"));
        Arc::new(class)
    }

    fn partner_records() -> Records {
        let mut registry = Registry::init("test_ir_fields_field_ref", Vec::new());
        registry.set_model("res.partner", partner_class());
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let class = env.registry().get_model("res.partner").unwrap();
        Records::new(env, class, ())
    }

    /// A field name resolves on the model's class; a `{comodel_name, name}`
    /// dict becomes a `FakeField`.
    #[test]
    fn test_field_ref_from_value() {
        let recs = partner_records();

        let field = FieldRef::from_value(&v!("name"), &recs).unwrap();
        assert_eq!(field.name(), "name");
        assert_eq!(field.type_name(), Some("char"));
        assert!(field.model_name().is_ok());
        assert!(field.comodel_name().is_none());

        let field = FieldRef::from_value(&v!("parent_id"), &recs).unwrap();
        assert_eq!(field.comodel_name(), Some("res.partner"));
        assert_eq!(field.type_name(), Some("many2one"));
        // the selection of a char field is not callable
        assert!(!field.selection_is_callable());

        let fake = FieldRef::from_value(&v!({"comodel_name": "res.country", "name": "Country"}), &recs).unwrap();
        assert_eq!(fake.name(), "Country");
        assert_eq!(fake.comodel_name(), Some("res.country"));
        assert_eq!(fake.type_name(), None);
        assert!(fake.model_name().is_err());

        // anything else is refused
        assert!(FieldRef::from_value(&v!(42), &recs).is_err());
    }

    /// `selection_is_callable` mirrors `callable(field.selection)`.
    #[test]
    fn test_selection_is_callable() {
        let recs = partner_records();
        let static_field = FieldRef::from_value(&v!("state"), &recs).unwrap();
        assert!(!static_field.selection_is_callable());
        let fake = FieldRef::Fake(FakeField::new("res.country", "Country"));
        assert!(!fake.selection_is_callable());
    }
}
