//! The exception objects of the import machinery of `ir_fields.py`:
//! `ImportWarning`, `ConversionNotFound` and `_format_import_error` (plus the
//! `error_msg % error_params` formatting they rely on).
//!
//! Python passes live exception objects around: the converters return lists
//! of `ImportWarning` / `ValueError` instances, and `raise` the latter. The
//! port has no exception objects (`AGENTS.md` rule 5), so an instance is kept
//! as data -- [`ImportError`] carries the exception class name and Python's
//! `exception.args` tuple, which is everything the consumers read
//! (`exception.args[0]` for the message, `args[1]` for the info dict,
//! `isinstance(e, Warning)` for the kind).

use std::fmt;

use odoo::prelude::*;

/// One exception instance of the import machinery (`ImportWarning`, or the
/// `ValueError`s `_format_import_error` builds, `ConversionNotFound`, ...).
#[derive(Clone, Debug, PartialEq)]
pub struct ImportError {
    /// `type(exception)` -- the Python exception class name.
    pub type_name: String,
    /// Python `exception.args` (`args[0]` the message, `args[1]` the optional
    /// info dict).
    pub args: Vec<Value>,
}

impl ImportError {
    /// `error_type(*args)`: an exception instance of the given class.
    pub fn new(type_name: impl Into<String>, args: Vec<Value>) -> ImportError {
        ImportError { type_name: type_name.into(), args }
    }

    /// `ImportWarning(message)` -- `ImportWarning` of the Python file (which
    /// shadows the stdlib one), appended to the warnings lists of the
    /// converters.
    pub fn import_warning(message: impl Into<String>) -> ImportError {
        ImportError { type_name: "ImportWarning".to_string(), args: vec![Value::from(message.into())] }
    }

    /// `ConversionNotFound(message)` -- `ConversionNotFound(ValueError)` of the
    /// Python file; raised when a conversion found no matching value.
    pub fn conversion_not_found(message: impl Into<String>) -> ImportError {
        ImportError { type_name: "ConversionNotFound".to_string(), args: vec![Value::from(message.into())] }
    }

    /// `ValueError(message)` -- the plain `ValueError`s of the Python file
    /// (e.g. the raises of `_referencing_subfield`).
    pub fn value_error(message: impl Into<String>) -> ImportError {
        ImportError { type_name: "ValueError".to_string(), args: vec![Value::from(message.into())] }
    }

    /// `isinstance(exception, Warning)` -- the tests of `_str_to_one2many`'s
    /// log and of `_convert_records`' log.
    pub fn is_warning(&self) -> bool {
        self.type_name == "ImportWarning"
    }

    /// Whether the exception is a `ValueError` -- the catch of `for_model`'s
    /// converter call. `ConversionNotFound` is a `ValueError` subclass in
    /// Python, so it is caught too.
    pub fn is_value_error(&self) -> bool {
        self.type_name == "ValueError" || self.type_name == "ConversionNotFound"
    }

    /// `exception.args[0]` -- the user-visible message.
    pub fn message(&self) -> Value {
        self.args.first().cloned().unwrap_or(Value::Null)
    }

    /// The exception as a dynamic value, for the method-call boundary:
    /// `[type_name, args...]`.
    pub fn to_value(&self) -> Value {
        let mut items = vec![Value::Str(self.type_name.clone())];
        items.extend(self.args.iter().cloned());
        Value::Array(items)
    }

    /// `str(exception)` -- the message (`args[0]`), as the import UI and
    /// `_convert_records`' log display it.
    pub fn display_message(&self) -> String {
        match self.args.first() {
            Some(value) => value.to_string(),
            None => String::new(),
        }
    }
}

impl fmt::Display for ImportError {
    /// `f"{type(exception).__name__}: {exception.args[0]}"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.type_name, self.display_message())
    }
}

/// The failure of a converter call. Python's converters either raise a
/// `ValueError` (which `for_model` catches and logs) or let an error from
/// below propagate (which aborts the import); the port keeps the distinction:
///
/// - [`ConverterError::Exception`] is a raised Python exception instance,
///   catchable by `for_model` when `is_value_error()`;
/// - [`ConverterError::Odoo`] is an error from below (`?` on any
///   `OdooResult` of the ORM or of the cursor converts into it).
#[derive(Debug, Clone)]
pub enum ConverterError {
    /// A raised Python exception (`ImportError` instance).
    Exception(ImportError),
    /// An error from below (the database, the ORM), propagated.
    Odoo(OdooError),
}

impl From<OdooError> for ConverterError {
    fn from(error: OdooError) -> ConverterError {
        ConverterError::Odoo(error)
    }
}

