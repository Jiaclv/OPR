//! Port of `odoo/tools/view_validation.py` (unit: tools-f).
//!
//! View validation code (using assertions, not the RNG schema).
//!
//! The expression analyses (`get_domain_value_names` string branch,
//! `get_expression_field_names`, `_get_expression_contextual_values`) are
//! driven by the Python-subset parser of `crate::safe_eval` (unit tools-c)
//! standing in for Python's `ast` module.
//!
//! Gap (see `porting/status/tools-f.md`):
//! - `relaxng` / `schema_valid` need a RelaxNG engine (lxml's
//!   `etree.RelaxNG`), no Rust dependency available: `todo!()`.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use odoo::prelude::*;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::safe_eval::ast::{EvalMode, Expr};
use crate::safe_eval::parser;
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

/// The `ast` walk of the domain/expression analyses raises plain
/// `ValueError`s (caught by `get_domain_value_names` and re-raised as
/// "Wrong domain formatting.", propagated as-is by
/// `get_expression_field_names`) and one `AttributeError` shape (a node
/// without `.elts`), which is never caught.
enum AstAnalysisError {
    /// Python `ValueError(message)`.
    ValueError(String),
    /// Python `AttributeError(message)` (`'Call' object has no attribute
    /// 'elts'` and friends).
    AttributeError(String),
}

/// `get_domain_value_names`'s `except ValueError: raise ValueError("Wrong
/// domain formatting.")`: every analysis `ValueError` is replaced by that
/// message; the `AttributeError` shapes propagate as-is.
fn analysis_error_to_odoo(error: AstAnalysisError) -> OdooError {
    match error {
        AstAnalysisError::ValueError(_) => wrong_domain_formatting(),
        AstAnalysisError::AttributeError(message) => OdooError::internal(message),
    }
}

/// The `ast.<Name>` of a node, as it appears in Python's error messages
/// (`repr` of an ast node, minus the memory address Python embeds).
fn ast_type_name(expr: &Expr) -> &'static str {
    match expr {
        Expr::Constant(_) => "Constant",
        Expr::Name(_) => "Name",
        Expr::Tuple(_) => "Tuple",
        Expr::List(_) => "List",
        Expr::Dict { .. } => "Dict",
        Expr::Set(_) => "Set",
        Expr::BinOp { .. } => "BinOp",
        Expr::UnaryOp { .. } => "UnaryOp",
        Expr::BoolOp { .. } => "BoolOp",
        Expr::Compare { .. } => "Compare",
        Expr::IfExp { .. } => "IfExp",
        Expr::Lambda { .. } => "Lambda",
        Expr::Call { .. } => "Call",
        Expr::Starred(_) => "Starred",
        Expr::Attribute { .. } => "Attribute",
        Expr::Subscript { .. } => "Subscript",
        Expr::Slice { .. } => "Slice",
        Expr::ListComp { .. } => "ListComp",
        Expr::SetComp { .. } => "SetComp",
        Expr::DictComp { .. } => "DictComp",
        Expr::GeneratorExp { .. } => "GeneratorExp",
        Expr::JoinedStr { .. } => "JoinedStr",
        Expr::NamedExpr { .. } => "NamedExpr",
        Expr::Yield(_) => "Yield",
        Expr::Await(_) => "Await",
    }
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
/// Only the list leaves contribute `field_names` here; the docstring's
/// `value_names` are what the *string* branch collects (the Python docstring
/// over-promises for the list form, where `contextual_values` stays empty).
pub fn get_domain_value_names(domain: &Value) -> OdooResult<(HashSet<String>, HashSet<String>)> {
    let mut contextual_values: HashSet<String> = HashSet::new();
    let mut field_names: HashSet<String> = HashSet::new();

    // Python parses inside the try block, but a SyntaxError is not a
    // ValueError and propagates as-is — parse before the analysis.
    let str_domain_ast: Option<Expr> = match domain {
        Value::Str(domain_str) => {
            // item_ast = ast.parse(f"({expr})", mode='eval').body
            let wrapped = format!("({})", domain_str.trim());
            let code = parser::parse(&wrapped, "<unknown>", EvalMode::Eval)?;
            Some(code.expression.expect("eval mode yields an expression"))
        }
        _ => None,
    };

    let analysis: OdooResult<()> = match domain {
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
            Ok(())
        }
        Value::Str(_) => {
            let item_ast = str_domain_ast.as_ref().expect("parsed above for str domains");
            if matches!(item_ast, Expr::Name(_)) {
                // domain="other_field_domain"
                contextual_values
                    .extend(get_expression_contextual_values(item_ast).map_err(analysis_error_to_odoo)?);
            } else {
                extract_from_domain(item_ast, &mut field_names, &mut contextual_values)
                    .map_err(analysis_error_to_odoo)?;
            }
            Ok(())
        }
        // neither list nor str: Python returns empty sets
        _ => Ok(()),
    };
    analysis?;

    Ok(filter_value_names(field_names, contextual_values))
}

