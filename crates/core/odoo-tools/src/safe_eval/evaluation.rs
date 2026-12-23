//! Port of `odoo/tools/safe_eval/evaluation.py` (unit: tools-c).
//!
//! safe_eval — "System-restricted Python expression evaluation".
//!
//! Python compiles the expression to bytecode and checks the opcodes against
//! `_CONST_OPCODES` / `_EXPR_OPCODES` / `_SAFE_OPCODES`. The Rust port has no
//! bytecode: `compile_codeobj` parses the expression into an AST whose every
//! node maps back to the CPython opcode names that would implement it
//! ([`super::ast::Expr::opcode_names`]), and `assert_valid_codeobj` rejects
//! the same constructs with the same `ValueError("forbidden opcode(s) ...")` /
//! `NameError("Access to forbidden name ...")` errors. The evaluator
//! (`eval.rs` + `builtins.rs`) only executes whitelisted grammar against the
//! `_BUILTINS` whitelist, so a parsed-and-checked program is safe by
//! construction — the property `assert_valid_codeobj` guarantees in Python.

use super::ast::{CodeObj, EvalMode, Expr, Stmt, Target};
use super::builtins;
use super::eval::Interpreter;
use super::parser;
use super::runtime::{py_error, PyError, PyExceptionKind, SyntaxDetail};
use odoo::prelude::*;
use once_cell::sync::Lazy;
use std::collections::HashSet;

// The wrapped modules of evaluation.py (`datetime`, `dateutil`, `json`,
// `time`) are constructor functions here (no module-level init in Rust).
pub use super::builtins::{dateutil_module, datetime_module, json_module, time_module};

/// Mock `__import__`, as called by cpython's import emulator inside
/// `timemodule.c` and friends. The Python version relies on `sys.modules`
/// (the `_ALLOWED_MODULES = ['_strptime', 'math', 'time']` are pre-imported);
/// the Rust interpreter has no module registry, so any import raises
/// `ImportError` with the same message.
pub fn _import(
    name: &str,
    _globals: Option<&Object>,
    _locals: Option<&Object>,
    _fromlist: Option<&[Value]>,
    _level: i32,
) -> PyError {
    py_error(
        PyExceptionKind::ImportError,
        format!("module {name} should be imported before calling safe_eval()"),
    )
}

/// Attributes whose access is forbidden (checked against `co_names` in
/// Python, against every identifier here): frames, code objects,
/// tracebacks, generators, coroutines.
pub const _UNSAFE_ATTRIBUTES: &[&str] = &[
    // Frames
    "f_builtins",
    "f_code",
    "f_globals",
    "f_locals",
    "f_generator",
    // Python 2 functions
    "func_code",
    "func_globals",
    // Code object
    "co_code",
    "_co_code_adaptive",
    // Method resolution order
    "mro",
    // Tracebacks
    "tb_frame",
    // Generators
    "gi_code",
    "gi_frame",
    "gi_yieldfrom",
    // Coroutines
    "cr_await",
    "cr_code",
    "cr_frame",
    // Coroutine generators
    "ag_await",
    "ag_code",
    "ag_frame",
];

/// opcodes which absolutely positively must not be usable in safe_eval,
/// explicitly subtracted from all sets of valid opcodes just in case.
pub const _BLACKLIST: &[&str] = &[
    // can't provide access to accessing arbitrary modules
    "IMPORT_STAR",
    "IMPORT_NAME",
    "IMPORT_FROM",
    // could allow replacing or updating core attributes on models & al
    "STORE_ATTR",
    "DELETE_ATTR",
    // no reason to allow this
    "STORE_GLOBAL",
    "DELETE_GLOBAL",
];

