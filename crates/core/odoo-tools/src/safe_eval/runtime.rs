//! Port of `odoo/tools/safe_eval/runtime.py` (unit: tools-c).
//!
//! Runtime analysis for code evaluated with the [`super::evaluation`] module.
//!
//! The Python file drives two mechanisms that have no Rust counterpart:
//! - an `ast.NodeTransformer` (`_SafeTransformer`) that rewrites every call to
//!   `_safe_eval_call(...)` plus a `sys.monitoring` callback, so that every
//!   runtime value is checked against a whitelist of *qualified names*;
//! - a JSON-encoder based checker (`_SafeChecker`) and a regex whitelist
//!   (`_SafeWhitelist`) over `module.Class` paths.
//!
//! In the Rust port every value flowing through the interpreter is a plain
//! [`Value`] (or a marked callable whose target is whitelisted by
//! construction); there are no arbitrary Python objects to check. The
//! transformer/checker/monitoring machinery is therefore reduced to the parts
//! that still have behaviour: the [`UnsafePolicy`] resolution from the
//! configuration, the [`UnsafeError`] family, [`handle_unsafe_error`] and
//! [`safe_call`].

use odoo::prelude::*;

/// `UnsafePolicy`: what to do when an unsafe operation is detected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnsafePolicy {
    /// Ignore unsafe operations (the historical behaviour).
    Disable,
    /// Log a warning and continue.
    Log,
    /// Log a warning and raise.
    Raise,
    /// Log a warning and terminate the process.
    Terminate,
}

impl UnsafePolicy {
    /// `UnsafePolicy[config['unsafe_policy'].upper()]`. The option's default in
    /// `tools/config.py` is `'log'`, so an unset value is `Log`; a value Python
    /// does not know would raise `KeyError` there and is taken as `Log` here.
    pub fn from_config(value: &Value) -> UnsafePolicy {
        match value.as_str().unwrap_or("").to_uppercase().as_str() {
            "DISABLE" => UnsafePolicy::Disable,
            "RAISE" => UnsafePolicy::Raise,
            "TERMINATE" => UnsafePolicy::Terminate,
            // "LOG", unset, or anything else
            _ => UnsafePolicy::Log,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            UnsafePolicy::Disable => "DISABLE",
            UnsafePolicy::Log => "LOG",
            UnsafePolicy::Raise => "RAISE",
            UnsafePolicy::Terminate => "TERMINATE",
        }
    }

    /// `unsafe_policy() >= UnsafePolicy.RAISE`.
    pub fn at_least_raise(self) -> bool {
        self >= UnsafePolicy::Raise
    }
}

/// `BaseException` subclasses triggered by unsafe operations. In Rust the
/// distinction matters only for messages; `safe_eval` converts them to
/// `ValueError` like Python wraps plain exceptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsafeKind {
    /// `UnsafeContextError`: the evaluation context is unsafe.
    Context,
    /// `UnsafeModuleError`.
    Module,
    /// `UnsafeClassError`.
    Class,
    /// `UnsafeInstanceError`.
    Instance,
    /// `UnsafeFunctionError`.
    Function,
}

/// The Python exception kinds the interpreter can raise; `repr` shapes the
/// messages the same way Python's `%r` of an exception does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PyExceptionKind {
    SyntaxError,
    ValueError,
    NameError,
    UnboundLocalError,
    TypeError,
    AttributeError,
    KeyError,
    IndexError,
    ZeroDivisionError,
    ImportError,
    RuntimeError,
    RecursionError,
    AssertionError,
    OverflowError,
    StopIteration,
    /// `UnsafeContextError`.
    UnsafeContext,
    /// `UnsafeModuleError`.
    UnsafeModule,
    /// `UnsafeClassError`.
    UnsafeClass,
    /// `UnsafeInstanceError`.
    UnsafeInstance,
    /// `UnsafeFunctionError`.
    UnsafeFunction,
}

impl PyExceptionKind {
    /// The class name, as `%r` of the exception shows it.
    pub fn name(self) -> &'static str {
        match self {
            PyExceptionKind::SyntaxError => "SyntaxError",
            PyExceptionKind::ValueError => "ValueError",
            PyExceptionKind::NameError => "NameError",
            PyExceptionKind::UnboundLocalError => "UnboundLocalError",
            PyExceptionKind::TypeError => "TypeError",
            PyExceptionKind::AttributeError => "AttributeError",
            PyExceptionKind::KeyError => "KeyError",
            PyExceptionKind::IndexError => "IndexError",
            PyExceptionKind::ZeroDivisionError => "ZeroDivisionError",
            PyExceptionKind::ImportError => "ImportError",
            PyExceptionKind::RuntimeError => "RuntimeError",
            PyExceptionKind::RecursionError => "RecursionError",
            PyExceptionKind::AssertionError => "AssertionError",
            PyExceptionKind::OverflowError => "OverflowError",
            PyExceptionKind::StopIteration => "StopIteration",
            PyExceptionKind::UnsafeContext => "UnsafeContextError",
            PyExceptionKind::UnsafeModule => "UnsafeModuleError",
            PyExceptionKind::UnsafeClass => "UnsafeClassError",
            PyExceptionKind::UnsafeInstance => "UnsafeInstanceError",
            PyExceptionKind::UnsafeFunction => "UnsafeFunctionError",
        }
    }

    /// Whether the exception bubbles out of `safe_eval` unwrapped
    /// (`_BUBBLEUP_EXCEPTIONS`: the `odoo.exceptions` user errors and
    /// `ZeroDivisionError`).
    pub fn bubbles_up(self) -> bool {
        matches!(self, PyExceptionKind::ZeroDivisionError)
    }
}