impl ConverterError {
    /// The error of the dynamic-call boundary (the registered methods): the
    /// raised exceptions become internal errors carrying their message, like
    /// Python's propagation out of `raise` (the RPC layer has no exception
    /// objects; the info dict of `exception.args[1]` is dropped there, see
    /// the status file).
    pub fn into_odoo_error(self) -> OdooError {
        match self {
            ConverterError::Exception(exception) => OdooError::internal(exception.display_message()),
            ConverterError::Odoo(error) => error,
        }
    }
}

impl fmt::Display for ConverterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConverterError::Exception(exception) => write!(f, "{exception}"),
            ConverterError::Odoo(error) => write!(f, "{error}"),
        }
    }
}

/// The `(value, warnings)` result of a converter: the converted value plus
/// the warnings collected, or the exception the converter raised.
pub type ConverterResult = Result<(Value, Vec<ImportError>), ConverterError>;

/// `_format_import_error(error_type, error_msg, error_params=(),
/// error_args=None)` (ir_fields.py:48): build the exception instance. The
/// error params are sanitized for later formatting by the import system
/// (every `'%'` of a string parameter is doubled), then the message is
/// formatted like Python's `error_msg % error_params`.
pub fn format_import_error(
    error_type: &str,
    error_msg: &str,
    error_params: &Value,
    error_args: Option<Value>,
) -> OdooResult<ImportError> {
    // sanitize error params for later formatting by the import system
    let sanitize = |value: Value| match value {
        Value::Str(s) => Value::Str(s.replace('%', "%%")),
        other => other,
    };
    let sanitized = match error_params {
        Value::Str(_) => sanitize(error_params.clone()),
        Value::Object(object) => {
            Value::Object(object.iter().map(|(k, v)| (k.clone(), sanitize(v.clone()))).collect())
        }
        Value::Tuple(items) => Value::Tuple(items.iter().map(|v| sanitize(v.clone())).collect()),
        other => other.clone(),
    };
    let formatted = percent_format(error_msg, &sanitized)?;
    Ok(ImportError::new(error_type, vec![Value::Str(formatted), error_args.unwrap_or(Value::Null)]))
}

/// Python `error_msg % error_params` for the shapes this file uses: a dict
/// (the `%(key)s` templates), or a tuple / a single value (the `%s`/`%r`
/// templates). `%%` becomes a literal `%`.
pub fn percent_format(msg: &str, params: &Value) -> OdooResult<String> {
    let chars: Vec<char> = msg.chars().collect();
    let mut out = String::with_capacity(msg.len());
    match params {
        Value::Object(mapping) => {
            let mut i = 0usize;
            while i < chars.len() {
                if chars[i] != '%' {
                    out.push(chars[i]);
                    i += 1;
                    continue;
                }
                match chars.get(i + 1) {
                    Some('%') => {
                        out.push('%');
                        i += 2;
                    }
                    Some('(') => {
                        let close = chars[i + 2..]
                            .iter()
                            .position(|&c| c == ')')
                            .ok_or_else(|| OdooError::internal("incomplete format key"))?;
                        let key: String = chars[i + 2..i + 2 + close].iter().collect();
                        let conversion = chars.get(i + 2 + close + 1).copied().unwrap_or('\0');
                        if conversion != 's' {
                            return Err(OdooError::internal(format!(
                                "unsupported format character '{conversion}' for %({key})s"
                            )));
                        }
                        let value = mapping
                            .get(&key)
                            .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))?;
                        out.push_str(&value.to_string());
                        i += close + 4; // `%`, `(`, the key, `)` and `s`
                    }
                    _ => {
                        return Err(OdooError::internal(
                            "format requires a mapping for '%(key)s' templates",
                        ))
                    }
                }
            }
        }
        Value::Tuple(items) => percent_format_positional(&chars, items, &mut out)?,
        other => percent_format_positional(&chars, std::slice::from_ref(other), &mut out)?,
    }
    Ok(out)
}