/// The CPython opcode names this port knows about; `to_opcodes` filters
/// against them. There are no bytecode numbers in Rust.
pub const OPCODE_NAMES: &[&str] = &[
    "POP_TOP", "ROT_TWO", "ROT_THREE", "ROT_FOUR", "DUP_TOP", "DUP_TOP_TWO", "LOAD_CONST",
    "RETURN_VALUE", "BUILD_LIST", "BUILD_MAP", "BUILD_TUPLE", "BUILD_SET", "BUILD_CONST_KEY_MAP",
    "LIST_EXTEND", "SET_UPDATE", "COPY", "SWAP", "RESUME", "RETURN_CONST", "TO_BOOL",
    "LOAD_SMALL_INT", "UNARY_POSITIVE", "UNARY_NEGATIVE", "UNARY_NOT", "UNARY_INVERT",
    "BINARY_OP", "BINARY_SUBSCR", "BINARY_SLICE", "INPLACE_OP", "BUILD_SLICE", "LIST_APPEND",
    "MAP_ADD", "SET_ADD", "COMPARE_OP", "IS_OP", "CONTAINS_OP", "DICT_MERGE", "DICT_UPDATE",
    "GEN_START", "POP_BLOCK", "POP_EXCEPT", "SETUP_LOOP", "SETUP_EXCEPT", "BREAK_LOOP",
    "CONTINUE_LOOP", "EXTENDED_ARG", "MAKE_FUNCTION", "SET_FUNCTION_ATTRIBUTE", "CALL_FUNCTION",
    "CALL_FUNCTION_KW", "CALL_FUNCTION_EX", "CALL_METHOD", "LOAD_METHOD", "GET_ITER", "FOR_ITER",
    "YIELD_VALUE", "JUMP_FORWARD", "JUMP_ABSOLUTE", "JUMP_BACKWARD", "JUMP_IF_FALSE_OR_POP",
    "JUMP_IF_TRUE_OR_POP", "POP_JUMP_IF_FALSE", "POP_JUMP_IF_TRUE", "SETUP_FINALLY",
    "END_FINALLY", "BEGIN_FINALLY", "CALL_FINALLY", "POP_FINALLY", "RAISE_VARARGS", "LOAD_NAME",
    "STORE_NAME", "DELETE_NAME", "LOAD_ATTR", "LOAD_FAST", "STORE_FAST", "DELETE_FAST",
    "UNPACK_SEQUENCE", "STORE_SUBSCR", "LOAD_GLOBAL", "RERAISE", "JUMP_IF_NOT_EXC_MATCH",
    "PUSH_NULL", "PRECALL", "CALL", "KW_NAMES", "POP_JUMP_FORWARD_IF_FALSE",
    "POP_JUMP_FORWARD_IF_TRUE", "POP_JUMP_BACKWARD_IF_FALSE", "POP_JUMP_BACKWARD_IF_TRUE",
    "POP_JUMP_FORWARD_IF_NONE", "POP_JUMP_BACKWARD_IF_NONE", "POP_JUMP_FORWARD_IF_NOT_NONE",
    "POP_JUMP_BACKWARD_IF_NOT_NONE", "CHECK_EXC_MATCH", "RETURN_GENERATOR", "PUSH_EXC_INFO",
    "NOP", "FORMAT_VALUE", "BUILD_STRING", "END_FOR", "LOAD_FAST_AND_CLEAR", "LOAD_FAST_CHECK",
    "POP_JUMP_IF_NOT_NONE", "POP_JUMP_IF_NONE", "CALL_INTRINSIC_1", "STORE_SLICE", "CALL_KW",
    "LOAD_FAST_LOAD_FAST", "STORE_FAST_STORE_FAST", "STORE_FAST_LOAD_FAST", "CONVERT_VALUE",
    "FORMAT_SIMPLE", "FORMAT_WITH_SPEC", "LOAD_FAST_BORROW",
    "LOAD_FAST_BORROW_LOAD_FAST_BORROW", "POP_ITER", "JUMP_BACKWARD_NO_INTERRUPT",
    "LOAD_COMMON_CONSTANT", "NOT_TAKEN", "GET_AWAITABLE", "SEND", "LOAD_BUILD_CLASS",
    "IMPORT_NAME", "IMPORT_FROM", "IMPORT_STAR", "STORE_ATTR", "DELETE_ATTR", "STORE_GLOBAL",
    "DELETE_GLOBAL", "DELETE_SUBSCR", "MATCH_CLASS", "MATCH_MAPPING", "STORE_DEREF",
    "SETUP_WITH", "WITH_EXCEPT_START", "LOAD_ASSERTION_ERROR",
];

