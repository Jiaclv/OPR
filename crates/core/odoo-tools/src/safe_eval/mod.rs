//! Port of `odoo/tools/safe_eval/__init__.py` (unit: tools-c).
//!
//! safe_eval — restricted evaluation of untrusted Python expressions.
//!
//! Python implements the restriction with the CPython compiler and a bytecode
//! whitelist (see `evaluation.py`); the Rust port embeds a "Python subset"
//! interpreter (lexer + parser + evaluator) whose accepted grammar is exactly
//! the whitelist: what CPython rejects (`__import__`, dunder names,
//! `_UNSAFE_ATTRIBUTES`, forbidden opcodes, ...) this interpreter rejects with
//! the same error kinds and messages.
//!
//! Layout (one Rust file per Python file, plus the interpreter):
//! - [`evaluation`] — `safe_eval`, `const_eval`, `check_values`, `wrap_module`,
//!   `compile_codeobj`, `assert_valid_codeobj` (ports `evaluation.py`)
//! - [`runtime`] — `unsafe_policy`, `UnsafePolicy`, `UnsafeError`,
//!   `handle_unsafe_error`, `safe_call` (ports `runtime.py`)
//! - [`expression`] — `expr_eval` (ports `expression.py`)
//! - [`lexer`], [`parser`], [`ast`], [`eval`], [`ops`], [`builtins`] — the
//!   Python-subset interpreter that replaces the bytecode machinery
//!
//! # Callable values
//!
//! `Value` has no callable variant. Lambdas, `def`s, bound methods and
//! whitelisted builtins are represented as *marked* `Value::Object`s carrying
//! an internal handle:
//! - `{"__odoo_builtin__": "<qualified name>"}` — a whitelisted builtin or
//!   class (`str`, `abs`, `datetime.datetime`, `Exception`, ...), dispatched
//!   through the static registry in [`builtins`];
//! - `{"__odoo_function__": <index>}` — a function defined by the evaluated
//!   code, dispatched through the [`eval::Interpreter`] function table;
//! - `{"__odoo_method__": [<receiver>, "<method id>"]}` — a bound method.
//!
//! A forged marker can only reach functions that are already in the table or
//! in the builtin registry (all whitelisted), so it grants nothing beyond
//! direct name access. Real Python callables cannot be smuggled in through the
//! evaluation context, because any unknown object is a plain `Value` and
//! calling it raises `TypeError`.

pub mod ast;
pub mod builtins;
pub mod eval;
pub mod expression;
pub mod lexer;
pub mod ops;
pub mod parser;
pub mod runtime;

pub mod evaluation;

#[cfg(test)]
mod tests;

pub use evaluation::{
    assert_no_dunder_name, assert_valid_codeobj, check_values, compile_codeobj, const_eval,
    datetime_module, dateutil_module, json_module, safe_eval, test_python_expr, time_module,
    to_opcodes, wrap_module, _BUBBLEUP_EXCEPTIONS, _UNSAFE_ATTRIBUTES,
};
pub use builtins::builtins;
pub use expression::expr_eval;
pub use runtime::{
    handle_unsafe_error, safe_call, unsafe_policy, PyExceptionKind, PyError, UnsafePolicy,
};
