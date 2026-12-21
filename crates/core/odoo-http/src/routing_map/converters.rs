//! The path converters of the routing rules (submodule of `routing_map.rs`).
//!
//! The Python routing map is a werkzeug `Map`; its `Rule`s embed converter
//! classes (`<int:id>`, `<string:name>`, `<path:rest>`, ...). werkzeug has no
//! Rust equivalent, so this module ports the converter classes of
//! `werkzeug/routing/converters.py` (the ones the `Map` knows by default) as
//! data: a regex fragment and the `to_python` conversion of the matched text.
//! The converters of the `base` addon (`ir.http._get_converters`, the
//! `model` / `models` converters and the signed `int`) are built by
//! [`base_converters`].

use std::sync::Arc;

use indexmap::IndexMap;

use odoo::prelude::*;

/// One path converter (the werkzeug `BaseConverter` and its subclasses): how a
/// `<name:variable>` placeholder of a rule matches and converts.
///
/// Python instantiates a converter per rule, with the positional and keyword
/// arguments written in the rule (`<int(min=1):n>`, `<any(home,about):page>`).
/// The port clones the converter of the map and stores the arguments on the
/// clone; [`Converter::for_rule`] recomputes what depends on them.
#[derive(Clone)]
pub struct Converter {
    /// The converter name (`'int'`, `'path'`, ...).
    pub name: String,
    /// The regex fragment the converter matches (`Converter.regex`).
    pub regex: String,
    /// The positional arguments of the converter (`['Partner']` for
    /// `<model(Partner):partner>`).
    pub args: Vec<String>,
    /// The keyword arguments of the converter (`min`, `max`, `signed`,
    /// `fixed_digits`), as written in the rule.
    pub kwargs: IndexMap<String, String>,
    /// `to_python(value)`: convert the matched text to the value bound in the
    /// route arguments. The Python converters may raise `ValueError`; the port
    /// returns an error for the matcher to report.
    pub to_python: Arc<dyn Fn(&str, &Converter) -> OdooResult<Value> + Send + Sync>,
}

impl std::fmt::Debug for Converter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Converter")
            .field("name", &self.name)
            .field("regex", &self.regex)
            .field("args", &self.args)
            .field("kwargs", &self.kwargs)
            .finish_non_exhaustive()
    }
}

impl Converter {
    /// `BaseConverter(map)`: a converter matching any text without a slash
    /// (`regex = r"[^/]+"`).
    pub fn base(name: &str) -> Converter {
        Converter {
            name: name.to_string(),
            regex: r"[^/]+".to_string(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            to_python: Arc::new(|value, _| Ok(Value::from(value))),
        }
    }

    /// Instantiate the converter for one rule, applying the arguments written
    /// in the rule (the `__init__` of the werkzeug converters): the positional
    /// arguments and the `min` / `max` / `signed` / `fixed_digits` keywords of
    /// the numeric converters, and the pattern of `any(...)`.
    pub fn for_rule(&self, args: Vec<String>, kwargs: IndexMap<String, String>) -> Converter {
        let mut converter = self.clone();
        converter.args = args;
        converter.kwargs = kwargs;
        match converter.name.as_str() {
            // AnyConverter: the regex is the alternation of the arguments
            // (`def __init__(self, map, *items): regex = f"(?:{'|'.join([re.escape(x) for x in items])})"`).
            "any" => {
                let escaped: Vec<String> = converter.args.iter().map(|item| regex::escape(item)).collect();
                converter.regex = format!("(?:{})", escaped.join("|"));
            }
            // NumberConverter / IntegerConverter / FloatConverter.
            "int" | "float" => {
                let signed = converter
                    .kwargs
                    .get("signed")
                    .is_some_and(|value| value == "True" || value == "true" || value == "1");
                let fixed_digits = converter
                    .kwargs
                    .get("fixed_digits")
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0);
                let digits = if converter.name == "float" {
                    if fixed_digits > 0 {
                        format!(r"\d+\.\d{{{fixed_digits}}}")
                    } else {
                        r"\d+\.\d+".to_string()
                    }
                } else if fixed_digits > 0 {
                    r"\d+".to_string() + &format!("{{{fixed_digits}}}")
                } else {
                    r"\d+".to_string()
                };
                converter.regex = if signed { format!("-?{digits}") } else { digits };
            }
            _ => {}
        }
        converter
    }

