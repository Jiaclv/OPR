//! Evaluator of the Python subset accepted by `safe_eval` (unit: tools-c).
//!
//! This is the Rust counterpart of CPython's bytecode evaluator for the
//! constructs whose opcodes are in `_SAFE_OPCODES` (see `evaluation.py`):
//! name resolution (globals → the `_BUILTINS` whitelist), statements with
//! `STORE_NAME`/`STORE_FAST`/`STORE_SUBSCR` semantics, calls through
//! *marked* `Value::Object` callables (see the module docs of
//! `safe_eval`), attribute access restricted to whitelisted
//! methods/attributes, and Python exception semantics.
//!
//! One structural deviation from Python: `Value` is a tree, not a graph of
//! mutable objects, so variable reads copy. Item assignment and mutating
//! method calls (`d['x'] = 1`, `lst.append(2)`) therefore write back through
//! the *name path* of their receiver (`lvalue_path`), which keeps the common
//! patterns correct while two names aliasing the same list stay independent
//! (recorded in the unit status file).

use super::ast::*;
use super::builtins;
use super::runtime::{py_error, PyError, PyExceptionKind};
use odoo::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub use super::builtins::{get_iter, PyIter};

// ---- marker keys of callable / tagged values (internal, never produced by
// ---- evaluated code: identifiers containing "__" are rejected at check time)

pub const M_BUILTIN: &str = "__odoo_builtin__";
pub const M_FUNCTION: &str = "__odoo_function__";
pub const M_METHOD: &str = "__odoo_method__";
pub const M_MODULE: &str = "__odoo_module__";
pub const M_MODULE_REPR: &str = "__odoo_module_repr__";
pub const M_CLASS: &str = "__odoo_class__";
pub const M_EXCEPTION: &str = "__odoo_exception__";
pub const M_EXCEPTION_ARGS: &str = "__odoo_exception_args__";
pub const M_RANGE: &str = "__odoo_range__";
pub const M_STRUCT_TIME: &str = "__odoo_struct_time__";
pub const M_RELATIVEDELTA: &str = "__odoo_relativedelta__";
pub const M_WEEKDAY: &str = "__odoo_weekday__";
pub const M_TZ: &str = "__odoo_tz__";

/// Build a marked value: a single-key object whose key is an internal marker.
pub fn marked(key: &str, payload: Value) -> Value {
    let mut o = Object::new();
    o.insert(key.to_string(), payload);
    Value::Object(o)
}

/// Read a marker payload, if `v` carries this marker.
pub fn marker<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object().and_then(|o| o.get(key))
}

/// Whether `v` is callable in the interpreter (a marked callable).
pub fn is_callable_value(v: &Value) -> bool {
    matches!(
        marker(v, M_BUILTIN)
            .or_else(|| marker(v, M_FUNCTION))
            .or_else(|| marker(v, M_METHOD)),
        Some(_)
    )
}

// The tree-walking evaluator uses much larger Rust stack frames per Python
// frame than CPython, and runtime threads (tokio workers, libtest) have
// 2 MiB stacks: keep the caps low enough that the guards fire long before
// the Rust stack is exhausted. Odoo expressions nest far less deeply.
const MAX_EVAL_DEPTH: u32 = 48;
const MAX_CALL_DEPTH: u32 = 24;

// ---------------------------------------------------------------------------
// Environments
// ---------------------------------------------------------------------------

/// A lexical scope: globals at module level, one frame per function call /
/// comprehension. Late binding like Python closures (shared `Rc` frames).
pub struct Env {
    vars: RefCell<Object>,
    parent: Option<Rc<Env>>,
}

impl Env {
    pub fn new(parent: Option<Rc<Env>>) -> Rc<Env> {
        Rc::new(Env {
            vars: RefCell::new(Object::new()),
            parent,
        })
    }

    pub fn with_vars(parent: Option<Rc<Env>>, vars: Object) -> Rc<Env> {
        Rc::new(Env {
            vars: RefCell::new(vars),
            parent,
        })
    }

    /// `LOAD_NAME`/`LOAD_FAST`/`LOAD_DEREF`/`LOAD_GLOBAL`: walk the chain.
    pub fn lookup(&self, name: &str) -> Option<Value> {
        if let Some(v) = self.vars.borrow().get(name) {
            return Some(v.clone());
        }
        match &self.parent {
            Some(p) => p.lookup(name),
            None => None,
        }
    }

    /// `STORE_NAME`/`STORE_FAST`: bind in this frame.
    pub fn store(&self, name: &str, value: Value) {
        self.vars.borrow_mut().insert(name.to_string(), value);
    }

    /// `DELETE_NAME` in this frame.
    pub fn delete(&self, name: &str) -> bool {
        self.vars.borrow_mut().shift_remove(name).is_some()
    }

    /// Whether a name is bound in this frame.
    pub fn contains(&self, name: &str) -> bool {
        self.vars.borrow().contains_key(name)
    }

    /// Snapshot of the frame's variables (the `context.update(globals_dict)`
    /// of `safe_eval`).
    pub fn snapshot(&self) -> Object {
        self.vars.borrow().clone()
    }
}

// ---------------------------------------------------------------------------
// Functions
// ---------------------------------------------------------------------------

/// A function created by evaluated code (`def` / `lambda`), kept in the
/// interpreter's function table and referenced by index from its marked value.
pub struct UserFunc {
    pub name: String,
    pub params: Params,
    /// Defaults evaluated at definition time, aligned with `params.defaults`.
    pub defaults: Vec<(usize, Value)>,
    pub body: Rc<Vec<Stmt>>,
    pub lambda_expr: Option<Rc<Expr>>,
    pub env: Rc<Env>,
}

// ---------------------------------------------------------------------------
// Interpreter
// ---------------------------------------------------------------------------

pub struct Interpreter {
    pub globals: Rc<Env>,
    pub funcs: RefCell<Vec<UserFunc>>,
    pub depth: Cell<u32>,
    pub call_depth: Cell<u32>,
    pub source: String,
    pub filename: String,
}

/// Control flow of statement execution (`RETURN_VALUE`, `break`, `continue`).
pub enum Flow {
    Return(Value),
    Break,
    Continue,
    Err(PyError),
}

pub type StmtResult = Result<(), Flow>;
pub type EvalResult<T> = Result<T, PyError>;

impl From<PyError> for Flow {
    fn from(e: PyError) -> Flow {
        Flow::Err(e)
    }
}

impl From<Flow> for PyError {
    fn from(f: Flow) -> PyError {
        match f {
            Flow::Err(e) => e,
            Flow::Return(_) => py_error(PyExceptionKind::SyntaxError, "'return' outside function"),
            Flow::Break => py_error(PyExceptionKind::SyntaxError, "'break' outside loop"),
            Flow::Continue => py_error(PyExceptionKind::SyntaxError, "'continue' not properly in loop"),
        }
    }
}

impl PyError {
    /// Attach the `args` of the exception (`Exception('x')`).
    pub fn with_args(mut self, args: &[Value]) -> PyError {
        self.args = args.to_vec();
        self
    }
}

impl Interpreter {
    /// Build an interpreter whose globals are seeded with `context` (the
    /// `context` dict of `safe_eval`).
    pub fn new(context: Object, source: String, filename: String) -> Interpreter {
        Interpreter {
            globals: Env::with_vars(None, context),
            funcs: RefCell::new(Vec::new()),
            depth: Cell::new(0),
            call_depth: Cell::new(0),
            source,
            filename,
        }
    }

