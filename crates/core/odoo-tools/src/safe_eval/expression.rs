//! Port of `odoo/tools/safe_eval/expression.py` (unit: tools-c).
//!
//! Evaluate simple expressions with a restricted Python syntax.
//!
//! Prefer this utility over [`super::safe_eval`] when only basic arithmetic,
//! comparisons, boolean logic, variables, and simple dict/list/tuple access
//! are needed.
//!
//! The Python file walks the `ast` tree with a visitor that whitelists node
//! types; here the same grammar is parsed by `parser.rs` and walked by
//! `_ExprEval` with the same allow-list and error kinds. Two adaptations:
//! - `visit_Attribute` in Python only accepts ORM recordsets (`BaseModel`);
//!   the Rust port has no ORM below `odoo-tools`, so attribute access reads
//!   keys of `Value::Object` values (how a record's field cache travels in
//!   this codebase).
//! - `set(...)` builds an `OrderedSet` in Python; the Rust representation of
//!   an ordered set is a deduplicated `Value::Array`.

use super::ast::{BinOpKind, EvalMode, Expr, JStrPart, UnaryOpKind};
use super::builtins;
use super::eval::{dict_key, subscript_value, EvalResult, Interpreter};
use super::runtime::{py_error, PyError, PyExceptionKind};
use odoo::prelude::*;

pub const MAX_INT_POW_EXP: i64 = 1024;

/// `_safe_pow(a, b)`: `a ** b` with an exponent limit for integers.
pub fn safe_pow(a: &Value, b: &Value) -> EvalResult<Value> {
    if let (Some(_x), Some(y)) = (a.as_i64(), b.as_i64()) {
        if y > MAX_INT_POW_EXP {
            return Err(py_error(PyExceptionKind::ValueError, "Exponent too large"));
        }
    }
    // py_pow raises TypeError on complex results ("Complex numbers are not
    // supported"), like `_safe_pow`
    super::ops::py_pow(a, b)
}

/// `_BIN_OPS`: the allowed binary operators, keyed by Python AST class name.
fn bin_op(op: BinOpKind, a: &Value, b: &Value) -> EvalResult<Value> {
    match op {
        BinOpKind::Add => super::ops::bin_op(BinOpKind::Add, a, b, false),
        BinOpKind::Sub => super::ops::bin_op(BinOpKind::Sub, a, b, false),
        BinOpKind::Mult => super::ops::bin_op(BinOpKind::Mult, a, b, false),
        BinOpKind::Div => super::ops::bin_op(BinOpKind::Div, a, b, false),
        BinOpKind::Mod => super::ops::bin_op(BinOpKind::Mod, a, b, false),
        BinOpKind::Pow => safe_pow(a, b),
        BinOpKind::FloorDiv => super::ops::bin_op(BinOpKind::FloorDiv, a, b, false),
        other => Err(unsupported_operator(bin_op_name(other))),
    }
}

fn bin_op_name(op: BinOpKind) -> &'static str {
    match op {
        BinOpKind::Add => "Add",
        BinOpKind::Sub => "Sub",
        BinOpKind::Mult => "Mult",
        BinOpKind::Div => "Div",
        BinOpKind::Mod => "Mod",
        BinOpKind::Pow => "Pow",
        BinOpKind::FloorDiv => "FloorDiv",
        BinOpKind::MatMult => "MatMult",
        BinOpKind::LShift => "LShift",
        BinOpKind::RShift => "RShift",
        BinOpKind::BitAnd => "BitAnd",
        BinOpKind::BitOr => "BitOr",
        BinOpKind::BitXor => "BitXor",
    }
}

fn unsupported_operator(name: &str) -> PyError {
    py_error(
        PyExceptionKind::SyntaxError,
        format!("Unsupported operator: {name}"),
    )
}

/// `_UNARY_OPS`.
fn unary_op(op: UnaryOpKind, v: &Value) -> EvalResult<Value> {
    match op {
        UnaryOpKind::Not => super::ops::unary_op(UnaryOpKind::Not, v),
        UnaryOpKind::UAdd => super::ops::unary_op(UnaryOpKind::UAdd, v),
        UnaryOpKind::USub => super::ops::unary_op(UnaryOpKind::USub, v),
        UnaryOpKind::Invert => Err(unsupported_operator("Invert")),
    }
}

/// `_ALLOWED_CALLS`.
const _ALLOWED_CALLS: &[&str] = &["max", "min", "round", "float", "int", "set"];

/// `_ExprEval`: evaluate supported expressions for `expr_eval`.
struct ExprEval<'a> {
    context: &'a Object,
    interp: Interpreter,
}