/// `to_opcodes(opnames)`: the opcode *names* of `opnames` that are real
/// CPython opcodes (the Rust port has no bytecode numbers to yield).
pub fn to_opcodes<'a>(opnames: &[&'a str]) -> Vec<&'a str> {
    opnames
        .iter()
        .filter(|x| OPCODE_NAMES.contains(&**x))
        .copied()
        .collect()
}

fn opcode_set(names: &[&'static str]) -> HashSet<&'static str> {
    to_opcodes(names).into_iter().collect()
}

/// `_CONST_OPCODES`: opcodes necessary to build literal values.
pub static _CONST_OPCODES: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    let mut set = opcode_set(&[
        "POP_TOP", "ROT_TWO", "ROT_THREE", "ROT_FOUR", "DUP_TOP", "DUP_TOP_TWO", "LOAD_CONST",
        "RETURN_VALUE", "BUILD_LIST", "BUILD_MAP", "BUILD_TUPLE", "BUILD_SET",
        "BUILD_CONST_KEY_MAP", "LIST_EXTEND", "SET_UPDATE", "COPY", "SWAP", "RESUME",
        "RETURN_CONST", "TO_BOOL", "LOAD_SMALL_INT",
    ]);
    for x in _BLACKLIST {
        set.remove(*x);
    }
    set
});

/// operations which are both binary and inplace, same order as in doc'
const _OPERATIONS: &[&str] = &[
    "POWER", "MULTIPLY", "FLOOR_DIVIDE", "TRUE_DIVIDE", "MODULO", "ADD", "SUBTRACT", "LSHIFT",
    "RSHIFT", "AND", "XOR", "OR",
];

/// `_EXPR_OPCODES`: operations on literal values.
pub static _EXPR_OPCODES: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    let mut set = _CONST_OPCODES.clone();
    let mut extra: Vec<&'static str> = vec![
        "UNARY_POSITIVE", "UNARY_NEGATIVE", "UNARY_NOT", "UNARY_INVERT", "BINARY_SUBSCR",
        "BUILD_SLICE", "LIST_APPEND", "MAP_ADD", "SET_ADD", "COMPARE_OP", "IS_OP",
        "CONTAINS_OP", "DICT_MERGE", "DICT_UPDATE", "GEN_START", "BINARY_OP", "BINARY_SLICE",
    ];
    // one representative opcode for the whole INPLACE_* family (the AST maps
    // in-place operators to BINARY_OP, like Python 3.11+)
    extra.push("INPLACE_OP");
    let _ = _OPERATIONS;
    set.extend(opcode_set(&extra));
    for x in _BLACKLIST {
        set.remove(*x);
    }
    set
});

