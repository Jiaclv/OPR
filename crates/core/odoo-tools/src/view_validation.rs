//! Port of `odoo/tools/view_validation.py` (unit: tools-f).
//!
//! View validation code (using assertions, not the RNG schema).
//!
//! Gaps (see `porting/status/tools-f.md`):
//! - the expression analyses based on Python's `ast` module
//!   (`get_domain_value_names` string branch, `get_expression_field_names`,
//!   `_get_expression_contextual_values`, `get_dict_asts`) need a Python
//!   expression parser — planned with unit tools-c (`safe_eval`) — they
//!   `todo!()` / are not ported;
//! - `relaxng` / `schema_valid` need a RelaxNG engine (lxml's
//!   `etree.RelaxNG`), no Rust dependency available: `todo!()`.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use odoo::prelude::*;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::xml_utils::tree::XmlNode;

/// `_validators = collections.defaultdict(list)`: the registered view
/// validators, per view type.
static VALIDATORS: Lazy<Mutex<HashMap<String, Vec<ViewValidator>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Signature of a registered validator: `pred(arch, **kwargs)` in Python;
/// `kwargs` is the mapping of extra keyword arguments.
pub type ViewValidator = fn(&XmlNode, &Vals) -> bool;

pub static READONLY: Lazy<Regex> = Lazy::new(|| Regex::new(r"\breadonly\b").unwrap());

fn lock_validators() -> MutexGuard<'static, HashMap<String, Vec<ViewValidator>>> {
    VALIDATORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Predefined symbols for evaluating attributes (invisible, readonly...) that
/// are ignored when collecting contextual value names.
pub static IGNORED_IN_EXPRESSION: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "True", "False", "None", // those are identifiers in Python 2.7
        "self",
        "uid",
        "context",
        "context_today",
        "allowed_company_ids",
        "current_company_id",
        "time",
        "datetime",
        "relativedelta",
        "current_date",
        "today",
        "now",
        "abs",
        "len",
        "bool",
        "float",
        "str",
        "unicode",
        "set",
    ]
    .into_iter()
    .collect()
});

/// The domain prefix operators (`domains.DomainAnd/Or/Not.OPERATOR` of the
/// odoo-domain crate, inlined here because that crate sits above this one in
/// the layering).
const DOMAIN_OPERATORS: &[&str] = &["!", "&", "|"];

/// `leaf in DOMAIN_OPERATORS or leaf in (True, False)` — Python `in` uses
/// loose equality, so `1 in (True, False)` is true.
fn is_domain_operator_or_bool(leaf: &Value) -> bool {
    leaf.as_str().map(|s| DOMAIN_OPERATORS.contains(&s)).unwrap_or(false)
        || leaf.py_eq(&Value::Bool(true))
        || leaf.py_eq(&Value::Bool(false))
}

/// `left in (1, 0)` (loose equality).
fn is_zero_or_one(value: &Value) -> bool {
    value.py_eq(&Value::Int(0)) || value.py_eq(&Value::Int(1))
}

fn wrong_domain_formatting() -> OdooError {
    OdooError::internal("Wrong domain formatting.")
}

/// The common tail of the analyses: keep `parent`-rooted names whole, drop
/// names rooted in [`IGNORED_IN_EXPRESSION`], reduce the other names to their
/// root.
fn filter_value_names(
    field_names: HashSet<String>,
    contextual_values: HashSet<String>,
) -> (HashSet<String>, HashSet<String>) {
    let mut value_names = HashSet::new();
    for name in contextual_values {
        if name == "parent" {
            continue;
        }
        let root = name.split('.').next().unwrap_or("").to_string();
        if !IGNORED_IN_EXPRESSION.contains(root.as_str()) {
            if root == "parent" {
                value_names.insert(name);
            } else {
                value_names.insert(root);
            }
        }
    }
    (field_names, value_names)
}