    /// Execute a parsed code object; `Value::Null` for `exec` mode, the
    /// expression value for `eval` mode.
    pub fn run(&mut self, code: &CodeObj) -> EvalResult<Value> {
        match &code.expression {
            Some(expr) => self.eval_expr(&self.globals.clone(), expr),
            None => {
                for stmt in &code.body {
                    match self.exec_stmt(&self.globals.clone(), stmt) {
                        Ok(()) => {}
                        Err(Flow::Return(v)) => return Ok(v),
                        Err(Flow::Break) => {
                            return Err(py_error(PyExceptionKind::SyntaxError, "'break' outside loop"))
                        }
                        Err(Flow::Continue) => {
                            return Err(py_error(
                                PyExceptionKind::SyntaxError,
                                "'continue' not properly in loop",
                            ))
                        }
                        Err(Flow::Err(e)) => return Err(e),
                    }
                }
                Ok(Value::Null)
            }
        }
    }

    /// The final globals, for the `context.update(globals_dict)` of safe_eval.
    pub fn writeback(&self) -> Object {
        self.globals.snapshot()
    }

    fn enter(&self) -> EvalResult<()> {
        let d = self.depth.get() + 1;
        if d > MAX_EVAL_DEPTH {
            return Err(py_error(
                PyExceptionKind::RecursionError,
                "maximum recursion depth exceeded",
            ));
        }
        self.depth.set(d);
        Ok(())
    }

    fn leave(&self) {
        self.depth.set(self.depth.get() - 1);
    }

    // ------------------------------------------------------------------
    // Name resolution
    // ------------------------------------------------------------------

    /// `LOAD_NAME`: locals/globals chain, then the `_BUILTINS` whitelist.
    pub fn load_name(&self, env: &Rc<Env>, name: &str) -> EvalResult<Value> {
        if let Some(v) = env.lookup(name) {
            return Ok(v);
        }
        if let Some(v) = builtins::lookup_builtin(name) {
            return Ok(v);
        }
        Err(py_error(PyExceptionKind::NameError, format!("name '{name}' is not defined")))
    }

    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------

    pub fn exec_block(&mut self, env: &Rc<Env>, body: &[Stmt]) -> StmtResult {
        for stmt in body {
            self.exec_stmt(env, stmt)?;
        }
        Ok(())
    }

