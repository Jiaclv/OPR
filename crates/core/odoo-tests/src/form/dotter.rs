//! Port of `Dotter` (`odoo/tests/form.py:1052`): a simple wrapper for a dict
//! whose keys are accessed as readonly attributes.
//!
//! Python resolves `dotter.key` through `__getattr__`; Rust has no dynamic
//! attributes, so the read becomes an explicit
//! [`Dotter::get_attr`] (`key` → [`DotterValue`]), which is also what
//! `safe_eval` does when it evaluates `parent.some_field` on the plain
//! object the eval context carries.

use odoo::prelude::*;

use super::x2m::{UpdateDict, UpdateValue};

/// `Dotter`: readonly attribute access over an [`UpdateDict`].
#[derive(Clone, Debug, PartialEq)]
pub struct Dotter {
    /// `__values` (the double underscore makes it name-mangled and private in
    /// Python; a struct field is already that here).
    values: UpdateDict,
}

/// One `Dotter.__getattr__` result (form.py:1059): a nested dict is wrapped in
/// a `Dotter`, anything else is returned as is.
#[derive(Clone, Debug, PartialEq)]
pub enum DotterValue {
    /// A non-dict value (a scalar, or an x2many value object in Python).
    Value(UpdateValue),
    /// A nested dict, wrapped in a `Dotter`.
    Dict(Dotter),
}

impl Dotter {
    /// `Dotter(values)`.
    pub fn new(values: UpdateDict) -> Dotter {
        Dotter { values }
    }

    /// `__getattr__(self, key)` (form.py:1059): `self.__values[key]`, wrapped
    /// in a `Dotter` when it is a dict. A missing key raises, like Python's
    /// `KeyError`.
    pub fn get_attr(&self, key: &str) -> OdooResult<DotterValue> {
        match self.values.get_value(key)? {
            UpdateValue::Dict(dict) => Ok(DotterValue::Dict(Dotter::new(dict.clone()))),
            other => Ok(DotterValue::Value(other.clone())),
        }
    }

    /// The wrapped values (the name-mangled `__values`).
    pub fn values(&self) -> &UpdateDict {
        &self.values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nested_form_values() -> UpdateDict {
        let mut inner = UpdateDict::new();
        inner.insert("name", UpdateValue::Value(v!("widget")));
        inner.insert("qty", UpdateValue::Value(v!(5)));
        let mut values = UpdateDict::new();
        values.insert("id", UpdateValue::Value(v!(42)));
        values.insert("line", UpdateValue::Dict(inner));
        values
    }

    #[test]
    fn test_dotter_scalar_and_nested() {
        let dotter = Dotter::new(nested_form_values());
        // a scalar comes back as is
        match dotter.get_attr("id").unwrap() {
            DotterValue::Value(value) => assert_eq!(value.as_value(), Some(&v!(42))),
            DotterValue::Dict(_) => panic!("id should not be wrapped"),
        }
        // a nested dict comes back wrapped in a Dotter, and chains
        let line = match dotter.get_attr("line").unwrap() {
            DotterValue::Dict(line) => line,
            DotterValue::Value(_) => panic!("line should be wrapped"),
        };
        match line.get_attr("name").unwrap() {
            DotterValue::Value(value) => assert_eq!(value.as_value(), Some(&v!("widget"))),
            DotterValue::Dict(_) => panic!("name should not be wrapped"),
        }
        // the x2many values of a parent form come back unwrapped, like the
        // Python `isinstance(val, dict)` test leaves them
        let mut values = nested_form_values();
        values.insert("line_ids", UpdateValue::O2M(super::super::x2m::O2MValue::empty()));
        let dotter = Dotter::new(values);
        assert!(matches!(dotter.get_attr("line_ids").unwrap(), DotterValue::Value(_)));
    }

    #[test]
    fn test_dotter_missing_key() {
        let dotter = Dotter::new(nested_form_values());
        // `self.__values[key]` raises KeyError for an unknown attribute
        let err = dotter.get_attr("nope").unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
    }
}