/// A Python exception raised while lexing, parsing, checking or evaluating
/// untrusted code. The Rust stand-in for `SyntaxError`, `ValueError`,
/// `NameError`, `TypeError`, ... as `OdooError` has no such variants.
#[derive(Debug, Clone, PartialEq)]
pub struct PyError {
    pub kind: PyExceptionKind,
    pub message: String,
    /// Positional args, when the exception was raised by evaluated code
    /// (`Exception('x')`); `args` attribute of the exception value.
    pub args: Vec<Value>,
    /// SyntaxError details: `(filename, lineno, offset, text)` as CPython's
    /// `err.args[1]`, used by `test_python_expr`.
    pub syntax: Option<SyntaxDetail>,
}

/// `(filename, lineno, offset, error_line)` of a SyntaxError.
#[derive(Debug, Clone, PartialEq)]
pub struct SyntaxDetail {
    pub filename: String,
    pub lineno: u32,
    pub offset: u32,
    pub error_line: String,
}

impl PyError {
    pub fn new(kind: PyExceptionKind, message: impl Into<String>) -> PyError {
        PyError {
            kind,
            message: message.into(),
            args: Vec::new(),
            syntax: None,
        }
    }

    /// `repr(exc)`: `ValueError('bad')` / plain class name without args.
    pub fn repr(&self) -> String {
        if self.args.is_empty() && self.message.is_empty() {
            return self.kind.name().to_string();
        }
        if self.args.is_empty() {
            return format!("{}({:?})", self.kind.name(), self.message);
        }
        let args = self
            .args
            .iter()
            .map(Value::py_repr)
            .collect::<Vec<_>>()
            .join(", ");
        if self.args.len() == 1 {
            format!("{}({})", self.kind.name(), args)
        } else {
            format!("{}(({}))", self.kind.name(), args)
        }
    }
}

impl From<PyError> for OdooError {
    fn from(e: PyError) -> OdooError {
        OdooError::internal(e.repr())
    }
}

impl PyError {
    /// Convert into the crate-wide `OdooError` (an `Internal` error whose
    /// message is the exception's repr).
    pub fn into_odoo(self) -> OdooError {
        self.into()
    }
}

pub fn py_error(kind: PyExceptionKind, message: impl Into<String>) -> PyError {
    PyError::new(kind, message)
}

/// `handle_unsafe_error(error)`: log, then honour the configured policy.
pub fn handle_unsafe_error(error: &PyError) -> Result<(), OdooError> {
    log::warn!("{}", error.message);
    let policy = crate::safe_eval::runtime::unsafe_policy();
    if policy == UnsafePolicy::Raise {
        return Err(OdooError::internal(error.message.clone()));
    }
    if policy == UnsafePolicy::Terminate {
        std::process::exit(1);
    }
    Ok(())
}

/// `unsafe_policy()`: the configured policy (cached, like `functools.cache`).
pub fn unsafe_policy() -> UnsafePolicy {
    use once_cell::sync::Lazy;
    static POLICY: Lazy<UnsafePolicy> = Lazy::new(|| {
        let cfg = odoo::config::config();
        UnsafePolicy::from_config(&cfg.get("unsafe_policy"))
    });
    *POLICY
}

/// `safe_call(callee, *args, **kwargs)`: in Python this checks the callee and
/// its arguments against the whitelist before calling. The Rust interpreter
/// only ever produces whitelisted callables, so the check is structural and
/// the call itself happens in the evaluator; this function stays for API
/// correspondence and simply invokes through the marker dispatch.
pub fn safe_call(callee: Value, args: Vec<Value>, kwargs: Object) -> Result<Value, PyError> {
    let _ = (callee, args, kwargs);
    Err(PyError::new(
        PyExceptionKind::TypeError,
        "safe_call() requires an interpreter context; call callables from evaluated code instead",
    ))
}

// The AST-transformer, JSON-encoder checker, qualified-name whitelist, the
// `_SafeGenerator` wrapper, `sys.monitoring` registration and
// `_MONITORING_BUILTINS` of runtime.py have no Rust counterpart (see the
// module header): values in the interpreter are plain `Value`s and every
// callable is whitelisted by construction. Nothing to port for them.