    /// `NumberConverter.to_python(value)`: the int/float conversion with the
    /// `fixed_digits` / `min` / `max` checks (`ValueError` in Python).
    fn number_to_python(&self, value: &str) -> OdooResult<Value> {
        let fixed_digits = self
            .kwargs
            .get("fixed_digits")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        if fixed_digits > 0 && value.chars().count() != fixed_digits {
            return Err(OdooError::internal(format!(
                "The value '{}' must have exactly {fixed_digits} digits",
                value
            )));
        }
        let min = self.kwargs.get("min").and_then(|value| value.parse::<f64>().ok());
        let max = self.kwargs.get("max").and_then(|value| value.parse::<f64>().ok());
        if self.name == "float" {
            let parsed: f64 = value
                .parse()
                .map_err(|_| OdooError::internal(format!("cannot convert {value:?} to float")))?;
            if min.is_some_and(|min| parsed < min) || max.is_some_and(|max| parsed > max) {
                return Err(OdooError::internal(format!(
                    "The value '{parsed}' is out of range [{:?}, {:?}]",
                    min, max
                )));
            }
            Ok(Value::from(parsed))
        } else {
            let parsed: i64 = value
                .parse()
                .map_err(|_| OdooError::internal(format!("cannot convert {value:?} to int")))?;
            if min.is_some_and(|min| (parsed as f64) < min) || max.is_some_and(|max| (parsed as f64) > max) {
                return Err(OdooError::internal(format!(
                    "The value '{parsed}' is out of range [{:?}, {:?}]",
                    min, max
                )));
            }
            Ok(Value::from(parsed))
        }
    }
}