/// Return all field names used by this domain.
///
/// eg:
/// ```text
/// [
///         ('id', 'in', [1, 2, 3]),
///         ('field_a', 'in', parent.truc),
///         ('field_b', 'in', context.get('b')),
///         (1, '=', 1),
///         bool(context.get('c')),
/// ]
/// ```
/// returns `{'id', 'field_a', 'field_b'}, {'parent', 'parent.truc', 'context'}`
///
/// * `domain`: the domain as a list (or a string expression)
///
/// Returns `(field_names, value_names)`.
///
/// Only the `list` form is analyzed here: the `str` form requires parsing a
/// Python expression (`ast.parse`) and `todo!()`s.
pub fn get_domain_value_names(domain: &Value) -> OdooResult<(HashSet<String>, HashSet<String>)> {
    // Python accumulates contextual_values in the (not ported) string branch
    let contextual_values: HashSet<String> = HashSet::new();
    let field_names: HashSet<String> = {
        let mut field_names = HashSet::new();
        match domain {
            Value::Array(domain_list) => {
                for leaf in domain_list {
                    if is_domain_operator_or_bool(leaf) {
                        // "&", "|", "!", True, False
                        continue;
                    }
                    // left, _operator, _right = leaf (ValueError otherwise)
                    let Some(leaf_items) = leaf.as_slice() else {
                        return Err(wrong_domain_formatting());
                    };
                    if leaf_items.len() != 3 {
                        return Err(wrong_domain_formatting());
                    }
                    let left = &leaf_items[0];
                    if let Some(name) = left.as_str() {
                        field_names.insert(name.to_string());
                    } else if !is_zero_or_one(left) {
                        // deprecate: True leaf and False leaf
                        return Err(wrong_domain_formatting());
                    }
                }
            }
            Value::Str(_domain_str) => {
                // Python: def extract_from_domain(ast_domain): ... walks the
                // parsed expression
                todo!(
                    "TODO(port): view_validation.py:132 ast.parse needs a Python expression \
                     parser (planned with unit tools-c safe_eval)"
                )
            }
            // neither list nor str: Python returns empty sets
            _ => {}
        }
        field_names
    };

    Ok(filter_value_names(field_names, contextual_values))
}

/// Return all field names used by this expression.
///
/// eg: expression =
/// ```text
/// (
///         id in [1, 2, 3]
///         and field_a in parent.truc.id
///         and field_b in context.get('b')
///         or (True and bool(context.get('c')))
/// )
/// ```
/// returns `{'parent', 'parent.truc', 'parent.truc.id', 'context', 'context.get'}`
///
/// Not analyzable without a Python expression parser: `todo!()` for any
/// non-empty expression.
pub fn get_expression_field_names(expression: &str) -> OdooResult<HashSet<String>> {
    if expression.is_empty() {
        return Ok(HashSet::new());
    }
    todo!(
        "TODO(port): view_validation.py:248 ast.parse needs a Python expression parser \
         (planned with unit tools-c safe_eval)"
    )
}

/// `_check(condition, explanation)`: raise when the condition does not hold
/// (`ValueError` in Python).
pub fn _check(condition: bool, explanation: &str) -> OdooResult<()> {
    if !condition {
        return Err(OdooError::internal(format!(
            "Expression is not a valid domain: {explanation}"
        )));
    }
    Ok(())
}

/// Register a view-validation function for the specific view types (the
/// `@validate(*view_types)` decorator as a plain function).
pub fn validate(view_types: &[&str], validator: ViewValidator) {
    let mut validators = lock_validators();
    for arch in view_types {
        validators.entry((*arch).to_string()).or_default().push(validator);
    }
}

/// The `@validate('calendar', 'graph', 'pivot', 'search', 'list', 'activity')`
/// registration of `schema_valid`, executed at import time in Python. Forced
/// on the first [`valid_view`] call here.
fn ensure_builtin_validators() {
    static BUILTINS: Lazy<()> = Lazy::new(|| {
        validate(&["calendar", "graph", "pivot", "search", "list", "activity"], schema_valid);
    });
    Lazy::force(&BUILTINS);
}

/// Run every validator registered for `arch`'s tag; false on the first
/// failure (`valid_view(arch, **kwargs)`).
pub fn valid_view(arch: &XmlNode, kwargs: &Vals) -> bool {
    ensure_builtin_validators();
    let Some(tag) = arch.tag() else { return true };
    // clone the fn pointers so the registry lock is released before calling
    // (a validator may register more validators)
    let preds = lock_validators().get(&tag).cloned().unwrap_or_default();
    for pred in preds {
        let check = pred(arch, kwargs);
        if !check {
            // Python logs pred.__doc__; fn pointers carry no docs
            log::warn!("Invalid XML: validator failed on <{tag}>");
            return false;
        }
    }
    true
}

/// Return a validator for the given view type, or `None`.
///
/// Needs a RelaxNG engine (`etree.RelaxNG`) and `tools.file_open` on the
/// base module's `rng/<view_type>_view.rng`: `todo!()`. (The
/// `_relaxng_cache` of the Python exists to memoize this.)
pub fn relaxng(_view_type: &str) -> OdooResult<Option<()>> {
    todo!(
        "TODO(port): view_validation.py:304 needs a RelaxNG engine \
         (lxml etree.RelaxNG has no Rust equivalent dependency) and misc.file_open"
    )
}