/// `_SAFE_OPCODES`: everything an evaluated program may run.
pub static _SAFE_OPCODES: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    let mut set = _EXPR_OPCODES.clone();
    set.extend(opcode_set(&[
        "POP_BLOCK", "POP_EXCEPT", "SETUP_LOOP", "SETUP_EXCEPT", "BREAK_LOOP", "CONTINUE_LOOP",
        "EXTENDED_ARG", "MAKE_FUNCTION", "SET_FUNCTION_ATTRIBUTE", "CALL_FUNCTION",
        "CALL_FUNCTION_KW", "CALL_FUNCTION_EX", "CALL_METHOD", "LOAD_METHOD", "GET_ITER",
        "FOR_ITER", "YIELD_VALUE", "JUMP_FORWARD", "JUMP_ABSOLUTE", "JUMP_BACKWARD",
        "JUMP_IF_FALSE_OR_POP", "JUMP_IF_TRUE_OR_POP", "POP_JUMP_IF_FALSE", "POP_JUMP_IF_TRUE",
        "SETUP_FINALLY", "END_FINALLY", "BEGIN_FINALLY", "CALL_FINALLY", "POP_FINALLY",
        "RAISE_VARARGS", "LOAD_NAME", "STORE_NAME", "DELETE_NAME", "LOAD_ATTR", "LOAD_FAST",
        "STORE_FAST", "DELETE_FAST", "UNPACK_SEQUENCE", "STORE_SUBSCR", "LOAD_GLOBAL",
        "RERAISE", "JUMP_IF_NOT_EXC_MATCH", "PUSH_NULL", "PRECALL", "CALL", "KW_NAMES",
        "POP_JUMP_FORWARD_IF_FALSE", "POP_JUMP_FORWARD_IF_TRUE", "POP_JUMP_BACKWARD_IF_FALSE",
        "POP_JUMP_BACKWARD_IF_TRUE", "POP_JUMP_FORWARD_IF_NONE", "POP_JUMP_BACKWARD_IF_NONE",
        "POP_JUMP_FORWARD_IF_NOT_NONE", "POP_JUMP_BACKWARD_IF_NOT_NONE", "CHECK_EXC_MATCH",
        "RETURN_GENERATOR", "PUSH_EXC_INFO", "NOP", "FORMAT_VALUE", "BUILD_STRING", "END_FOR",
        "LOAD_FAST_AND_CLEAR", "LOAD_FAST_CHECK", "POP_JUMP_IF_NOT_NONE", "POP_JUMP_IF_NONE",
        "CALL_INTRINSIC_1", "STORE_SLICE", "CALL_KW", "LOAD_FAST_LOAD_FAST",
        "STORE_FAST_STORE_FAST", "STORE_FAST_LOAD_FAST", "CONVERT_VALUE", "FORMAT_SIMPLE",
        "FORMAT_WITH_SPEC", "LOAD_FAST_BORROW", "LOAD_FAST_BORROW_LOAD_FAST_BORROW",
        "POP_ITER", "JUMP_BACKWARD_NO_INTERRUPT", "LOAD_COMMON_CONSTANT", "NOT_TAKEN",
        "LOAD_ASSERTION_ERROR",
    ]));
    for x in _BLACKLIST {
        set.remove(*x);
    }
    set
});

/// The bytecode whitelist a code object is validated against: `Const`
/// (literal values only, for `const_eval`), `Expr`, or `Safe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllowedCodes {
    Const,
    Expr,
    Safe,
}

impl AllowedCodes {
    fn set(self) -> &'static HashSet<&'static str> {
        match self {
            AllowedCodes::Const => &_CONST_OPCODES,
            AllowedCodes::Expr => &_EXPR_OPCODES,
            AllowedCodes::Safe => &_SAFE_OPCODES,
        }
    }
}

/// `_BUBBLEUP_EXCEPTIONS`: exceptions that propagate out of `safe_eval`
/// unwrapped. The `odoo.exceptions` user errors only arise from Rust-side
/// callables and are carried as `OdooError`s (never wrapped here);
/// `ZeroDivisionError` is raised by the interpreter itself.
pub const _BUBBLEUP_EXCEPTIONS: &[PyExceptionKind] = &[PyExceptionKind::ZeroDivisionError];

/// `assert_no_dunder_name(code_obj, expr)`: no name containing two
/// underscores and no `_UNSAFE_ATTRIBUTES` entry may appear in the code
/// (as an identifier, attribute name, function name or parameter).
pub fn assert_no_dunder_name(code_obj: &CodeObj, expr: &str) -> Result<(), PyError> {
    for name in &code_obj.names {
        if name.contains("__") || _UNSAFE_ATTRIBUTES.contains(&name.as_str()) {
            return Err(py_error(
                PyExceptionKind::NameError,
                format!("Access to forbidden name {name:?} ({expr:?})"),
            ));
        }
    }
    Ok(())
}