/// The string-branch walker (`extract_from_domain`): a domain expression that
/// evaluates to a list of leaves, possibly assembled with `[] + []`,
/// `x and [...]` or `[] if cond else []`.
fn extract_from_domain(
    ast_domain: &Expr,
    field_names: &mut HashSet<String>,
    contextual_values: &mut HashSet<String>,
) -> Result<(), AstAnalysisError> {
    match ast_domain {
        // [] if condition else []
        Expr::IfExp { body, orelse, .. } => {
            extract_from_domain(body, field_names, contextual_values)?;
            extract_from_domain(orelse, field_names, contextual_values)?;
            Ok(())
        }
        // condition and []
        // this formatting doesn't check the returned domain syntax
        Expr::BoolOp { values, .. } => {
            for value in values {
                if matches!(
                    value,
                    Expr::List(_) | Expr::IfExp { .. } | Expr::BoolOp { .. } | Expr::BinOp { .. }
                ) {
                    extract_from_domain(value, field_names, contextual_values)?;
                } else {
                    contextual_values.extend(get_expression_contextual_values(value)?);
                }
            }
            Ok(())
        }
        // [] + []
        // this formatting doesn't check the returned domain syntax
        Expr::BinOp { left, right, .. } => {
            for operand in [left.as_ref(), right.as_ref()] {
                if matches!(
                    operand,
                    Expr::List(_) | Expr::IfExp { .. } | Expr::BoolOp { .. } | Expr::BinOp { .. }
                ) {
                    extract_from_domain(operand, field_names, contextual_values)?;
                } else {
                    contextual_values.extend(get_expression_contextual_values(operand)?);
                }
            }
            Ok(())
        }
        Expr::List(elts) | Expr::Tuple(elts) => {
            for ast_item in elts {
                match ast_item {
                    Expr::Constant(value) => {
                        // "&", "|", "!", True, False
                        if !is_domain_operator_or_bool(value) {
                            return Err(AstAnalysisError::ValueError(String::new()));
                        }
                    }
                    Expr::List(items) | Expr::Tuple(items) => {
                        // left, _operator, right = ast_item.elts
                        let [left, _operator, right] = &items[..] else {
                            return Err(AstAnalysisError::ValueError(String::new()));
                        };
                        contextual_values.extend(get_expression_contextual_values(right)?);
                        match left {
                            Expr::Constant(left_value) if left_value.as_str().is_some() => {
                                field_names
                                    .insert(left_value.as_str().unwrap().to_string());
                            }
                            // deprecate: True leaf (1, '=', 1) and False leaf (0, '=', 1)
                            Expr::Constant(left_value) if is_zero_or_one(left_value) => {}
                            // deprecate: True/False leaf (py expression, '=', 1)
                            _ if matches!(right, Expr::Constant(value) if value.py_eq(&Value::Int(1))) => {
                                contextual_values.extend(get_expression_contextual_values(left)?);
                            }
                            _ => return Err(AstAnalysisError::ValueError(String::new())),
                        }
                    }
                    _ => return Err(AstAnalysisError::ValueError(String::new())),
                }
            }
            Ok(())
        }
        // `for ast_item in ast_domain.elts` on a node without `.elts`
        other => Err(AstAnalysisError::AttributeError(format!(
            "'{}' object has no attribute 'elts'",
            ast_type_name(other)
        ))),
    }
}