impl<'a> ExprEval<'a> {
    fn new(context: &'a Object, source: &str) -> ExprEval<'a> {
        ExprEval {
            context,
            interp: Interpreter::new(Object::new(), source.to_string(), "<expr_eval>".to_string()),
        }
    }

    /// `visit`: dispatch with the whitelist; anything else is
    /// `SyntaxError("Unsupported syntax: {NodeName}")`.
    fn visit(&mut self, node: &Expr) -> EvalResult<Value> {
        match node {
            Expr::Constant(v) => {
                // visit_Constant: NoneType, bytes, str, int, float, bool
                match v {
                    Value::Null
                    | Value::Bool(_)
                    | Value::Int(_)
                    | Value::Float(_)
                    | Value::Str(_)
                    | Value::Binary(_) => Ok(v.clone()),
                    other => Err(py_error(
                        PyExceptionKind::TypeError,
                        format!("Unsupported constant: {}", Value::type_name(other)),
                    )),
                }
            }
            Expr::Name(id) => {
                // visit_Name: KeyError -> NameError(node.id)
                self.context.get(id).cloned().ok_or_else(|| {
                    py_error(PyExceptionKind::NameError, id.clone())
                })
            }
            Expr::Tuple(elts) => {
                let mut out = Vec::with_capacity(elts.len());
                for e in elts {
                    match e {
                        Expr::Starred(_) => return Err(unsupported_syntax("Starred")),
                        _ => out.push(self.visit(e)?),
                    }
                }
                Ok(Value::Tuple(out))
            }
            Expr::List(elts) => {
                let mut out = Vec::with_capacity(elts.len());
                for e in elts {
                    match e {
                        Expr::Starred(_) => return Err(unsupported_syntax("Starred")),
                        _ => out.push(self.visit(e)?),
                    }
                }
                Ok(Value::Array(out))
            }
            Expr::Dict { keys, values } => {
                // visit_Dict: no `**` unpacking
                let mut out = Object::new();
                for (k, v) in keys.iter().zip(values) {
                    let Some(k) = k else {
                        return Err(py_error(
                            PyExceptionKind::SyntaxError,
                            "Dict unpacking is not supported",
                        ));
                    };
                    let kv = self.visit(k)?;
                    let vv = self.visit(v)?;
                    out.insert(dict_key(&kv)?, vv);
                }
                Ok(Value::Object(out))
            }
            Expr::Set(elts) => {
                // visit_Set: OrderedSet -> deduplicated array
                let mut out: Vec<Value> = Vec::new();
                for e in elts {
                    match e {
                        Expr::Starred(_) => return Err(unsupported_syntax("Starred")),
                        _ => {
                            let v = self.visit(e)?;
                            if !out.iter().any(|x| x.py_eq(&v)) {
                                out.push(v);
                            }
                        }
                    }
                }
                Ok(Value::Array(out))
            }
            Expr::BinOp { left, op, right, .. } => {
                let l = self.visit(left)?;
                let r = self.visit(right)?;
                bin_op(*op, &l, &r)
            }
            Expr::UnaryOp { op, operand } => {
                let v = self.visit(operand)?;
                unary_op(*op, &v)
            }
            Expr::BoolOp { op, values } => {
                // visit_BoolOp with `_BOOL_OP_SHORT_CIRCUIT_TEST`:
                // And -> operator.not_ (return when falsy), Or -> truth
                let mut result = Value::Null;
                for (i, value) in values.iter().enumerate() {
                    result = self.visit(value)?;
                    let short = match op {
                        super::ast::BoolOpKind::And => !result.is_truthy(),
                        super::ast::BoolOpKind::Or => result.is_truthy(),
                    };
                    if short || i == values.len() - 1 {
                        return Ok(result);
                    }
                }
                Ok(result)
            }
            Expr::Compare { left, ops, comparators } => {
                // visit_Compare: chained comparisons, False on first failure
                let mut current = self.visit(left)?;
                for (op_node, right_node) in ops.iter().zip(comparators) {
                    let next_value = self.visit(right_node)?;
                    let ok = super::ops::compare(*op_node, &current, &next_value)?;
                    if !ok {
                        return Ok(Value::Bool(false));
                    }
                    current = next_value;
                }
                Ok(Value::Bool(true))
            }
            Expr::IfExp { test, body, orelse } => {
                let t = self.visit(test)?;
                if t.is_truthy() {
                    self.visit(body)
                } else {
                    self.visit(orelse)
                }
            }
            Expr::Call { func, args, keywords } => {
                // visit_Call: no keywords, only Name functions of the list
                if !keywords.is_empty() {
                    return Err(py_error(
                        PyExceptionKind::SyntaxError,
                        "Keyword arguments are not supported in function calls",
                    ));
                }
                let name = match &**func {
                    Expr::Name(id) if _ALLOWED_CALLS.contains(&id.as_str()) => id.clone(),
                    _ => {
                        return Err(py_error(
                            PyExceptionKind::NameError,
                            format!(
                                "Only {} function calls are allowed",
                                _ALLOWED_CALLS.join(", ")
                            ),
                        ))
                    }
                };
                let mut argv = Vec::with_capacity(args.len());
                for a in args {
                    match a {
                        Expr::Starred(_) => return Err(unsupported_syntax("Starred")),
                        _ => argv.push(self.visit(a)?),
                    }
                }
                // max/min/round/float/int/set behave like the builtins
                builtins::call_builtin(&mut self.interp, &name, &argv, &Object::new())
            }
            Expr::Attribute { value, attr } => {
                // visit_Attribute: only on recordset-like objects; the Rust
                // port reads keys of Value::Object (see the module header)
                let obj = self.visit(value)?;
                let Some(o) = obj.as_object() else {
                    return Err(py_error(
                        PyExceptionKind::TypeError,
                        format!(
                            "Attribute access is only supported on Odoo recordsets, got '{}' \
                             while accessing '{attr}'",
                            Value::type_name(&obj)
                        ),
                    ));
                };
                if let Some(field) = o.get(attr) {
                    return Ok(field.clone());
                }
                let model = o
                    .get("_name")
                    .and_then(Value::as_str)
                    .unwrap_or("dict")
                    .to_string();
                Err(py_error(
                    PyExceptionKind::AttributeError,
                    format!("{model:?} object has no field '{attr}'"),
                ))
            }
            Expr::Subscript { value, slice } => {
                let obj = self.visit(value)?;
                let index = match &**slice {
                    Expr::Slice { lower, upper, step } => {
                        // visit_Slice builds a `slice(...)` object; the
                        // 3-key {start, stop, step} object is recognised by
                        // `eval::is_slice`
                        let mut get = |e: &Option<Box<Expr>>| -> EvalResult<Value> {
                            match e {
                                Some(e) => self.visit(e),
                                None => Ok(Value::Null),
                            }
                        };
                        Value::Object({
                            let mut o = Object::new();
                            o.insert("start".to_string(), get(lower)?);
                            o.insert("stop".to_string(), get(upper)?);
                            o.insert("step".to_string(), get(step)?);
                            o
                        })
                    }
                    _ => self.visit(slice)?,
                };
                subscript_value(&obj, &index)
            }
            other => Err(unsupported_syntax(expr_node_name(other))),
        }
    }
}

fn unsupported_syntax(name: &str) -> PyError {
    py_error(
        PyExceptionKind::SyntaxError,
        format!("Unsupported syntax: {name}"),
    )
}

/// The Python `ast` class name of a node, for the unsupported-syntax message.
fn expr_node_name(e: &Expr) -> &'static str {
    match e {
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
        Expr::JoinedStr { parts } => {
            // f-strings are not visited by the Python source either
            if parts.iter().any(|p| matches!(p, JStrPart::Value(_))) {
                "JoinedStr"
            } else {
                "Constant"
            }
        }
        Expr::NamedExpr { .. } => "NamedExpr",
        Expr::Yield(_) => "Yield",
        Expr::Await(_) => "Await",
    }
}