/// `assert_valid_codeobj(allowed_codes, code_obj, expr)`: every construct of
/// the parsed program must map to opcodes within `allowed_codes`. Lambdas and
/// nested functions are covered by the same AST walk (Python recurses into
/// nested code objects).
pub fn assert_valid_codeobj(
    allowed_codes: AllowedCodes,
    code_obj: &CodeObj,
    expr: &str,
) -> Result<(), PyError> {
    assert_no_dunder_name(code_obj, expr)?;
    let allowed = allowed_codes.set();
    let mut forbidden: Vec<&'static str> = Vec::new();
    if let Some(e) = &code_obj.expression {
        check_expr(allowed, e, &mut forbidden);
    }
    for stmt in &code_obj.body {
        check_stmt(allowed, stmt, &mut forbidden);
    }
    forbidden.sort_unstable();
    forbidden.dedup();
    if !forbidden.is_empty() {
        return Err(py_error(
            PyExceptionKind::ValueError,
            format!("forbidden opcode(s) in {expr:?}: {}", forbidden.join(", ")),
        ));
    }
    Ok(())
}

fn forbid(
    allowed: &HashSet<&'static str>,
    names: &'static [&'static str],
    out: &mut Vec<&'static str>,
) {
    for name in names {
        if !allowed.contains(name) {
            out.push(name);
        }
    }
}

fn check_expr(allowed: &HashSet<&'static str>, e: &Expr, out: &mut Vec<&'static str>) {
    forbid(allowed, e.opcode_names(), out);
    match e {
        Expr::Constant(_) | Expr::Name(_) => {}
        Expr::Tuple(es) | Expr::List(es) | Expr::Set(es) => {
            es.iter().for_each(|x| check_expr(allowed, x, out))
        }
        Expr::Dict { keys, values } => {
            keys.iter().flatten().for_each(|k| check_expr(allowed, k, out));
            values.iter().for_each(|v| check_expr(allowed, v, out));
        }
        Expr::BinOp { left, right, .. } => {
            check_expr(allowed, left, out);
            check_expr(allowed, right, out);
        }
        Expr::UnaryOp { operand, .. } => check_expr(allowed, operand, out),
        Expr::BoolOp { values, .. } => values.iter().for_each(|v| check_expr(allowed, v, out)),
        Expr::Compare { left, comparators, .. } => {
            check_expr(allowed, left, out);
            comparators.iter().for_each(|v| check_expr(allowed, v, out));
        }
        Expr::IfExp { test, body, orelse } => {
            check_expr(allowed, test, out);
            check_expr(allowed, body, out);
            check_expr(allowed, orelse, out);
        }
        Expr::Lambda { params, body } => {
            params.defaults.iter().for_each(|(_, d)| check_expr(allowed, d, out));
            check_expr(allowed, body, out);
        }
        Expr::Call { func, args, keywords } => {
            check_expr(allowed, func, out);
            args.iter().for_each(|a| check_expr(allowed, a, out));
            keywords.iter().for_each(|k| check_expr(allowed, &k.value, out));
        }
        Expr::Starred(v) | Expr::Await(v) => check_expr(allowed, v, out),
        Expr::Attribute { value, .. } => check_expr(allowed, value, out),
        Expr::Subscript { value, slice } => {
            check_expr(allowed, value, out);
            check_expr(allowed, slice, out);
        }
        Expr::Slice { lower, upper, step } => {
            lower.iter().for_each(|x| check_expr(allowed, x, out));
            upper.iter().for_each(|x| check_expr(allowed, x, out));
            step.iter().for_each(|x| check_expr(allowed, x, out));
        }
        Expr::ListComp { elt, generators }
        | Expr::SetComp { elt, generators }
        | Expr::GeneratorExp { elt, generators } => {
            check_expr(allowed, elt, out);
            generators
                .iter()
                .for_each(|g| check_comprehension(allowed, g, out));
        }
        Expr::DictComp { key, value, generators } => {
            check_expr(allowed, key, out);
            check_expr(allowed, value, out);
            generators
                .iter()
                .for_each(|g| check_comprehension(allowed, g, out));
        }
        Expr::JoinedStr { parts } => parts.iter().for_each(|p| match p {
            super::ast::JStrPart::Literal(_) => {}
            super::ast::JStrPart::Value(v) => check_expr(allowed, &v.value, out),
        }),
        Expr::NamedExpr { target, value } => {
            check_expr(allowed, target, out);
            check_expr(allowed, value, out);
        }
        Expr::Yield(v) => {
            if let Some(v) = v {
                check_expr(allowed, v, out);
            }
        }
    }
}