/// `_get_expression_contextual_values(item_ast)`: return all contextual values
/// referenced by this ast.
///
/// eg: ast from '''(
///         id in [1, 2, 3]
///         and field_a in parent.truc
///         and field_b in context.get('b')
///         or (
///             True
///             and bool(context.get('c'))
///         )
///     )
///     returns {'parent', 'parent.truc', 'context', 'bool'}'''
fn get_expression_contextual_values(
    item_ast: &Expr,
) -> Result<HashSet<String>, AstAnalysisError> {
    let mut values = HashSet::new();
    match item_ast {
        Expr::Constant(_) => {}
        Expr::List(elts) | Expr::Tuple(elts) => {
            for item in elts {
                values.extend(get_expression_contextual_values(item)?);
            }
        }
        Expr::Name(id) => {
            values.insert(id.clone());
        }
        Expr::Attribute { value, attr } => {
            let inner = get_expression_contextual_values(value)?;
            if inner.len() == 1 {
                // sorted(list(values)).pop() of a singleton is its element
                let path = inner.into_iter().next().unwrap();
                values.insert(format!("{path}.{attr}"));
            } else {
                values.extend(inner);
            }
        }
        Expr::Subscript { value, slice } => {
            values.extend(get_expression_contextual_values(value)?);
            values.extend(get_expression_contextual_values(slice)?);
        }
        Expr::Compare { left, comparators, .. } => {
            values.extend(get_expression_contextual_values(left)?);
            for sub_ast in comparators {
                values.extend(get_expression_contextual_values(sub_ast)?);
            }
        }
        Expr::BinOp { left, right, .. } => {
            values.extend(get_expression_contextual_values(left)?);
            values.extend(get_expression_contextual_values(right)?);
        }
        Expr::BoolOp { values: operands, .. } => {
            for ast_value in operands {
                values.extend(get_expression_contextual_values(ast_value)?);
            }
        }
        Expr::UnaryOp { operand, .. } => {
            values.extend(get_expression_contextual_values(operand)?);
        }
        Expr::Call { func, args, .. } => {
            // Python walks func and *args only (keyword arguments are ignored)
            values.extend(get_expression_contextual_values(func)?);
            for ast_arg in args {
                values.extend(get_expression_contextual_values(ast_arg)?);
            }
        }
        Expr::IfExp { test, body, orelse } => {
            values.extend(get_expression_contextual_values(test)?);
            values.extend(get_expression_contextual_values(body)?);
            values.extend(get_expression_contextual_values(orelse)?);
        }
        Expr::Dict { keys, values: dict_values } => {
            // Python recurses on each key; a `**mapping` key is None and hits
            // the fall-through raise (message `Undefined item None.`)
            if keys.iter().any(Option::is_none) {
                return Err(AstAnalysisError::ValueError(
                    "Undefined item None.".to_string(),
                ));
            }
            for key in keys.iter().flatten() {
                values.extend(get_expression_contextual_values(key)?);
            }
            for item in dict_values {
                values.extend(get_expression_contextual_values(item)?);
            }
        }
        other => {
            return Err(AstAnalysisError::ValueError(format!(
                "Undefined item <ast.{} object>.",
                ast_type_name(other)
            )));
        }
    }
    Ok(values)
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
/// returns `{'id', 'field_a', 'field_b', 'parent.truc.id'}` (the docstring's
/// `{'parent', 'parent.truc', 'context', 'context.get'}` describes the
/// unfiltered contextual values; `context`/`bool`/... are ignored and
/// `parent`-rooted names keep their full path).
pub fn get_expression_field_names(expression: &str) -> OdooResult<HashSet<String>> {
    if expression.is_empty() {
        return Ok(HashSet::new());
    }
    // item_ast = ast.parse(expression.strip(), mode='eval').body
    let code = parser::parse(expression.trim(), "<unknown>", EvalMode::Eval)?;
    let item_ast = code.expression.expect("eval mode yields an expression");
    let contextual_values = match get_expression_contextual_values(&item_ast) {
        Ok(values) => values,
        Err(AstAnalysisError::ValueError(message)) => {
            return Err(OdooError::internal(message));
        }
        Err(AstAnalysisError::AttributeError(message)) => {
            return Err(OdooError::internal(message));
        }
    };

    let (_, value_names) = filter_value_names(HashSet::new(), contextual_values);
    Ok(value_names)
}

/// `get_dict_asts(expr)`: check that the string represents a dict expression
/// where all keys are string literals, and return it as a (key, value AST)
/// list in source order — a repeated key keeps its last value, like a Python
/// dict (`ValueError` otherwise).
pub fn get_dict_asts(expr: &str) -> OdooResult<Vec<(String, Expr)>> {
    // expr = ast.parse(expr.strip(), mode='eval').body
    let code = parser::parse(expr.trim(), "<unknown>", EvalMode::Eval)?;
    let expr_ast = code.expression.expect("eval mode yields an expression");
    let Expr::Dict { keys, values } = expr_ast else {
        return Err(OdooError::internal("Non-dict expression"));
    };
    let mut out: Vec<(String, Expr)> = Vec::with_capacity(keys.len());
    for (key, value) in keys.into_iter().zip(values) {
        let key = match key {
            Some(key) => key,
            // `**mapping` has no key
            None => return Err(OdooError::internal("Non-string literal dict key")),
        };
        let Expr::Constant(Value::Str(key)) = key else {
            return Err(OdooError::internal("Non-string literal dict key"));
        };
        if let Some(slot) = out.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value;
        } else {
            out.push((key, value));
        }
    }
    Ok(out)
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
    fn test_get_dict_asts() {
        // {'group_by': 'date:month', 'x': 1}: string keys, values kept as ASTs
        let asts = get_dict_asts("{'group_by': 'date:month', 'x': 1 + 2}").unwrap();
        assert_eq!(asts.len(), 2);
        assert_eq!(asts[0].0, "group_by");
        assert!(matches!(&asts[0].1, Expr::Constant(Value::Str(s)) if s == "date:month"));
        assert_eq!(asts[1].0, "x");
        assert!(matches!(&asts[1].1, Expr::BinOp { .. }));
        // a repeated key keeps its last value
        let asts = get_dict_asts("{'a': 1, 'a': 2}").unwrap();
        assert_eq!(asts.len(), 1);
        assert!(matches!(&asts[0].1, Expr::Constant(Value::Int(2))));
        // non-dict expression / non-string literal key
        assert!(get_dict_asts("dict(a=1)").unwrap_err().to_string().contains("Non-dict expression"));
        assert!(get_dict_asts("{1: 2}").unwrap_err().to_string().contains("Non-string literal dict key"));
        assert!(get_dict_asts("{'a': 1, **other}").unwrap_err().to_string().contains("Non-string literal dict key"));
        // a syntax error is the parser's
        assert!(get_dict_asts("{'a': }").is_err());
    }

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
    fn test_get_domain_value_names_str() {
        // the string branch, expectations generated with the Python source
        let domain = Value::from(
            "[('id', 'in', [1, 2, 3]), ('field_a', '=', 'x'), ('field_b', '=', parent.name), '&']",
        );
        let (field_names, value_names) = get_domain_value_names(&domain).unwrap();
        assert_eq!(
            field_names,
            HashSet::from(["id".to_string(), "field_a".to_string(), "field_b".to_string()])
        );
        assert_eq!(value_names, HashSet::from(["parent.name".to_string()]));

        // domain="other_field_domain": a plain name is a contextual value
        let (fields, values) = get_domain_value_names(&Value::from("other_field_domain")).unwrap();
        assert!(fields.is_empty());
        assert_eq!(values, HashSet::from(["other_field_domain".to_string()]));

        // [] + []
        let (fields, values) = get_domain_value_names(&Value::from(
            "[('field_x', '=', 1)] + [('field_y', '=', 2)]",
        ))
        .unwrap();
        assert_eq!(fields, HashSet::from(["field_x".to_string(), "field_y".to_string()]));
        assert!(values.is_empty());

        // x and []
        let (fields, values) = get_domain_value_names(&Value::from(
            "[('x', '=', 1)] and [('y', '=', context.get('z'))]",
        ))
        .unwrap();
        assert_eq!(fields, HashSet::from(["x".to_string(), "y".to_string()]));
        assert!(values.is_empty());
        let (fields, values) = get_domain_value_names(&Value::from(
            "x and [('a', '=', 1)] + [('b', '=', 2)]",
        ))
        .unwrap();
        assert_eq!(fields, HashSet::from(["a".to_string(), "b".to_string()]));
        assert_eq!(values, HashSet::from(["x".to_string()]));

        // [] if cond else []
        let (fields, values) =
            get_domain_value_names(&Value::from("[('a', '=', 1)] if x else []")).unwrap();
        assert_eq!(fields, HashSet::from(["a".to_string()]));
        assert!(values.is_empty());

        // deprecate leaf (py expression, '=', 1)
        let (fields, values) = get_domain_value_names(&Value::from(
            "[('a', '=', 1), (parent.id, '=', 1)]",
        ))
        .unwrap();
        assert_eq!(fields, HashSet::from(["a".to_string()]));
        assert_eq!(values, HashSet::from(["parent.id".to_string()]));
        // ignored contextual values (context, bool, ...)
        let (fields, values) = get_domain_value_names(&Value::from(
            "[('field_a', 'in', [context.get('k')]), ('b', '=', 1)]",
        ))
        .unwrap();
        assert_eq!(fields, HashSet::from(["field_a".to_string(), "b".to_string()]));
        assert!(values.is_empty());
        // "&", "|", "!", True, False are accepted constants
        let (fields, _values) = get_domain_value_names(&Value::from(
            "[('a', '=', 1), '|', ('b', '=', 2), True, 1]",
        ))
        .unwrap();
        assert_eq!(fields, HashSet::from(["a".to_string(), "b".to_string()]));
    }

    #[test]
    fn test_get_domain_value_names_str_wrong_formats() {
        // bare constant leaves raise "Wrong domain formatting."
        for domain in ["['plain_str']", "[('a', '=', 1), 2]", "[('a', '=', 1), 'bogus']"] {
            let err = get_domain_value_names(&Value::from(domain)).unwrap_err();
            assert_eq!(format!("{err}"), "Wrong domain formatting.", "for {domain}");
        }
        // an empty or blank domain string parses as an empty list
        let (fields, values) = get_domain_value_names(&Value::from("")).unwrap();
        assert!(fields.is_empty() && values.is_empty());
        let (fields, _values) =
            get_domain_value_names(&Value::from("  [('spaced', '=', 1)]  ")).unwrap();
        assert_eq!(fields, HashSet::from(["spaced".to_string()]));
        // a top-level non-list node has no `.elts` in Python (AttributeError)
        let err = get_domain_value_names(&Value::from("context.get('domain')")).unwrap_err();
        assert!(
            err.to_string().contains("'Call' object has no attribute 'elts'"),
            "got {err}"
        );
        // a syntax error is not a ValueError and propagates as-is
        let err = get_domain_value_names(&Value::from("[('a', '=' 1)]")).unwrap_err();
        assert!(
            !err.to_string().contains("Wrong domain formatting"),
            "got {err}"
        );
    }

    #[test]
    fn test_get_expression_field_names() {
        // the docstring example (expectations from the Python source)
        let expression = r#"(
        id in [1, 2, 3]
        and field_a in parent.truc.id
        and field_b in context.get('b')
        or (True and bool(context.get('c')))
    )"#;
        assert_eq!(
            get_expression_field_names(expression).unwrap(),
            HashSet::from([
                "id".to_string(),
                "field_a".to_string(),
                "field_b".to_string(),
                "parent.truc.id".to_string(),
            ])
        );
        assert!(get_expression_field_names("").unwrap().is_empty());
        // attribute chains rooted at `parent` keep their path
        assert_eq!(
            get_expression_field_names("parent.truc.id").unwrap(),
            HashSet::from(["parent.truc.id".to_string()])
        );
        // ignored roots vanish
        for expression in [
            "context.get('b')",
            "bool(context.get('c'))",
            "not uid",
            "context['k']",
            "context.get('b').strip",
        ] {
            assert!(
                get_expression_field_names(expression).unwrap().is_empty(),
                "for {expression}"
            );
        }
        // calls walk func and args, not the keywords
        assert_eq!(
            get_expression_field_names("f(a=field_x)").unwrap(),
            HashSet::from(["f".to_string()])
        );
        assert_eq!(
            get_expression_field_names("bool(context.get('c')) == field_a").unwrap(),
            HashSet::from(["field_a".to_string()])
        );
        // operators, compare chains, subscripts, dicts, ternaries
        assert_eq!(
            get_expression_field_names("field_a + 1").unwrap(),
            HashSet::from(["field_a".to_string()])
        );
        assert_eq!(
            get_expression_field_names("field_a if other_f else field_b").unwrap(),
            HashSet::from([
                "field_a".to_string(),
                "field_b".to_string(),
                "other_f".to_string(),
            ])
        );
        assert_eq!(
            get_expression_field_names("{\"a\": field_a}").unwrap(),
            HashSet::from(["field_a".to_string()])
        );
        assert_eq!(
            get_expression_field_names("x @ y").unwrap(),
            HashSet::from(["x".to_string(), "y".to_string()])
        );
    }

    #[test]
    fn test_get_expression_field_names_undefined_items() {
        // constructs the ast walk does not know raise the Python ValueError
        // message ("Undefined item <ast.X object at 0x...>.")
        let err = get_expression_field_names("lambda x: x").unwrap_err();
        assert!(err.to_string().contains("Undefined item <ast.Lambda object>"), "got {err}");
        let err = get_expression_field_names("{field_a}").unwrap_err();
        assert!(err.to_string().contains("Undefined item <ast.Set object>"), "got {err}");
        let err = get_expression_field_names("[x for x in y]").unwrap_err();
        assert!(err.to_string().contains("Undefined item <ast.ListComp object>"), "got {err}");
        // a `**mapping` key is None in the Python ast
        let err = get_expression_field_names("{**field_a, \"b\": 1}").unwrap_err();
        assert_eq!(format!("{err}"), "Undefined item None.");
    }

    #[test]
    fn test_filter_value_names() {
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