    pub fn exec_stmt(&mut self, env: &Rc<Env>, stmt: &Stmt) -> StmtResult {
        match stmt {
            Stmt::Expr(e) => {
                self.eval_expr(env, e)?;
                Ok(())
            }
            Stmt::Assign { targets, value } => {
                let v = self.eval_expr(env, value)?;
                for target in targets {
                    self.assign_target(env, target, v.clone())?;
                }
                Ok(())
            }
            Stmt::AugAssign { target, op, value } => {
                let rhs = self.eval_expr(env, value)?;
                match target {
                    Target::Name(name) => {
                        let cur = self.load_name(env, name)?;
                        let newv = super::ops::bin_op(*op, &cur, &rhs, true)?;
                        env.store(name, newv);
                        Ok(())
                    }
                    Target::Subscript { obj, index } => {
                        let idx_v = self.eval_expr(env, index)?;
                        // load through the lvalue path, mutate, write back
                        let (root, path) = self.lvalue_path(env, obj)?;
                        let mut root_v = self.load_name(env, &root)?;
                        let cur = self.get_path(&root_v, &path)?.clone();
                        let cur = self.subscript(&cur, &idx_v)?;
                        let newv = super::ops::bin_op(*op, &cur, &rhs, true)?;
                        {
                            let container = self.get_path_mut(&mut root_v, &path)?;
                            self.set_into(container, &idx_v, newv)?;
                        }
                        env.store(&root, root_v);
                        Ok(())
                    }
                    _ => Err(py_error(
                        PyExceptionKind::ValueError,
                        "forbidden opcode(s): STORE_ATTR",
                    )
                    .into()),
                }
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(e) => self.eval_expr(env, e)?,
                    None => Value::Null,
                };
                Err(Flow::Return(v))
            }
            Stmt::If { test, body, orelse } => {
                let t = self.eval_expr(env, test)?;
                if t.is_truthy() {
                    self.exec_block(env, body)
                } else {
                    self.exec_block(env, orelse)
                }
            }
            Stmt::While { test, body, orelse } => {
                let mut ran = false;
                let mut broken = false;
                loop {
                    let t = self.eval_expr(env, test)?;
                    if !t.is_truthy() {
                        break;
                    }
                    ran = true;
                    match self.exec_block(env, body) {
                        Ok(()) => {}
                        Err(Flow::Break) => {
                            broken = true;
                            break;
                        }
                        Err(Flow::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                if ran && !broken {
                    self.exec_block(env, orelse)?;
                }
                Ok(())
            }
            Stmt::For { target, iter, body, orelse } => {
                let iterable = self.eval_expr(env, iter)?;
                let mut it = builtins::get_iter(&iterable)?;
                let mut ran = false;
                let mut broken = false;
                loop {
                    match it.next() {
                        None => break,
                        Some(item) => {
                            ran = true;
                            self.assign_target(env, target, item)?;
                            match self.exec_block(env, body) {
                                Ok(()) => {}
                                Err(Flow::Break) => {
                                    broken = true;
                                    break;
                                }
                                Err(Flow::Continue) => continue,
                                Err(other) => return Err(other),
                            }
                        }
                    }
                }
                if ran && !broken {
                    self.exec_block(env, orelse)?;
                }
                Ok(())
            }
            Stmt::Break => Err(Flow::Break),
            Stmt::Continue => Err(Flow::Continue),
            Stmt::Pass => Ok(()),
            Stmt::FunctionDef(f) => {
                let idx = self.register_func(f, env)?;
                // decorators are applied in reverse order, like Python
                let mut func_value = marked(M_FUNCTION, Value::Int(idx as i64));
                for deco in f.decorators.iter().rev() {
                    let deco_v = self.eval_expr(env, deco)?;
                    func_value = self.call_value(&deco_v, &[func_value], &Object::new())?;
                }
                env.store(&f.name, func_value);
                Ok(())
            }
            Stmt::ClassDef { .. } => Err(py_error(
                PyExceptionKind::ValueError,
                "forbidden opcode(s): LOAD_BUILD_CLASS",
            )
            .into()),
            Stmt::Raise { exc, .. } => match exc {
                None => Err(py_error(
                    PyExceptionKind::RuntimeError,
                    "No active exception to reraise",
                )
                .into()),
                Some(e) => {
                    let v = self.eval_expr(env, e)?;
                    Err(Flow::Err(self.exception_from_value(&v)?))
                }
            },
            Stmt::Try { body, handlers, orelse, finalbody } => {
                self.exec_try(env, body, handlers, orelse, finalbody)
            }
            Stmt::Assert { test, msg } => {
                let t = self.eval_expr(env, test)?;
                if !t.is_truthy() {
                    let err = match msg {
                        Some(m) => {
                            let v = self.eval_expr(env, m)?;
                            py_error(PyExceptionKind::AssertionError, v.to_string()).with_args(&[v])
                        }
                        None => py_error(PyExceptionKind::AssertionError, ""),
                    };
                    return Err(Flow::Err(err));
                }
                Ok(())
            }
            Stmt::Delete { targets } => {
                for t in targets {
                    match t {
                        Target::Name(name) => {
                            if !env.delete(name) && builtins::lookup_builtin(name).is_none() {
                                return Err(py_error(
                                    PyExceptionKind::NameError,
                                    format!("name '{name}' is not defined"),
                                )
                                .into());
                            }
                        }
                        Target::Subscript { .. } => {
                            return Err(py_error(
                                PyExceptionKind::ValueError,
                                "forbidden opcode(s): DELETE_SUBSCR",
                            )
                            .into())
                        }
                        _ => {
                            return Err(py_error(
                                PyExceptionKind::ValueError,
                                "forbidden opcode(s): DELETE_ATTR",
                            )
                            .into())
                        }
                    }
                }
                Ok(())
            }
            Stmt::Import { names, .. } => {
                let first = names.first().cloned().unwrap_or_default();
                Err(py_error(
                    PyExceptionKind::ImportError,
                    format!("module {first} should be imported before calling safe_eval()"),
                )
                .into())
            }
            Stmt::GlobalLike { keyword, .. } => Err(py_error(
                PyExceptionKind::ValueError,
                format!(
                    "forbidden opcode(s): {}",
                    if *keyword == "global" { "STORE_GLOBAL" } else { "STORE_DEREF" }
                ),
            )
            .into()),
            Stmt::With { .. } => Err(py_error(
                PyExceptionKind::ValueError,
                "forbidden opcode(s): SETUP_WITH",
            )
            .into()),
            Stmt::AsyncFunctionDef(_) => Err(py_error(
                PyExceptionKind::ValueError,
                "forbidden opcode(s): GET_AWAITABLE",
            )
            .into()),
            Stmt::Unsupported { keyword } => Err(py_error(
                PyExceptionKind::ValueError,
                format!("forbidden opcode(s): {keyword}"),
            )
            .into()),
        }
    }

    /// `try/except/else/finally` (CPython's SETUP_FINALLY machinery).
    fn exec_try(
        &mut self,
        env: &Rc<Env>,
        body: &[Stmt],
        handlers: &[ExceptHandler],
        orelse: &[Stmt],
        finalbody: &[Stmt],
    ) -> StmtResult {
        let outcome = match self.exec_block(env, body) {
            Ok(()) => {
                self.exec_block(env, orelse)?;
                None
            }
            Err(Flow::Err(e)) => Some(e),
            Err(other) => return Err(other),
        };
        if let Some(e) = outcome {
            let mut handled = false;
            for handler in handlers {
                let matches_exc = match &handler.type_ {
                    None => true, // bare except
                    Some(t) => {
                        let class_v = self.eval_expr(env, t)?;
                        self.exc_matches(&class_v, &e)?
                    }
                };
                if matches_exc {
                    handled = true;
                    // the handler body runs in the enclosing scope; the
                    // `as name` binding is removed afterwards (CPython
                    // does the same implicit `del`)
                    if let Some(name) = &handler.name {
                        env.store(name, exception_value(&e));
                    }
                    let result = self.exec_block(env, &handler.body);
                    if let Some(name) = &handler.name {
                        env.delete(name);
                    }
                    result?;
                    break;
                }
            }
            if !handled {
                if !finalbody.is_empty() {
                    self.exec_block(env, finalbody)?;
                }
                return Err(Flow::Err(e));
            }
        }
        if !finalbody.is_empty() {
            self.exec_block(env, finalbody)?;
        }
        Ok(())
    }

    /// `CHECK_EXC_MATCH`: whether `class_v` (an exception class value) matches
    /// the raised error.
    fn exc_matches(&self, class_v: &Value, e: &PyError) -> EvalResult<bool> {
        let classes = match class_v.as_slice() {
            Some(items) => items.to_vec(),
            None => vec![class_v.clone()],
        };
        for c in &classes {
            // exception classes are builtin values ("Exception")
            if let Some(fq) = marker(c, M_BUILTIN).and_then(Value::as_str) {
                if fq == "Exception" || exception_kind_matches(fq, e.kind) {
                    return Ok(true);
                }
            }
        }
        Err(py_error(
            PyExceptionKind::TypeError,
            "catching classes that do not inherit from BaseException is not allowed",
        ))
    }

    /// Turn a raised value (`Exception('x')`) into a PyError.
    fn exception_from_value(&self, v: &Value) -> EvalResult<PyError> {
        if let Some(kind_name) = marker(v, M_EXCEPTION).and_then(Value::as_str) {
            let kind = kind_from_name(kind_name).unwrap_or(PyExceptionKind::RuntimeError);
            let args = marker(v, M_EXCEPTION_ARGS)
                .and_then(Value::as_slice)
                .map(|a| a.to_vec())
                .unwrap_or_default();
            let message = exception_message(&args);
            let mut err = py_error(kind, message);
            err.args = args;
            return Ok(err);
        }
        Err(py_error(
            PyExceptionKind::TypeError,
            format!(
                "exceptions must derive from BaseException, got '{}'",
                Value::type_name(v)
            ),
        ))
    }

    // ------------------------------------------------------------------
    // Function values
    // ------------------------------------------------------------------

    fn register_func(&mut self, f: &FuncDef, env: &Rc<Env>) -> EvalResult<usize> {
        let mut defaults = Vec::new();
        for (idx, e) in &f.params.defaults {
            defaults.push((*idx, self.eval_expr(env, e)?));
        }
        let user = UserFunc {
            name: f.name.clone(),
            params: f.params.clone(),
            defaults,
            body: Rc::new(f.body.clone()),
            lambda_expr: None,
            env: env.clone(),
        };
        let mut funcs = self.funcs.borrow_mut();
        funcs.push(user);
        Ok(funcs.len() - 1)
    }

    /// Create the function value of a `lambda`.
    fn register_lambda(&mut self, params: &Params, body: &Expr, env: &Rc<Env>) -> EvalResult<Value> {
        let mut defaults = Vec::new();
        for (idx, e) in &params.defaults {
            defaults.push((*idx, self.eval_expr(env, e)?));
        }
        let user = UserFunc {
            name: "<lambda>".to_string(),
            params: params.clone(),
            defaults,
            body: Rc::new(Vec::new()),
            lambda_expr: Some(Rc::new(body.clone())),
            env: env.clone(),
        };
        let mut funcs = self.funcs.borrow_mut();
        funcs.push(user);
        let idx = funcs.len() - 1;
        Ok(marked(M_FUNCTION, Value::Int(idx as i64)))
    }

    /// Call a user function (the `MAKE_FUNCTION` + `CALL` pair).
    pub fn call_user_func(&mut self, idx: usize, args: &[Value], kwargs: &Object) -> EvalResult<Value> {
        let d = self.call_depth.get() + 1;
        if d > MAX_CALL_DEPTH {
            return Err(py_error(
                PyExceptionKind::RecursionError,
                "maximum recursion depth exceeded while calling a Python object",
            ));
        }
        self.call_depth.set(d);
        let (params, defaults, body, lambda_expr, fenv, name);
        {
            let funcs = self.funcs.borrow();
            let f = funcs.get(idx).ok_or_else(|| {
                py_error(PyExceptionKind::RuntimeError, "lost function definition")
            })?;
            params = f.params.clone();
            defaults = f.defaults.clone();
            body = f.body.clone();
            lambda_expr = f.lambda_expr.clone();
            fenv = f.env.clone();
            name = f.name.clone();
        }
        let frame = Env::new(Some(fenv));
        if let Err(e) = self.bind_params(&frame, &name, &params, &defaults, args, kwargs) {
            self.call_depth.set(d - 1);
            return Err(e);
        }
        let result = match &lambda_expr {
            Some(e) => self.eval_expr(&frame, e),
            None => match self.exec_block(&frame, &body) {
                Ok(()) => Ok(Value::Null),
                Err(Flow::Return(v)) => Ok(v),
                Err(Flow::Break) => Err(py_error(PyExceptionKind::SyntaxError, "'break' outside loop")),
                Err(Flow::Continue) => Err(py_error(
                    PyExceptionKind::SyntaxError,
                    "'continue' not properly in loop",
                )),
                Err(Flow::Err(e)) => Err(e),
            },
        };
        self.call_depth.set(d - 1);
        result
    }

    /// Bind call arguments to parameters (the `CALL` calling convention).
    fn bind_params(
        &self,
        frame: &Rc<Env>,
        name: &str,
        params: &Params,
        defaults: &[(usize, Value)],
        args: &[Value],
        kwargs: &Object,
    ) -> EvalResult<()> {
        let mut bound = vec![false; params.names.len()];
        if args.len() > params.pos_count && params.vararg.is_none() {
            let plural = if params.pos_count != 1 { "s" } else { "" };
            return Err(py_error(
                PyExceptionKind::TypeError,
                format!(
                    "{}() takes {} positional argument{} but {} were given",
                    name, params.pos_count, plural, args.len()
                ),
            ));
        }
        for (i, a) in args.iter().enumerate() {
            if i < params.pos_count && i < params.names.len() && !bound[i] {
                frame.store(&params.names[i], a.clone());
                bound[i] = true;
            } else {
                match &params.vararg {
                    Some(v) => {
                        let cur = frame.lookup(v).unwrap_or(Value::Tuple(Vec::new()));
                        let mut items = cur.as_slice().map(|s| s.to_vec()).unwrap_or_default();
                        items.push(a.clone());
                        frame.store(v, Value::Tuple(items));
                    }
                    None => {
                        return Err(py_error(
                            PyExceptionKind::TypeError,
                            format!("{name}() got more than expected positional arguments"),
                        ))
                    }
                }
            }
        }
        // keyword arguments
        let mut kw_left = Object::new();
        let mut kwarg_done = false;
        for (k, v) in kwargs {
            if let Some(pos) = params.names.iter().position(|n| n == k) {
                if bound[pos] {
                    return Err(py_error(
                        PyExceptionKind::TypeError,
                        format!("{name}() got multiple values for argument '{k}'"),
                    ));
                }
                frame.store(k, v.clone());
                bound[pos] = true;
            } else if Some(k.as_str()) == params.kwarg.as_deref() && !kwarg_done {
                frame.store(k, Value::Object(kwargs.clone()));
                kwarg_done = true;
            } else {
                kw_left.insert(k.clone(), v.clone());
            }
        }
        if let Some(kwname) = &params.kwarg {
            if !frame.contains(kwname) {
                frame.store(kwname, Value::Object(kw_left));
            }
        } else if !kw_left.is_empty() {
            let k = kw_left.keys().next().cloned().unwrap_or_default();
            return Err(py_error(
                PyExceptionKind::TypeError,
                format!("{name}() got an unexpected keyword argument '{k}'"),
            ));
        }
        // defaults and missing
        let mut missing = Vec::new();
        for (i, pname) in params.names.iter().enumerate() {
            if bound[i] {
                continue;
            }
            if let Some((_, v)) = defaults.iter().find(|(di, _)| *di == i) {
                frame.store(pname, v.clone());
            } else {
                missing.push(pname.clone());
            }
        }
        if !missing.is_empty() {
            let plural = if missing.len() != 1 { "s" } else { "" };
            let list = missing.iter().map(|m| format!("'{m}'")).collect::<Vec<_>>().join(", ");
            return Err(py_error(
                PyExceptionKind::TypeError,
                format!(
                    "{}() missing {} required positional argument{}: {}",
                    name,
                    missing.len(),
                    plural,
                    list
                ),
            ));
        }
        if let Some(v) = &params.vararg {
            if !frame.contains(v) {
                frame.store(v, Value::Tuple(Vec::new()));
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    pub fn eval_expr(&mut self, env: &Rc<Env>, e: &Expr) -> EvalResult<Value> {
        self.enter()?;
        let r = self.eval_expr_inner(env, e);
        self.leave();
        r
    }

    fn eval_expr_inner(&mut self, env: &Rc<Env>, e: &Expr) -> EvalResult<Value> {
        match e {
            Expr::Constant(v) => Ok(v.clone()),
            Expr::Name(id) => self.load_name(env, id),
            Expr::Tuple(elts) => {
                let mut out = Vec::with_capacity(elts.len());
                for elt in elts {
                    match elt {
                        Expr::Starred(inner) => {
                            let v = self.eval_expr(env, inner)?;
                            match v.as_slice() {
                                Some(s) => out.extend(s.iter().cloned()),
                                None => return Err(type_not_iterable(&v)),
                            }
                        }
                        _ => out.push(self.eval_expr(env, elt)?),
                    }
                }
                Ok(Value::Tuple(out))
            }
            Expr::List(elts) => {
                let mut out = Vec::with_capacity(elts.len());
                for elt in elts {
                    match elt {
                        Expr::Starred(inner) => {
                            let v = self.eval_expr(env, inner)?;
                            match v.as_slice() {
                                Some(s) => out.extend(s.iter().cloned()),
                                None => return Err(type_not_iterable(&v)),
                            }
                        }
                        _ => out.push(self.eval_expr(env, elt)?),
                    }
                }
                Ok(Value::Array(out))
            }
            Expr::Dict { keys, values } => {
                let mut out = Object::new();
                for (k, v) in keys.iter().zip(values) {
                    match k {
                        None => {
                            let mv = self.eval_expr(env, v)?;
                            let o = mv.as_object().ok_or_else(|| {
                                py_error(
                                    PyExceptionKind::TypeError,
                                    format!("'{}' object is not a mapping", Value::type_name(&mv)),
                                )
                            })?;
                            for (mk, mv2) in o {
                                out.insert(mk.clone(), mv2.clone());
                            }
                        }
                        Some(k) => {
                            let kv = self.eval_expr(env, k)?;
                            let vv = self.eval_expr(env, v)?;
                            let key = dict_key(&kv)?;
                            out.insert(key, vv);
                        }
                    }
                }
                Ok(Value::Object(out))
            }
            Expr::Set(elts) => {
                let mut out: Vec<Value> = Vec::new();
                for elt in elts {
                    let v = match elt {
                        Expr::Starred(inner) => {
                            let v = self.eval_expr(env, inner)?;
                            match v.as_slice() {
                                Some(s) => {
                                    for item in s {
                                        if !out.iter().any(|x| x.py_eq(item)) {
                                            out.push(item.clone());
                                        }
                                    }
                                    continue;
                                }
                                None => return Err(type_not_iterable(&v)),
                            }
                        }
                        _ => self.eval_expr(env, elt)?,
                    };
                    if !out.iter().any(|x| x.py_eq(&v)) {
                        out.push(v);
                    }
                }
                Ok(Value::Array(out))
            }
            Expr::BinOp { left, op, right, inplace } => {
                let l = self.eval_expr(env, left)?;
                let r = self.eval_expr(env, right)?;
                super::ops::bin_op(*op, &l, &r, *inplace)
            }
            Expr::UnaryOp { op, operand } => {
                let v = self.eval_expr(env, operand)?;
                super::ops::unary_op(*op, &v)
            }
            Expr::BoolOp { op, values } => {
                let mut last = Value::Null;
                for v in values {
                    last = self.eval_expr(env, v)?;
                    let short = match op {
                        BoolOpKind::And => !last.is_truthy(),
                        BoolOpKind::Or => last.is_truthy(),
                    };
                    if short {
                        return Ok(last);
                    }
                }
                Ok(last)
            }
            Expr::Compare { left, ops, comparators } => {
                let mut current = self.eval_expr(env, left)?;
                for (op, right) in ops.iter().zip(comparators) {
                    let next = self.eval_expr(env, right)?;
                    let ok = super::ops::compare(*op, &current, &next)?;
                    if !ok {
                        return Ok(Value::Bool(false));
                    }
                    current = next;
                }
                Ok(Value::Bool(true))
            }
            Expr::IfExp { test, body, orelse } => {
                let t = self.eval_expr(env, test)?;
                if t.is_truthy() {
                    self.eval_expr(env, body)
                } else {
                    self.eval_expr(env, orelse)
                }
            }
            Expr::Lambda { params, body } => self.register_lambda(params, body, env),
            Expr::Call { func, args, keywords } => {
                // mutating method calls on a name-rooted receiver write back
                // through the variable (see the module header)
                if let Expr::Attribute { value: base, attr } = &**func {
                    if builtins::is_mutating_method(attr) && lvalue_root(base).is_some() {
                        let (argv, kwarg) = self.eval_call_args(env, args, keywords)?;
                        return self.mutating_method_call(env, base, attr, argv, kwarg);
                    }
                }
                let f = self.eval_expr(env, func)?;
                let (argv, kwarg) = self.eval_call_args(env, args, keywords)?;
                self.call_value(&f, &argv, &kwarg)
            }
            Expr::Starred(_) => Err(py_error(
                PyExceptionKind::SyntaxError,
                "can't use starred expression here",
            )),
            Expr::Attribute { value, attr } => {
                let obj = self.eval_expr(env, value)?;
                self.get_attr(&obj, attr)
            }
            Expr::Subscript { value, slice } => {
                let obj = self.eval_expr(env, value)?;
                let idx = self.eval_expr(env, slice)?;
                self.subscript(&obj, &idx)
            }
            Expr::Slice { lower, upper, step } => {
                // `ast.Slice`: the slice object passed to a Subscript; the
                // 3-key {start, stop, step} object is recognised by
                // `eval::is_slice`
                let mut o = Object::new();
                for (k, e) in [("start", lower), ("stop", upper), ("step", step)] {
                    let v = match e {
                        Some(e) => self.eval_expr(env, e)?,
                        None => Value::Null,
                    };
                    o.insert(k.to_string(), v);
                }
                Ok(Value::Object(o))
            }
            Expr::ListComp { elt, generators } => {
                let mut out = Vec::new();
                self.run_comprehension(env, generators, 0, &mut |this, cenv| {
                    let v = this.eval_expr(cenv, elt)?;
                    out.push(v);
                    Ok(())
                })?;
                Ok(Value::Array(out))
            }
            Expr::GeneratorExp { elt, generators } => {
                // eager: the consumer builtins iterate it once
                let mut out = Vec::new();
                self.run_comprehension(env, generators, 0, &mut |this, cenv| {
                    let v = this.eval_expr(cenv, elt)?;
                    out.push(v);
                    Ok(())
                })?;
                Ok(Value::Array(out))
            }
            Expr::SetComp { elt, generators } => {
                let mut out: Vec<Value> = Vec::new();
                self.run_comprehension(env, generators, 0, &mut |this, cenv| {
                    let v = this.eval_expr(cenv, elt)?;
                    if !out.iter().any(|x| x.py_eq(&v)) {
                        out.push(v);
                    }
                    Ok(())
                })?;
                Ok(Value::Array(out))
            }
            Expr::DictComp { key, value, generators } => {
                let mut out = Object::new();
                self.run_comprehension(env, generators, 0, &mut |this, cenv| {
                    let k = this.eval_expr(cenv, key)?;
                    let v = this.eval_expr(cenv, value)?;
                    out.insert(dict_key(&k)?, v);
                    Ok(())
                })?;
                Ok(Value::Object(out))
            }
            Expr::JoinedStr { parts } => {
                let mut out = String::new();
                for part in parts {
                    match part {
                        JStrPart::Literal(s) => out.push_str(s),
                        JStrPart::Value(fv) => {
                            let v = self.eval_expr(env, &fv.value)?;
                            out.push_str(&super::ops::format_value(
                                &v,
                                fv.conversion,
                                fv.spec.as_deref(),
                            )?);
                        }
                    }
                }
                Ok(Value::Str(out))
            }
            Expr::NamedExpr { target, value } => {
                let v = self.eval_expr(env, value)?;
                if let Expr::Name(id) = &**target {
                    env.store(id, v.clone());
                }
                Ok(v)
            }
            Expr::Yield(_) => Err(py_error(
                PyExceptionKind::RuntimeError,
                "generators are not supported (Rust safe_eval)",
            )),
            Expr::Await(_) => Err(py_error(
                PyExceptionKind::ValueError,
                "forbidden opcode(s): GET_AWAITABLE",
            )),
        }
    }

    /// Evaluate the argument list of a call, splicing `*args` / `**kwargs`.
    fn eval_call_args(
        &mut self,
        env: &Rc<Env>,
        args: &[Expr],
        keywords: &[Keyword],
    ) -> EvalResult<(Vec<Value>, Object)> {
        let mut argv = Vec::new();
        for a in args {
            match a {
                Expr::Starred(inner) => {
                    let v = self.eval_expr(env, inner)?;
                    match v.as_slice() {
                        Some(s) => argv.extend(s.iter().cloned()),
                        None => return Err(type_not_iterable(&v)),
                    }
                }
                _ => argv.push(self.eval_expr(env, a)?),
            }
        }
        let mut kw = Object::new();
        for kwarg in keywords {
            match &kwarg.name {
                None => {
                    let v = self.eval_expr(env, &kwarg.value)?;
                    let o = v.as_object().ok_or_else(|| {
                        py_error(
                            PyExceptionKind::TypeError,
                            format!(
                                "argument after ** must be a mapping, not {}",
                                Value::type_name(&v)
                            ),
                        )
                    })?;
                    for (k, v) in o {
                        if kw.contains_key(k) {
                            return Err(py_error(
                                PyExceptionKind::TypeError,
                                format!("got multiple values for keyword argument '{k}'"),
                            ));
                        }
                        kw.insert(k.clone(), v.clone());
                    }
                }
                Some(name) => {
                    if kw.contains_key(name) {
                        return Err(py_error(
                            PyExceptionKind::TypeError,
                            format!("got multiple values for keyword argument '{name}'"),
                        ));
                    }
                    kw.insert(name.clone(), self.eval_expr(env, &kwarg.value)?);
                }
            }
        }
        Ok((argv, kw))
    }

    /// Walk comprehension generators (`GET_ITER`/`FOR_ITER` inside an implicit
    /// function scope).
    fn run_comprehension(
        &mut self,
        env: &Rc<Env>,
        generators: &[Comprehension],
        idx: usize,
        emit: &mut dyn FnMut(&mut Interpreter, &Rc<Env>) -> EvalResult<()>,
    ) -> EvalResult<()> {
        if idx >= generators.len() {
            let cenv = Env::new(Some(env.clone()));
            return emit(self, &cenv);
        }
        let g = &generators[idx];
        let iterable = self.eval_expr(env, &g.iter)?;
        let mut it = builtins::get_iter(&iterable)?;
        let cenv = Env::new(Some(env.clone()));
        loop {
            match it.next() {
                None => break,
                Some(item) => {
                    self.assign_target(&cenv, &g.target, item)?;
                    let mut pass = true;
                    for cond in &g.ifs {
                        let c = self.eval_expr(&cenv, cond)?;
                        if !c.is_truthy() {
                            pass = false;
                            break;
                        }
                    }
                    if pass {
                        self.run_comprehension(&cenv, generators, idx + 1, emit)?;
                    }
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Assignment
    // ------------------------------------------------------------------

    pub fn assign_target(&mut self, env: &Rc<Env>, target: &Target, value: Value) -> EvalResult<()> {
        match target {
            Target::Name(id) => {
                env.store(id, value);
                Ok(())
            }
            Target::Starred(inner) => self.assign_target(env, inner, value),
            Target::Tuple(parts) => self.unpack(env, parts, value),
            Target::Subscript { obj, index } => {
                let idx_v = self.eval_expr(env, index)?;
                let (root, path) = self.lvalue_path(env, obj)?;
                let mut root_v = self.load_name(env, &root)?;
                {
                    let container = self.get_path_mut(&mut root_v, &path)?;
                    self.set_into(container, &idx_v, value)?;
                }
                env.store(&root, root_v);
                Ok(())
            }
            Target::Attribute { .. } => Err(py_error(
                PyExceptionKind::ValueError,
                "forbidden opcode(s): STORE_ATTR",
            )),
        }
    }

    /// `UNPACK_SEQUENCE` / starred unpacking.
    fn unpack(&mut self, env: &Rc<Env>, parts: &[Target], value: Value) -> EvalResult<()> {
        let has_star = parts.iter().any(|p| matches!(p, Target::Starred(_)));
        let items = match value.as_slice() {
            Some(s) => s.to_vec(),
            None => {
                let mut it = builtins::get_iter(&value)?;
                let mut out = Vec::new();
                while let Some(v) = it.next() {
                    out.push(v);
                }
                out
            }
        };
        if !has_star {
            if items.len() != parts.len() {
                return Err(py_error(
                    PyExceptionKind::ValueError,
                    if items.len() < parts.len() {
                        format!(
                            "not enough values to unpack (expected {}, got {})",
                            parts.len(),
                            items.len()
                        )
                    } else {
                        format!(
                            "too many values to unpack (expected {}, got {})",
                            parts.len(),
                            items.len()
                        )
                    },
                ));
            }
            for (t, v) in parts.iter().zip(items) {
                self.assign_target(env, t, v)?;
            }
            return Ok(());
        }
        let star_pos = parts
            .iter()
            .position(|p| matches!(p, Target::Starred(_)))
            .unwrap_or(0);
        if items.len() + 1 < parts.len() {
            return Err(py_error(
                PyExceptionKind::ValueError,
                format!(
                    "not enough values to unpack (at least {}, got {})",
                    parts.len() - 1,
                    items.len()
                ),
            ));
        }
        let head = &parts[..star_pos];
        let tail = &parts[star_pos + 1..];
        for (t, v) in head.iter().zip(&items[..head.len()]) {
            self.assign_target(env, t, v.clone())?;
        }
        let mid_len = items.len() - head.len() - tail.len();
        let mid: Vec<Value> = items[head.len()..head.len() + mid_len].to_vec();
        if let Target::Starred(inner) = &parts[star_pos] {
            self.assign_target(env, inner, Value::Array(mid))?;
        }
        for (t, v) in tail.iter().zip(&items[items.len() - tail.len()..]) {
            self.assign_target(env, t, v.clone())?;
        }
        Ok(())
    }

    /// The variable name an lvalue expression is rooted at, plus the index
    /// path from that name to the assignment site. `d['a'][0]` →
    /// `("d", ["a", 0])`. Attribute lvalues are rejected before this runs.
    fn lvalue_path(&mut self, env: &Rc<Env>, e: &Expr) -> EvalResult<(String, Vec<Value>)> {
        let mut path = Vec::new();
        let mut cur = e;
        loop {
            match cur {
                Expr::Name(id) => {
                    path.reverse();
                    return Ok((id.clone(), path));
                }
                Expr::Subscript { value, slice } => {
                    let idx = self.eval_expr(env, slice)?;
                    path.push(idx);
                    cur = value;
                }
                _ => {
                    return Err(py_error(
                        PyExceptionKind::ValueError,
                        "forbidden opcode(s): STORE_ATTR",
                    ))
                }
            }
        }
    }

    /// Read through a path (dict key / list index).
    fn get_path<'a>(&self, root: &'a Value, path: &[Value]) -> EvalResult<&'a Value> {
        let mut cur = root;
        for step in path {
            cur = match (cur, step) {
                (Value::Object(o), Value::Str(k)) => o.get(k).ok_or_else(|| {
                    py_error(PyExceptionKind::KeyError, format!("'{k}'"))
                })?,
                (Value::Object(o), idx) => {
                    let key = dict_key(idx)?;
                    o.get(&key).ok_or_else(|| {
                        py_error(PyExceptionKind::KeyError, idx.py_repr())
                    })?
                }
                (Value::Array(items), Value::Int(i)) => {
                    let idx = if *i < 0 { *i + items.len() as i64 } else { *i };
                    items.get(idx as usize).ok_or_else(|| {
                        py_error(PyExceptionKind::IndexError, "list index out of range")
                    })?
                }
                _ => {
                    return Err(py_error(
                        PyExceptionKind::TypeError,
                        "unsupported assignment target",
                    ))
                }
            };
        }
        Ok(cur)
    }

    /// Mutable variant of [`Interpreter::get_path`].
    fn get_path_mut<'a>(&self, root: &'a mut Value, path: &[Value]) -> EvalResult<&'a mut Value> {
        let mut cur = root;
        for step in path {
            cur = match (cur, step) {
                (Value::Object(o), Value::Str(k)) => o.get_mut(k).ok_or_else(|| {
                    py_error(PyExceptionKind::KeyError, format!("'{k}'"))
                })?,
                (Value::Object(o), idx) => {
                    let key = dict_key(idx)?;
                    o.get_mut(&key).ok_or_else(|| {
                        py_error(PyExceptionKind::KeyError, idx.py_repr())
                    })?
                }
                (Value::Array(items), Value::Int(i)) => {
                    let idx = if *i < 0 { *i + items.len() as i64 } else { *i };
                    items.get_mut(idx as usize).ok_or_else(|| {
                        py_error(PyExceptionKind::IndexError, "list index out of range")
                    })?
                }
                _ => {
                    return Err(py_error(
                        PyExceptionKind::TypeError,
                        "unsupported assignment target",
                    ))
                }
            };
        }
        Ok(cur)
    }

    /// `d[k] = v` / `lst[0] = v` / `d['a'][0] = v`, writing back to the
    /// variable the container lives in.
    fn set_into(&mut self, container: &mut Value, index: &Value, value: Value) -> EvalResult<()> {
        match container {
            Value::Object(o) => {
                if o.contains_key(M_MODULE)
                    || o.contains_key(M_EXCEPTION)
                    || o.contains_key(M_RANGE)
                    || o.contains_key(M_STRUCT_TIME)
                {
                    return Err(py_error(
                        PyExceptionKind::TypeError,
                        "this object does not support item assignment",
                    ));
                }
                let key = dict_key(index)?;
                o.insert(key, value);
                Ok(())
            }
            Value::Array(items) => {
                let i = index.as_i64().ok_or_else(|| {
                    py_error(PyExceptionKind::TypeError, "list indices must be integers")
                })?;
                let idx = if i < 0 { i + items.len() as i64 } else { i };
                if idx < 0 || idx >= items.len() as i64 {
                    Err(py_error(
                        PyExceptionKind::IndexError,
                        "list assignment index out of range",
                    ))
                } else {
                    items[idx as usize] = value;
                    Ok(())
                }
            }
            _ => Err(py_error(
                PyExceptionKind::TypeError,
                format!(
                    "'{}' object does not support item assignment",
                    Value::type_name(container)
                ),
            )),
        }
    }

    /// A mutating method call (`lst.append(x)`, `d.update(...)`) on a
    /// name-rooted receiver: dispatch on the receiver found through the
    /// lvalue path (mutating it in place), then write the container back.
    fn mutating_method_call(
        &mut self,
        env: &Rc<Env>,
        base: &Expr,
        attr: &str,
        args: Vec<Value>,
        kwargs: Object,
    ) -> EvalResult<Value> {
        let (root, path) = self.lvalue_path(env, base)?;
        let mut root_v = self.load_name(env, &root)?;
        let result;
        {
            let container = self.get_path_mut(&mut root_v, &path)?;
            result = builtins::call_method(self, container, attr, &args, &kwargs)?;
        }
        env.store(&root, root_v);
        Ok(result)
    }

    // ------------------------------------------------------------------
    // Subscripts (read side)
    // ------------------------------------------------------------------

    /// `BINARY_SUBSCR` / `BINARY_SLICE`.
    pub fn subscript(&mut self, obj: &Value, index: &Value) -> EvalResult<Value> {
        subscript_value(obj, index)
    }

    /// `LOAD_ATTR`, restricted to whitelisted attributes and methods.
    pub fn get_attr(&mut self, obj: &Value, attr: &str) -> EvalResult<Value> {
        builtins::get_attr(self, obj, attr)
    }

    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    /// `CALL`: dispatch through the callable markers.
    pub fn call_value(&mut self, f: &Value, args: &[Value], kwargs: &Object) -> EvalResult<Value> {
        if let Some(fq) = marker(f, M_BUILTIN).and_then(Value::as_str) {
            return builtins::call_builtin(self, fq, args, kwargs);
        }
        if let Some(idx) = marker(f, M_FUNCTION).and_then(Value::as_i64) {
            return self.call_user_func(idx.max(0) as usize, args, kwargs);
        }
        if let Some(parts) = marker(f, M_METHOD).and_then(Value::as_slice) {
            let mut recv = parts.first().cloned().unwrap_or(Value::Null);
            let id = parts.get(1).and_then(Value::as_str).unwrap_or("").to_string();
            return builtins::call_method(self, &mut recv, &id, args, kwargs);
        }
        Err(py_error(
            PyExceptionKind::TypeError,
            format!("'{}' object is not callable", Value::type_name(f)),
        ))
    }
}

/// Whether `v` is any marked (internal) object.
pub fn is_marked(v: &Value) -> bool {
    let Some(o) = v.as_object() else {
        return false;
    };
    o.keys().any(|k| k.starts_with("__odoo_"))
}

/// `BINARY_SUBSCR` / `BINARY_SLICE` (free function, shared with
/// `expression.rs`).
pub fn subscript_value(obj: &Value, index: &Value) -> EvalResult<Value> {
    if let Some(r) = marker(obj, M_RANGE).and_then(Value::as_slice) {
        let (start, step) = (
            r.first().and_then(Value::as_i64).unwrap_or(0),
            r.get(2).and_then(Value::as_i64).unwrap_or(1),
        );
        return match index {
            Value::Int(i) => {
                let len = builtins::range_len(
                    start,
                    r.get(1).and_then(Value::as_i64).unwrap_or(0),
                    step,
                );
                let idx = if *i < 0 { *i + len } else { *i };
                if idx < 0 || idx >= len {
                    Err(py_error(PyExceptionKind::IndexError, "range object index out of range"))
                } else {
                    Ok(Value::Int(start + idx * step))
                }
            }
            _ => Err(py_error(
                PyExceptionKind::TypeError,
                "range indices must be integers",
            )),
        };
    }
    if let Some(items) = marker(obj, M_STRUCT_TIME).and_then(Value::as_slice) {
        let i = index.as_i64().ok_or_else(|| {
            py_error(PyExceptionKind::TypeError, "tuple indices must be integers")
        })?;
        let idx = if i < 0 { i + items.len() as i64 } else { i };
        return items
            .get(idx as usize)
            .cloned()
            .ok_or_else(|| py_error(PyExceptionKind::IndexError, "tuple index out of range"));
    }
    if is_marked(obj) {
        return Err(py_error(
            PyExceptionKind::TypeError,
            "this object is not subscriptable",
        ));
    }
    match (obj, index) {
        (Value::Object(o), _) => {
            let key = dict_key(index)?;
            o.get(&key)
                .cloned()
                .ok_or_else(|| py_error(PyExceptionKind::KeyError, index.py_repr()))
        }
        (Value::Str(s), Value::Object(o)) if is_slice(o) => {
            let chars: Vec<char> = s.chars().collect();
            let (a, b, st) = slice_bounds(o, chars.len());
            let mut out = String::new();
            let mut i = a;
            while (st > 0 && i < b) || (st < 0 && i > b) {
                if i >= 0 && (i as usize) < chars.len() {
                    out.push(chars[i as usize]);
                }
                i += st;
            }
            Ok(Value::Str(out))
        }
        (Value::Str(s), Value::Int(i)) => {
            let chars: Vec<char> = s.chars().collect();
            let idx = if *i < 0 { *i + chars.len() as i64 } else { *i };
            if idx < 0 || idx >= chars.len() as i64 {
                Err(py_error(PyExceptionKind::IndexError, "string index out of range"))
            } else {
                Ok(Value::Str(chars[idx as usize].to_string()))
            }
        }
        (Value::Array(items) | Value::Tuple(items), Value::Object(o)) if is_slice(o) => {
            let (a, b, st) = slice_bounds(o, items.len());
            let mut out = Vec::new();
            let mut i = a;
            while (st > 0 && i < b) || (st < 0 && i > b) {
                if i >= 0 && (i as usize) < items.len() {
                    out.push(items[i as usize].clone());
                }
                i += st;
            }
            Ok(match obj {
                Value::Tuple(_) => Value::Tuple(out),
                _ => Value::Array(out),
            })
        }
        (Value::Array(items) | Value::Tuple(items), Value::Int(i)) => {
            let idx = if *i < 0 { *i + items.len() as i64 } else { *i };
            if idx < 0 || idx >= items.len() as i64 {
                let ty = if matches!(obj, Value::Tuple(_)) { "tuple" } else { "list" };
                Err(py_error(
                    PyExceptionKind::IndexError,
                    format!("{ty} index out of range"),
                ))
            } else {
                Ok(items[idx as usize].clone())
            }
        }
        (Value::Binary(b), Value::Int(i)) => {
            let idx = if *i < 0 { *i + b.len() as i64 } else { *i };
            if idx < 0 || idx >= b.len() as i64 {
                Err(py_error(PyExceptionKind::IndexError, "index out of range"))
            } else {
                Ok(Value::Int(b[idx as usize] as i64))
            }
        }
        (Value::Binary(b), Value::Object(o)) if is_slice(o) => {
            let (a, bb, st) = slice_bounds(o, b.len());
            let mut out = Vec::new();
            let mut i = a;
            while (st > 0 && i < bb) || (st < 0 && i > bb) {
                if i >= 0 && (i as usize) < b.len() {
                    out.push(b[i as usize]);
                }
                i += st;
            }
            Ok(Value::Binary(out))
        }
        (_, Value::Object(o)) if is_slice(o) => Err(py_error(
            PyExceptionKind::TypeError,
            "unhashable type: 'slice'",
        )),
        _ => Err(py_error(
            PyExceptionKind::TypeError,
            format!("'{}' object is not subscriptable", Value::type_name(obj)),
        )),
    }
}

// ---------------------------------------------------------------------------
// Helpers shared with builtins.rs / ops.rs
// ---------------------------------------------------------------------------

fn type_not_iterable(v: &Value) -> PyError {
    py_error(
        PyExceptionKind::TypeError,
        format!("'{}' object is not iterable", Value::type_name(v)),
    )
}

/// The root `Expr::Name` of an lvalue expression, if any.
fn lvalue_root(e: &Expr) -> Option<String> {
    let mut cur = e;
    loop {
        match cur {
            Expr::Name(id) => return Some(id.clone()),
            Expr::Subscript { value, .. } => cur = value,
            _ => return None,
        }
    }
}

/// `dict` key normalisation: keys collapse to their string form (Python
/// distinguishes `1` from `"1"`; `Value::Object` keys are strings — a
/// documented deviation).
pub fn dict_key(v: &Value) -> EvalResult<String> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        Value::Int(i) => Ok(i.to_string()),
        Value::Bool(b) => Ok(if *b { "1".into() } else { "0".into() }),
        Value::Float(f) => Ok(if f.fract() == 0.0 && f.is_finite() {
            format!("{}", *f as i64)
        } else {
            odoo::value::py_float_repr(*f)
        }),
        Value::Null => Ok("None".to_string()),
        Value::Tuple(items) => {
            let mut out = String::from("(");
            for item in items {
                out.push_str(&dict_key(item)?);
                out.push(',');
            }
            out.push(')');
            Ok(out)
        }
        other => Err(py_error(
            PyExceptionKind::TypeError,
            format!("unhashable type: '{}'", Value::type_name(other)),
        )),
    }
}

/// Is this evaluated subscript index a slice (`d[1:2]`)?
pub fn is_slice(o: &Object) -> bool {
    o.len() == 3 && o.contains_key("start") && o.contains_key("stop") && o.contains_key("step")
}

/// Normalised Python slice bounds: `(start, stop_exclusive, step)` with
/// negative indices resolved and clamped.
pub fn slice_bounds(o: &Object, len: usize) -> (i64, i64, i64) {
    let start = o.get("start").and_then(Value::as_i64);
    let stop = o.get("stop").and_then(Value::as_i64);
    let step = o.get("step").and_then(Value::as_i64).unwrap_or(1);
    let len_i = len as i64;
    let resolve = |v: Option<i64>, default: i64| -> i64 {
        match v {
            None => default,
            Some(i) if i < 0 => (i + len_i).max(if step < 0 { -1 } else { 0 }),
            Some(i) if i > len_i => len_i,
            Some(i) => i,
        }
    };
    if step > 0 {
        let a = resolve(start, 0);
        let b = resolve(stop, len_i);
        (a, b, step)
    } else {
        let a = resolve(start, len_i - 1);
        let b = resolve(stop, -1);
        (a, b, step)
    }
}

/// Map an exception class name to whether it catches `kind`
/// (`except ValueError:` checks).
fn exception_kind_matches(class: &str, kind: PyExceptionKind) -> bool {
    match kind {
        PyExceptionKind::UnsafeContext
        | PyExceptionKind::UnsafeModule
        | PyExceptionKind::UnsafeClass
        | PyExceptionKind::UnsafeInstance
        | PyExceptionKind::UnsafeFunction => return false,
        _ => {}
    }
    match class {
        "Exception" | "BaseException" => true,
        "ValueError" => kind == PyExceptionKind::ValueError,
        "TypeError" => kind == PyExceptionKind::TypeError,
        "NameError" => kind == PyExceptionKind::NameError,
        "AttributeError" => kind == PyExceptionKind::AttributeError,
        "KeyError" => kind == PyExceptionKind::KeyError,
        "IndexError" => kind == PyExceptionKind::IndexError,
        "ZeroDivisionError" => kind == PyExceptionKind::ZeroDivisionError,
        "ImportError" => kind == PyExceptionKind::ImportError,
        "RuntimeError" => kind == PyExceptionKind::RuntimeError,
        "RecursionError" => kind == PyExceptionKind::RecursionError,
        "AssertionError" => kind == PyExceptionKind::AssertionError,
        "OverflowError" => kind == PyExceptionKind::OverflowError,
        "StopIteration" => kind == PyExceptionKind::StopIteration,
        "UnboundLocalError" => kind == PyExceptionKind::UnboundLocalError,
        _ => false,
    }
}

fn kind_from_name(name: &str) -> Option<PyExceptionKind> {
    match name {
        "SyntaxError" => Some(PyExceptionKind::SyntaxError),
        "ValueError" => Some(PyExceptionKind::ValueError),
        "NameError" => Some(PyExceptionKind::NameError),
        "UnboundLocalError" => Some(PyExceptionKind::UnboundLocalError),
        "TypeError" => Some(PyExceptionKind::TypeError),
        "AttributeError" => Some(PyExceptionKind::AttributeError),
        "KeyError" => Some(PyExceptionKind::KeyError),
        "IndexError" => Some(PyExceptionKind::IndexError),
        "ZeroDivisionError" => Some(PyExceptionKind::ZeroDivisionError),
        "ImportError" => Some(PyExceptionKind::ImportError),
        "RuntimeError" => Some(PyExceptionKind::RuntimeError),
        "RecursionError" => Some(PyExceptionKind::RecursionError),
        "AssertionError" => Some(PyExceptionKind::AssertionError),
        "OverflowError" => Some(PyExceptionKind::OverflowError),
        "StopIteration" => Some(PyExceptionKind::StopIteration),
        "UnsafeContextError" => Some(PyExceptionKind::UnsafeContext),
        "UnsafeModuleError" => Some(PyExceptionKind::UnsafeModule),
        "UnsafeClassError" => Some(PyExceptionKind::UnsafeClass),
        "UnsafeInstanceError" => Some(PyExceptionKind::UnsafeInstance),
        "UnsafeFunctionError" => Some(PyExceptionKind::UnsafeFunction),
        _ => None,
    }
}

/// Build the exception *value* bound by `except ... as e` (a marked object
/// carrying the kind and args).
pub fn exception_value(e: &PyError) -> Value {
    let mut o = Object::new();
    o.insert(M_EXCEPTION.to_string(), Value::Str(e.kind.name().to_string()));
    let args = if e.args.is_empty() {
        if e.message.is_empty() {
            Vec::new()
        } else {
            vec![Value::Str(e.message.clone())]
        }
    } else {
        e.args.clone()
    };
    o.insert(M_EXCEPTION_ARGS.to_string(), Value::Array(args));
    Value::Object(o)
}

/// `str(exc)`: the first arg, or `str(tuple)` for several args (CPython's
/// `BaseException.__str__`).
pub fn exception_message(args: &[Value]) -> String {
    match args.len() {
        0 => String::new(),
        1 => args[0].to_string(),
        _ => Value::Tuple(args.to_vec()).to_string(),
    }
}