/// `expr_eval(expr, context=None)`: evaluate a restricted Python-like
/// expression.
///
/// Supported syntax includes literals, variables from `context`,
/// list/tuple/set/dict literals, indexing, slicing, arithmetic, boolean
/// operations, comparisons, and calls to min() and max().
///
/// ```python
/// expr_eval("amount * 2", {"amount": 21})
/// expr_eval("[('user_id', '=', user_id)]", {"user_id": 7})
/// ```
///
/// Raises (as `OdooError`s carrying the Python message): SyntaxError when the
/// expression is empty or uses unsupported syntax, NameError for unknown
/// variable/function names, TypeError for unsupported constant types.
pub fn expr_eval(expr: &str, context: Option<&Object>) -> OdooResult<Value> {
    // assert type(expr) is str — the &str parameter guarantees it
    let expr = expr.trim();
    if expr.is_empty() {
        return Err(OdooError::internal("Expression cannot be empty"));
    }
    let context = context.cloned().unwrap_or_default();
    let code = super::parser::parse(expr, "<expr_eval>", EvalMode::Eval)
        .map_err(|e| OdooError::internal(e.to_string()))?;
    let Some(node) = &code.expression else {
        return Err(OdooError::internal("Expression cannot be empty"));
    };
    let mut visitor = ExprEval::new(&context, expr);
    visitor.visit(node).map_err(|e| OdooError::internal(e.message))
}

// The `Attribute` support of `visit_Attribute` for ORM recordsets
// (`field.__get__(obj)`, `obj.ids`, `obj._name`) needs `odoo.models`, which
// lives in the odoo-orm crate above this one; `Value::Object` key access is
// the stand-in until a recordset representation exists (see the module
// header). Everything else follows `expression.py` one-to-one.