/// The default converters of a werkzeug `Map`
/// (`werkzeug.routing.Map.DEFAULT_CONVERTERS`).
pub fn default_converters() -> IndexMap<String, Converter> {
    let mut converters = IndexMap::new();
    // 'default': BaseConverter
    converters.insert("default".to_string(), Converter::base("default"));
    // 'string': UnicodeConverter (same regex)
    converters.insert("string".to_string(), Converter::base("string"));
    // 'path': PathConverter (`regex = r"[^/].*?"`)
    converters.insert(
        "path".to_string(),
        Converter {
            name: "path".to_string(),
            regex: r"[^/].*?".to_string(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            to_python: Arc::new(|value, _| Ok(Value::from(value))),
        },
    );
    // 'int': IntegerConverter
    converters.insert(
        "int".to_string(),
        Converter {
            name: "int".to_string(),
            regex: r"\d+".to_string(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            to_python: Arc::new(|value, converter| converter.number_to_python(value)),
        },
    );
    // 'float': FloatConverter
    converters.insert(
        "float".to_string(),
        Converter {
            name: "float".to_string(),
            regex: r"\d+\.\d+".to_string(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            to_python: Arc::new(|value, converter| converter.number_to_python(value)),
        },
    );
    // 'uuid': UUIDConverter
    converters.insert(
        "uuid".to_string(),
        Converter {
            name: "uuid".to_string(),
            regex: r"[A-Fa-f0-9]{8}-[A-Fa-f0-9]{4}-[A-Fa-f0-9]{4}-[A-Fa-f0-9]{4}-[A-Fa-f0-9]{12}".to_string(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            // Python converts to a `uuid.UUID` object; the port keeps the
            // text (there is no UUID value; see the status file).
            to_python: Arc::new(|value, _| Ok(Value::from(value))),
        },
    );
    // 'any': AnyConverter (the regex is built per rule by `for_rule`)
    converters.insert(
        "any".to_string(),
        Converter {
            name: "any".to_string(),
            regex: String::new(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            to_python: Arc::new(|value, _| Ok(Value::from(value))),
        },
    );
    converters
}

/// The converters `base` registers on top of the defaults
/// (`ir.http._get_converters`, ir_http.py:249): the `model` / `models`
/// converters and the signed `int` override.
///
/// The `to_python` of the model converters browses records through the
/// environment of the current request (`env[model].browse(...)` through
/// `ir.http._unslug`); it is a `todo!` until the ORM calling convention can
/// serve it synchronously (see the status file).
pub fn base_converters() -> IndexMap<String, Converter> {
    let mut converters = default_converters();
    // 'int': SignedIntConverter (`regex = r'-?\d+'`)
    converters.insert(
        "int".to_string(),
        Converter {
            name: "int".to_string(),
            regex: r"-?\d+".to_string(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            to_python: Arc::new(|value, converter| converter.number_to_python(value)),
        },
    );
    // 'model': ModelConverter (`regex = r'[0-9]+'`, `to_python` needs the env)
    converters.insert(
        "model".to_string(),
        Converter {
            name: "model".to_string(),
            regex: r"[0-9]+".to_string(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            to_python: Arc::new(|_value, converter| {
                let _ = converter;
                todo!("TODO(port): ir_http.py:118 ModelConverter.to_python browses records through the request environment (unit base-ir-http)")
            }),
        },
    );
    // 'models': ModelsConverter (`regex = r'[0-9,]+'`)
    converters.insert(
        "models".to_string(),
        Converter {
            name: "models".to_string(),
            regex: r"[0-9,]+".to_string(),
            args: Vec::new(),
            kwargs: IndexMap::new(),
            to_python: Arc::new(|_value, converter| {
                let _ = converter;
                todo!("TODO(port): ir_http.py:135 ModelsConverter.to_python browses records through the request environment (unit base-ir-http)")
            }),
        },
    );
    converters
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default converters match like the werkzeug ones.
    #[test]
    fn test_default_converters() {
        let converters = default_converters();
        let int = converters["int"].for_rule(Vec::new(), IndexMap::new());
        assert_eq!(int.regex, r"\d+");
        let re = regex::Regex::new(&format!("^(?P<v>{})$", int.regex)).unwrap();
        assert!(re.is_match("42"));
        assert!(!re.is_match("-42"));
        assert!(!re.is_match("4.2"));
        assert_eq!(int.to_python.as_ref()("42", &int).unwrap(), Value::from(42));

        let float = converters["float"].for_rule(Vec::new(), IndexMap::new());
        assert_eq!(float.regex, r"\d+\.\d+");
        let value = float.to_python.as_ref()("4.25", &float).unwrap();
        assert_eq!(value.to_f64(), Some(4.25));

        let path = converters["path"].for_rule(Vec::new(), IndexMap::new());
        assert_eq!(path.regex, r"[^/].*?");
        assert_eq!(path.to_python.as_ref()("a/b/c", &path).unwrap(), Value::from("a/b/c"));

        let string = converters["string"].for_rule(Vec::new(), IndexMap::new());
        assert_eq!(string.regex, r"[^/]+");

        let uuid = converters["uuid"].for_rule(Vec::new(), IndexMap::new());
        let re = regex::Regex::new(&format!("^(?P<v>{})$", uuid.regex)).unwrap();
        assert!(re.is_match("12345678-1234-5678-1234-567812345678"));
        assert!(!re.is_match("12345678-1234-5678-1234-56781234567g"));
    }

    /// `int(signed=True)` and the min/max checks of `NumberConverter`.
    #[test]
    fn test_int_converter_args() {
        let converters = default_converters();
        let mut kwargs = IndexMap::new();
        kwargs.insert("signed".to_string(), "True".to_string());
        let int = converters["int"].for_rule(Vec::new(), kwargs);
        assert_eq!(int.regex, r"-?\d+");
        assert_eq!(int.to_python.as_ref()("-42", &int).unwrap(), Value::from(-42));

        let mut kwargs = IndexMap::new();
        kwargs.insert("min".to_string(), "1".to_string());
        kwargs.insert("max".to_string(), "10".to_string());
        let int = converters["int"].for_rule(Vec::new(), kwargs);
        assert!(int.to_python.as_ref()("5", &int).is_ok());
        assert!(int.to_python.as_ref()("0", &int).is_err());
        assert!(int.to_python.as_ref()("11", &int).is_err());

        let mut kwargs = IndexMap::new();
        kwargs.insert("fixed_digits".to_string(), "3".to_string());
        let int = converters["int"].for_rule(Vec::new(), kwargs);
        assert_eq!(int.regex, r"\d+{3}");
        assert!(int.to_python.as_ref()("123", &int).is_ok());
        assert!(int.to_python.as_ref()("12", &int).is_err());
    }

    /// `any(...)` builds its regex from the arguments.
    #[test]
    fn test_any_converter() {
        let converters = default_converters();
        let any = converters["any"].for_rule(
            vec!["home".to_string(), "about.us".to_string()],
            IndexMap::new(),
        );
        assert_eq!(any.regex, r"(?:home|about\.us)");
        let re = regex::Regex::new(&format!("^(?P<v>{})$", any.regex)).unwrap();
        assert!(re.is_match("home"));
        assert!(re.is_match("about.us"));
        assert!(!re.is_match("other"));
    }

    /// The base converters: the signed int override and the model converters.
    #[test]
    fn test_base_converters() {
        let converters = base_converters();
        assert_eq!(converters["int"].regex, r"-?\d+");
        assert_eq!(converters["model"].regex, r"[0-9]+");
        assert_eq!(converters["models"].regex, r"[0-9,]+");
        // the defaults are kept
        assert_eq!(converters["path"].regex, r"[^/].*?");
    }
}