fn check_comprehension(
    allowed: &HashSet<&'static str>,
    g: &super::ast::Comprehension,
    out: &mut Vec<&'static str>,
) {
    check_target(allowed, &g.target, out);
    check_expr(allowed, &g.iter, out);
    g.ifs.iter().for_each(|i| check_expr(allowed, i, out));
}

fn check_target(allowed: &HashSet<&'static str>, t: &Target, out: &mut Vec<&'static str>) {
    match t {
        Target::Name(_) => {}
        Target::Tuple(parts) => parts.iter().for_each(|p| check_target(allowed, p, out)),
        Target::Starred(inner) => check_target(allowed, inner, out),
        Target::Subscript { obj, index } => {
            check_expr(allowed, obj, out);
            check_expr(allowed, index, out);
        }
        Target::Attribute { obj, .. } => check_expr(allowed, obj, out),
    }
}

fn check_stmt(allowed: &HashSet<&'static str>, s: &Stmt, out: &mut Vec<&'static str>) {
    forbid(allowed, s.opcode_names(), out);
    // `del d[k]` compiles to DELETE_SUBSCR, which the whitelist does not allow
    if let Stmt::Delete { targets } = s {
        for t in targets {
            if matches!(t, Target::Subscript { .. }) && !allowed.contains("DELETE_SUBSCR") {
                out.push("DELETE_SUBSCR");
            }
        }
    }
    match s {
        Stmt::Expr(e) => check_expr(allowed, e, out),
        Stmt::Assign { targets, value } => {
            targets.iter().for_each(|t| check_target(allowed, t, out));
            check_expr(allowed, value, out);
        }
        Stmt::AugAssign { target, value, .. } => {
            check_target(allowed, target, out);
            check_expr(allowed, value, out);
        }
        Stmt::Return(e) => {
            if let Some(e) = e {
                check_expr(allowed, e, out);
            }
        }
        Stmt::If { test, body, orelse } => {
            check_expr(allowed, test, out);
            body.iter().for_each(|x| check_stmt(allowed, x, out));
            orelse.iter().for_each(|x| check_stmt(allowed, x, out));
        }
        Stmt::While { test, body, orelse } => {
            check_expr(allowed, test, out);
            body.iter().for_each(|x| check_stmt(allowed, x, out));
            orelse.iter().for_each(|x| check_stmt(allowed, x, out));
        }
        Stmt::For { target, iter, body, orelse } => {
            check_target(allowed, target, out);
            check_expr(allowed, iter, out);
            body.iter().for_each(|x| check_stmt(allowed, x, out));
            orelse.iter().for_each(|x| check_stmt(allowed, x, out));
        }
        Stmt::Break | Stmt::Continue | Stmt::Pass => {}
        Stmt::FunctionDef(f) | Stmt::AsyncFunctionDef(f) => {
            f.decorators.iter().for_each(|d| check_expr(allowed, d, out));
            f.params
                .defaults
                .iter()
                .for_each(|(_, d)| check_expr(allowed, d, out));
            f.body.iter().for_each(|x| check_stmt(allowed, x, out));
            if let Some(e) = &f.lambda_expr {
                check_expr(allowed, e, out);
            }
        }
        Stmt::ClassDef { body, .. } => body.iter().for_each(|x| check_stmt(allowed, x, out)),
        Stmt::Raise { exc, cause } => {
            exc.iter().for_each(|e| check_expr(allowed, e, out));
            cause.iter().for_each(|e| check_expr(allowed, e, out));
        }
        Stmt::Try { body, handlers, orelse, finalbody } => {
            body.iter().for_each(|x| check_stmt(allowed, x, out));
            handlers.iter().for_each(|h| {
                h.type_.iter().for_each(|t| check_expr(allowed, t, out));
                h.body.iter().for_each(|x| check_stmt(allowed, x, out));
            });
            orelse.iter().for_each(|x| check_stmt(allowed, x, out));
            finalbody.iter().for_each(|x| check_stmt(allowed, x, out));
        }
        Stmt::Assert { test, msg } => {
            check_expr(allowed, test, out);
            msg.iter().for_each(|m| check_expr(allowed, m, out));
        }
        Stmt::Delete { targets } => targets.iter().for_each(|t| check_target(allowed, t, out)),
        Stmt::Import { .. } | Stmt::GlobalLike { .. } | Stmt::With { .. } => {}
        Stmt::Unsupported { .. } => {}
    }
}