/// The positional `%`-formatting of [`percent_format`].
fn percent_format_positional(chars: &[char], params: &[Value], out: &mut String) -> OdooResult<()> {
    let mut next = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        match chars.get(i + 1) {
            Some('%') => {
                out.push('%');
                i += 2;
            }
            Some('(') => {
                return Err(OdooError::internal(
                    "format requires a mapping for '%(key)s' templates",
                ));
            }
            Some(conversion @ ('s' | 'r')) => {
                let value = params.get(next).ok_or_else(|| {
                    OdooError::internal("not enough arguments for format string")
                })?;
                let formatted = match conversion {
                    's' => value.to_string(),
                    _ => value.py_repr(),
                };
                out.push_str(&formatted);
                next += 1;
                i += 2;
            }
            Some(conversion) => {
                return Err(OdooError::internal(format!(
                    "unsupported format character '{conversion}'"
                )))
            }
            None => return Err(OdooError::internal("incomplete format")),
        }
    }
    if next < params.len() {
        return Err(OdooError::internal(
            "not all arguments converted during string formatting",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `test_format_import_error_positional`: `'...%s...' % value` keeps the
    /// `%(field)s` template of the message (it stays for the import system).
    #[test]
    fn test_format_import_error_positional() {
        let error = format_import_error(
            "ValueError",
            "'%s' does not seem to be an integer for field '%%(field)s'",
            &Value::from("abc"),
            None,
        )
        .unwrap();
        assert_eq!(error.type_name, "ValueError");
        assert_eq!(
            error.display_message(),
            "'abc' does not seem to be an integer for field '%(field)s'"
        );
        assert_eq!(error.args[1], Value::Null);
    }

    /// `test_format_import_error_named`: the dict parameters are substituted,
    /// `%%(field)s` becomes `%(field)s`.
    #[test]
    fn test_format_import_error_named() {
        let error = format_import_error(
            "ValueError",
            "'%(value)s' does not seem to be a valid properties definition for field '%%(field)s': %(error)s",
            &v!({"value": "xyz", "error": "boom"}),
            None,
        )
        .unwrap();
        assert_eq!(
            error.display_message(),
            "'xyz' does not seem to be a valid properties definition for field '%(field)s': boom"
        );
    }

    /// `test_format_import_error_sanitizes_strings`: string parameters get
    /// their `%` doubled (the import system formats the message again).
    #[test]
    fn test_format_import_error_sanitizes_string_params() {
        let error = format_import_error(
            "ValueError",
            "'%s' does not seem to be an integer for field '%%(field)s'",
            &Value::from("50%"),
            None,
        )
        .unwrap();
        assert_eq!(error.display_message(), "'50%%' does not seem to be an integer for field '%(field)s'");
        // dict parameters are sanitized too
        let error = format_import_error(
            "ValueError",
            "'%(value)s' does not seem to be a valid JSON for field '%%(field)s'",
            &v!({"value": "a%b"}),
            None,
        )
        .unwrap();
        assert_eq!(error.display_message(), "'a%%b' does not seem to be a valid JSON for field '%(field)s'");
    }

    /// `test_format_import_error_args`: the second exception argument is the
    /// `error_args` mapping (or `None`).
    #[test]
    fn test_format_import_error_error_args() {
        let error = format_import_error(
            "ValueError",
            "Unknown value '%s' for boolean field '%%(field)s'",
            &Value::from("maybe"),
            Some(v!({"moreinfo": "Use '1' for yes and '0' for no"})),
        )
        .unwrap();
        assert_eq!(error.args[1].get("moreinfo").and_then(Value::as_str), Some("Use '1' for yes and '0' for no"));
        // the exception instances convert to `[type_name, args...]`
        assert_eq!(error.to_value().as_slice().map(|items| items.len()), Some(3));
        let wire = error.to_value();
        assert_eq!(wire.as_slice().and_then(|items| items.first()).and_then(Value::as_str), Some("ValueError"));
    }

    /// `test_percent_format_percent_r`: the `%r` conversion is Python's
    /// `repr()` (used by `_xmlid_to_record_id`'s message).
    #[test]
    fn test_percent_format_repr() {
        // Python: `MSG % (xmlid, model._name, res_model)` -- a tuple of
        // positional parameters
        let formatted = percent_format(
            "Invalid external ID %s: expected model %r, found %r",
            &Value::Tuple(vec![Value::from("x.y"), Value::from("res.partner"), Value::from("res.users")]),
        )
        .unwrap();
        assert_eq!(formatted, "Invalid external ID x.y: expected model 'res.partner', found 'res.users'");
    }

    /// The exception constructors and their kind tests.
    #[test]
    fn test_import_error_kinds() {
        let warning = ImportError::import_warning("Found multiple matches");
        assert!(warning.is_warning());
        assert!(!warning.is_value_error());
        assert_eq!(warning.args.len(), 1);
        let value_error = ImportError::value_error("Ambiguous specification");
        assert!(!value_error.is_warning());
        assert!(value_error.is_value_error());
        let not_found = ImportError::conversion_not_found("nope");
        assert!(not_found.is_value_error());
        assert_eq!(not_found.type_name, "ConversionNotFound");
    }
}