/// Get RNG validator and validate RNG file (registered for the
/// `calendar`, `graph`, `pivot`, `search`, `list` and `activity` view types).
pub fn schema_valid(_arch: &XmlNode, _kwargs: &Vals) -> bool {
    todo!(
        "TODO(port): view_validation.py:317 calls relaxng() + validator.validate(arch): \
         needs a RelaxNG engine (no Rust equivalent dependency)"
    )
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_domain_value_names_list() {
        // [('id', 'in', [1, 2, 3]), ('field_a', '=', 'x'), (1, '=', 1), '&']
        let domain = v!([
            "&",
            v!(["id", "in", v!([1, 2, 3])]),
            v!(["field_a", "=", "x"]),
            v!([1, "=", 1]),
            true,
        ]);
        let (field_names, value_names) = get_domain_value_names(&domain).unwrap();
        assert_eq!(
            field_names,
            HashSet::from(["id".to_string(), "field_a".to_string()])
        );
        assert!(value_names.is_empty());
    }

    #[test]
    fn test_get_domain_value_names_deprecated_bool_leaf() {
        // (True, '=', 'x'): a bool left is skipped like (1, '=', 1)
        let domain = v!([v!([true, "=", "x"]), v!([0, "=", 1])]);
        let (field_names, _value_names) = get_domain_value_names(&domain).unwrap();
        assert!(field_names.is_empty());
    }

    #[test]
    fn test_get_domain_value_names_wrong_formats() {
        // not a 3-tuple
        let domain = v!([v!(["id", "in"])]);
        assert!(
            format!("{:?}", get_domain_value_names(&domain)).contains("Wrong domain formatting")
        );
        // left neither str nor 0/1
        let domain = v!([v!([2, "=", 2])]);
        assert!(get_domain_value_names(&domain).is_err());
        // a leaf that is not a tuple at all
        let domain = v!(["id"]);
        assert!(get_domain_value_names(&domain).is_err());
    }

    #[test]
    fn test_get_domain_value_names_other_types() {
        // None domain: empty sets, no error
        let (field_names, value_names) = get_domain_value_names(&null).unwrap();
        assert!(field_names.is_empty());
        assert!(value_names.is_empty());
    }

    #[test]
    fn test_filter_value_names() {
        // the string branch is todo!(); exercise filter_value_names directly
        let contextual: HashSet<String> = [
            "parent".to_string(),
            "parent.truc".to_string(),
            "context.get".to_string(),
            "uid".to_string(),
            "unknown_value".to_string(),
        ]
        .into_iter()
        .collect();
        let (_field_names, value_names) = filter_value_names(HashSet::new(), contextual);
        assert_eq!(
            value_names,
            HashSet::from(["parent.truc".to_string(), "unknown_value".to_string()])
        );
    }

    #[test]
    fn test_check() {
        assert!(_check(true, "detail").is_ok());
        let err = _check(false, "detail").unwrap_err();
        assert_eq!(format!("{err}"), "Expression is not a valid domain: detail");
    }

    fn always_true(_arch: &XmlNode, _kwargs: &Vals) -> bool {
        true
    }

    fn always_false(_arch: &XmlNode, _kwargs: &Vals) -> bool {
        false
    }

    #[test]
    fn test_validate_and_valid_view() {
        let tree = crate::xml_utils::tree::XmlTree::parse_str("<faketype/>").unwrap();
        let arch = tree.root_element().unwrap();
        // no validator yet
        assert!(valid_view(&arch, &vals![]));
        validate(&["faketype"], always_true);
        assert!(valid_view(&arch, &vals![]));
        validate(&["faketype"], always_false);
        assert!(!valid_view(&arch, &vals![]));
    }

    #[test]
    fn test_valid_view_kwargs_are_passed() {
        let tree = crate::xml_utils::tree::XmlTree::parse_str("<kwtype/>").unwrap();
        let arch = tree.root_element().unwrap();
        fn check_kw(_arch: &XmlNode, kwargs: &Vals) -> bool {
            kwargs.bool("strict").unwrap_or(false)
        }
        validate(&["kwtype"], check_kw);
        assert!(!valid_view(&arch, &vals! {"strict": false}));
        assert!(valid_view(&arch, &vals! {"strict": true}));
    }

    #[test]
    fn test_valid_view_unknown_tag() {
        let tree = crate::xml_utils::tree::XmlTree::parse_str("<nonexistentview/>").unwrap();
        let arch = tree.root_element().unwrap();
        assert!(valid_view(&arch, &vals![]));
    }

    #[test]
    fn test_readonly_regex() {
        assert!(READONLY.is_match("readonly == 'x'"));
        assert!(!READONLY.is_match("notreadonly"));
    }
}