/// `compile_codeobj(expr, filename='<unknown>', mode='eval')`: parse the
/// expression or statement block into a code object stand-in.
///
/// `to_opcodes` / the bytecode numbers of the Python version have no
/// counterpart: the whitelist is enforced structurally by the parser plus
/// [`assert_valid_codeobj`].
pub fn compile_codeobj(expr: &str, filename: &str, mode: EvalMode) -> Result<CodeObj, PyError> {
    match parser::parse(expr, filename, mode) {
        Ok(code) => Ok(code),
        Err(e) => Err(odoo_error_to_syntax(expr, filename, e)),
    }
}

/// Convert a parser error into a `SyntaxError`-shaped PyError with the
/// `(filename, lineno, offset, error_line)` detail `test_python_expr` reads.
fn odoo_error_to_syntax(source: &str, filename: &str, e: OdooError) -> PyError {
    let message = e.to_string();
    // our syntax errors look like "invalid syntax (file.py, line 3)"
    let mut lineno = 1u32;
    if let Some(idx) = message.rfind("line ") {
        let rest = &message[idx + 5..];
        let digits: String = rest
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(n) = digits.parse::<u32>() {
            lineno = n;
        }
    }
    let error_line = source
        .lines()
        .nth(lineno.saturating_sub(1) as usize)
        .unwrap_or("")
        .to_string();
    PyError {
        kind: PyExceptionKind::SyntaxError,
        message,
        args: Vec::new(),
        syntax: Some(SyntaxDetail {
            filename: filename.to_string(),
            lineno,
            offset: 1,
            error_line,
        }),
    }
}

/// `const_eval(expression) -> value`
///
/// Safe Python constant evaluation. Evaluates a string that contains an
/// expression describing a Python constant. Strings that are not valid
/// Python expressions or that contain other code besides the constant raise
/// ValueError.
///
/// ```python
/// >>> const_eval("10")
/// 10
/// >>> const_eval("[1,2, (3,4), {'foo':'bar'}]")
/// [1, 2, (3, 4), {'foo': 'bar'}]
/// >>> const_eval("1+2")   # ValueError: forbidden opcode(s) in '1+2': BINARY_OP
/// ```
pub fn const_eval(expr: &str) -> OdooResult<Value> {
    let c = compile_codeobj(expr, "<unknown>", EvalMode::Eval)?;
    assert_valid_codeobj(AllowedCodes::Const, &c, expr)?;
    let mut interp = Interpreter::new(Object::new(), expr.to_string(), "<unknown>".to_string());
    interp.run(&c).map_err(PyError::into_odoo)
}

