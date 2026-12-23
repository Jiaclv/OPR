//! Port of `odoo/addons/mail/tools/parser.py` (unit mail-tls-parser).
//!
//! `parse_res_ids`: the `res_ids` of the mail wizards — a list/tuple of ids,
//! or the string form the web client posts (`"[1, 2]"`).
//!
//! Mappings: `ast.literal_eval` → `odoo_tools::cloc::py_literal_eval` (the
//! same patched-literal parser the port already uses for manifests); the
//! `env._(...)` of the error message stays an English `format!` per the
//! porting guide, so `env` is carried in the signature but unused;
//! `is_list_of(res_ids, int)` (odoo/tools/misc.py) is inlined below — Python
//! `bool` is an `int` subclass, so a `Value::Bool` element passes it too.

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_tools::cloc::{py_literal_eval, PyLiteral};

/// `is_list_of(res_ids, int)`: the value is a list / tuple whose every
/// element is an int (`bool` included, being an `int` subclass in Python).
fn is_list_of_int(res_ids: &Value) -> bool {
    match res_ids {
        Value::Array(items) | Value::Tuple(items) => {
            items.iter().all(|item| matches!(item, Value::Int(_) | Value::Bool(_)))
        }
        _ => false,
    }
}

/// A parsed Python literal → its `Value`, for the literal-eval'd `res_ids`.
fn literal_to_value(literal: &PyLiteral) -> Value {
    match literal {
        PyLiteral::Str(s) => Value::from(s.clone()),
        PyLiteral::Bytes(bytes) => Value::binary(bytes.clone()),
        PyLiteral::Int(i) => Value::from(*i),
        PyLiteral::Float(f) => Value::from(*f),
        PyLiteral::Bool(b) => Value::from(*b),
        PyLiteral::None => null,
        PyLiteral::List(items) | PyLiteral::Set(items) => Value::from_vec(
            items.iter().map(literal_to_value),
        ),
        PyLiteral::Tuple(items) => Value::Tuple(items.iter().map(literal_to_value).collect()),
        PyLiteral::Dict(pairs) => {
            let mut object = Object::new();
            for (key, value) in pairs {
                // Python dict keys can be any literal; an object only carries
                // string keys, the others are skipped.
                if let PyLiteral::Str(key) = key {
                    object.insert(key.clone(), literal_to_value(value));
                }
            }
            Value::Object(object)
        }
    }
}

/// `parse_res_ids(res_ids, env)`: Returns the already valid list/tuple of int
/// or returns the literal eval of the string as a list/tuple of int. Void
/// strings / missing values are evaluated as an empty list.
///
/// :param str|tuple|list res_ids: a list of ids, tuple or list;
///
/// :raise: ValidationError if the provided res_ids is an incorrect type or
///   invalid format;
///
/// :return list: list of ids
///
/// (`env` is only used for the translated error message of the Python; the
/// port keeps the English message, per the porting guide.)
pub fn parse_res_ids(res_ids: Value, _env: &Environment) -> OdooResult<Value> {
    if is_list_of_int(&res_ids) || !res_ids.is_truthy() {
        return Ok(res_ids);
    }
    let res_ids_str = res_ids.to_string();
    let res_ids_type = res_ids.type_name();
    let error_msg = format!("Invalid res_ids {res_ids_str} (type {res_ids_type})");
    // `ast.literal_eval(res_ids)` — only a string can be evaluated, anything
    // else raises like the Python `TypeError` the except catches
    let literal = match res_ids.as_str().map(py_literal_eval) {
        Some(Ok(literal)) => literal,
        _ => return Err(OdooError::validation(error_msg)),
    };
    let res_ids = literal_to_value(&literal);
    if !is_list_of_int(&res_ids) {
        return Err(OdooError::validation(error_msg));
    }
    Ok(res_ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::registry::Registry;

    fn test_env() -> Environment {
        Environment::detached(std::sync::Arc::new(Registry::init("test_db", Vec::new())))
    }

    /// A list/tuple of ids (or any falsy value) passes through unchanged.
    #[test]
    fn passthrough_values() {
        let env = test_env();
        assert_eq!(
            parse_res_ids(v!([1, 2, 3]), &env).unwrap(),
            v!([1, 2, 3]),
        );
        assert_eq!(parse_res_ids(Value::from((1, 2)), &env).unwrap(), Value::from((1, 2)));
        // falsy values are returned as they are (`not res_ids` short-circuits)
        assert!(parse_res_ids(null, &env).unwrap().is_null());
        assert_eq!(parse_res_ids(v!([]), &env).unwrap(), v!([]));
        assert_eq!(parse_res_ids(Value::Tuple(Vec::new()), &env).unwrap(), Value::Tuple(Vec::new()));
        assert_eq!(parse_res_ids(Value::from(""), &env).unwrap(), Value::from(""));
        // Python `bool` is an `int` subclass, `is_list_of(res_ids, int)` passes
        assert_eq!(parse_res_ids(v!([true]), &env).unwrap(), v!([true]));
    }

    /// The string forms are literal-eval'd into their ids.
    #[test]
    fn string_literals() {
        let env = test_env();
        assert_eq!(parse_res_ids(Value::from("[1, 2]"), &env).unwrap(), v!([1, 2]));
        assert_eq!(parse_res_ids(Value::from("[3]"), &env).unwrap(), v!([3]));
        assert_eq!(
            parse_res_ids(Value::from("(1, 2)"), &env).unwrap(),
            Value::from((1, 2)),
        );
        assert_eq!(parse_res_ids(Value::from("[]"), &env).unwrap(), v!([]));
        assert_eq!(parse_res_ids(Value::from("  [1, 2]  "), &env).unwrap(), v!([1, 2]));
    }

    /// Wrong types and formats raise the ValidationError of the Python.
    #[test]
    fn validation_errors() {
        let env = test_env();
        let error = parse_res_ids(Value::from("[1, 'a']"), &env).unwrap_err();
        assert_eq!(error.to_string(), "Invalid res_ids [1, 'a'] (type str)");

        let error = parse_res_ids(Value::from("'abc'"), &env).unwrap_err();
        assert_eq!(error.to_string(), "Invalid res_ids 'abc' (type str)");

        // an int is truthy and not a list of int; literal_eval raises on it
        let error = parse_res_ids(Value::from(5), &env).unwrap_err();
        assert_eq!(error.to_string(), "Invalid res_ids 5 (type int)");

        let error = parse_res_ids(Value::from("[1,"), &env).unwrap_err();
        assert_eq!(error.to_string(), "Invalid res_ids [1, (type str)");

        // a literal-eval'd value of another shape
        let error = parse_res_ids(Value::from("{'a': 1}"), &env).unwrap_err();
        assert_eq!(error.to_string(), "Invalid res_ids {'a': 1} (type str)");
    }
}