/// `safe_eval(expr, /, context=None, *, mode="eval", filename=None)`
///
/// System-restricted Python expression evaluation.
///
/// * `expr` — the Python expression (or block, if `mode='exec'`) to evaluate
/// * `context` — namespace available to the expression; this dict is mutated
///   with any variable created during evaluation
/// * `mode` — `"eval"` or `"exec"`
/// * `filename` — optional pseudo-filename shown in error reports
///
/// Raises: a `SyntaxError`-shaped error for invalid Python, a `NameError`
/// message for forbidden names, a `ValueError` message for forbidden
/// constructs; runtime failures are reported as
/// `ValueError('%r while evaluating\n%r')` like the Python source, except
/// `_BUBBLEUP_EXCEPTIONS` which propagate unwrapped.
pub fn safe_eval(
    expr: &str,
    context: Option<&mut Object>,
    mode: &str,
    filename: Option<&str>,
) -> OdooResult<Value> {
    let mode = EvalMode::parse(mode).ok_or_else(|| {
        OdooError::internal(format!(
            "compile() arg 3 must be 'eval' or 'exec', got {mode:?}"
        ))
    })?;
    let filename = filename.unwrap_or("<unknown>").to_string();
    check_values(context.as_deref())?;

    let c = compile_codeobj(expr, &filename, mode)?;
    assert_valid_codeobj(AllowedCodes::Safe, &c, expr)?;

    let globals = context.as_deref().cloned().unwrap_or_default();
    let mut interp = Interpreter::new(globals, expr.to_string(), filename);
    match interp.run(&c) {
        Ok(v) => {
            // the `finally` block of safe_eval: context.update(globals_dict)
            if let Some(ctx) = context {
                for (k, v) in interp.writeback() {
                    ctx.insert(k, v);
                }
            }
            Ok(v)
        }
        Err(e) => Err(py_error_to_odoo(e, expr)),
    }
}

/// Convert an evaluation failure the way `safe_eval`'s except blocks do:
/// `_BUBBLEUP_EXCEPTIONS` propagate unwrapped, everything else becomes
/// `ValueError('%r while evaluating\n%r')`.
fn py_error_to_odoo(e: PyError, expr: &str) -> OdooError {
    if _BUBBLEUP_EXCEPTIONS.contains(&e.kind) {
        return OdooError::internal(e.message);
    }
    OdooError::internal(format!("{} while evaluating\n{expr:?}", e.repr()))
}

/// `test_python_expr(expr, mode="eval")`: compile and validate; `None` on
/// success (Python returns `False`), the error message otherwise.
pub fn test_python_expr(expr: &str, mode: &str) -> Option<String> {
    let mode = EvalMode::parse(mode)?;
    let result = (|| -> Result<(), PyError> {
        let c = compile_codeobj(expr, "<unknown>", mode)?;
        assert_valid_codeobj(AllowedCodes::Safe, &c, expr)
    })();
    match result {
        Ok(()) => None,
        Err(err) => {
            if let Some(syntax) = &err.syntax {
                Some(format!(
                    "{} : {} at line {}\n{}",
                    err.kind.name(),
                    strip_position(&err.message),
                    syntax.lineno,
                    syntax.error_line
                ))
            } else {
                Some(err.message)
            }
        }
    }
}

fn strip_position(message: &str) -> String {
    // drop the " (file.py, line N)" suffix our syntax errors carry
    match message.find(" (") {
        Some(idx) if message.ends_with(')') => message[..idx].to_string(),
        _ => message.to_string(),
    }
}

/// `check_values(d)`: reject unsafe values in the evaluation context.
///
/// Python refuses `types.ModuleType` values (a module object exposes
/// everything). The Rust interpreter has no module objects — wrapped modules
/// produced by [`wrap_module`] are the allowed stand-ins — so there is
/// nothing to reject on plain `Value`s.
pub fn check_values(_d: Option<&Object>) -> OdooResult<()> {
    Ok(())
}

/// `wrap_module(module, attributes)`: build a module-like value exposing only
/// the whitelisted attributes. Python wraps the live module object; Rust
/// takes the module name and its (already whitelisted) attribute values.
pub fn wrap_module(module: &str, attributes: &[(&str, Value)]) -> Value {
    builtins::wrap_module(module, "(built-in)", attributes)
}

// The JSON-encoder safety checker (`_SafeChecker`), the qualified-name
// whitelist (`_SafeWhitelist`), `safe_transform`/`safe_checker` and the
// `sys.monitoring` plumbing of `runtime.py` have no Rust counterpart: every
// value in the interpreter is a plain `Value` and every callable is
// whitelisted by construction (see `runtime.rs`). Nothing to port for them.
