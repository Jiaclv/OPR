//! AST for the Python subset accepted by `safe_eval` (unit: tools-c).
//!
//! Python implements the safe_eval restrictions by compiling the source to
//! bytecode and checking the opcodes against `_CONST_OPCODES` / `_EXPR_OPCODES`
//! / `_SAFE_OPCODES` (see `odoo/tools/safe_eval/evaluation.py`). The Rust port
//! has no bytecode: the parser produces this AST instead, and every node maps
//! back to the CPython opcode name(s) that would implement it
//! ([`Expr::opcode_names`], [`Stmt::opcode_names`]), so
//! `assert_valid_codeobj` can reject the same constructs with the same
//! `ValueError("forbidden opcode(s) in ...")` message.

use odoo::prelude::*;

/// `'eval'` or `'exec'`, the two compile modes of `compile_codeobj`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalMode {
    Eval,
    Exec,
}

impl EvalMode {
    pub fn parse(mode: &str) -> Option<EvalMode> {
        match mode {
            "eval" => Some(EvalMode::Eval),
            "exec" => Some(EvalMode::Exec),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            EvalMode::Eval => "eval",
            EvalMode::Exec => "exec",
        }
    }
}

/// A parsed "code object": the Rust stand-in for `types.CodeType`.
#[derive(Debug, Clone)]
pub struct CodeObj {
    /// Compile mode.
    pub mode: EvalMode,
    /// The parsed body (a single expression in `eval` mode).
    pub body: Vec<Stmt>,
    /// Expression for `eval` mode (`None` for `exec`).
    pub expression: Option<Expr>,
    /// Pseudo-filename, shown in error messages.
    pub filename: String,
    /// Every identifier-like name occurring in the code (`co_names` stand-in),
    /// collected by `assert_no_dunder_name`.
    pub names: Vec<String>,
    /// 1-based source line each top-level statement starts at (best effort,
    /// for SyntaxError reports).
    pub lines: Vec<u32>,
    /// The original source, kept so error reports can show the offending line
    /// (the `error_line` field of Python's SyntaxError).
    pub source: String,
}

/// Function parameters: `def f(a, b=1, *args, c, d=2, **kwargs)`.
#[derive(Debug, Clone, Default)]
pub struct Params {
    /// Positional and keyword-only parameter names.
    pub names: Vec<String>,
    /// Default values, aligned with the trailing entries of `names`
    /// (`name -> default`); defaults are expressions evaluated at definition time.
    pub defaults: Vec<(usize, Expr)>,
    /// Name of the `*args` parameter, if any.
    pub vararg: Option<String>,
    /// Name of the `**kwargs` parameter, if any.
    pub kwarg: Option<String>,
    /// Number of parameters before the `*` marker (positional-only section).
    pub pos_count: usize,
}

impl Params {
    /// Names without their defaults.
    pub fn required_names(&self) -> impl Iterator<Item = &String> {
        let defaults_from = self.defaults.first().map(|(i, _)| *i).unwrap_or(self.names.len());
        self.names[..defaults_from].iter()
    }
}

/// The target of an assignment, `for` loop variable, `del` name or except name.
#[derive(Debug, Clone)]
pub enum Target {
    Name(String),
    /// `(a, b)` / `[a, b]`, possibly with a starred element.
    Tuple(Vec<Target>),
    /// `a *rest` inside a tuple target.
    Starred(Box<Target>),
    /// `d[key] = value` (`STORE_SUBSCR`; Python whitelist allows it).
    Subscript { obj: Expr, index: Expr },
    /// Attribute stores are rejected (`STORE_ATTR` is blacklisted); kept as a
    /// variant so the parser can produce the exact Python error.
    Attribute { obj: Expr, attr: String },
}

/// A function/lambda definition (the Rust stand-in of a nested code object).
#[derive(Debug, Clone)]
pub struct FuncDef {
    pub name: String,
    pub params: Params,
    pub body: Vec<Stmt>,
    /// Lambda bodies are a single expression (implicit return).
    pub lambda_expr: Option<Expr>,
    /// Decorators, applied in reverse order to the created function value.
    pub decorators: Vec<Expr>,
}

#[derive(Debug, Clone)]
pub struct Keyword {
    pub name: Option<String>,
    pub value: Expr,
}

#[derive(Debug, Clone)]
pub struct Comprehension {
    pub target: Target,
    pub iter: Expr,
    pub ifs: Vec<Expr>,
}

/// One `{expr!conv:spec}` piece of an f-string.
#[derive(Debug, Clone)]
pub struct FormattedValue {
    pub value: Expr,
    /// `!r` / `!s` / `!a` conversion.
    pub conversion: Option<char>,
    /// Format spec after `:` (literal text only; nested `{}` in the spec is
    /// not supported).
    pub spec: Option<String>,
}

/// Right-hand side parts of an f-string.
#[derive(Debug, Clone)]
pub enum JStrPart {
    Literal(String),
    Value(FormattedValue),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOpKind {
    Add,
    Sub,
    Mult,
    Div,
    FloorDiv,
    Mod,
    Pow,
    MatMult,
    LShift,
    RShift,
    BitAnd,
    BitOr,
    BitXor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOpKind {
    Not,
    UAdd,
    USub,
    Invert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolOpKind {
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOpKind {
    Eq,
    NotEq,
    Lt,
    LtE,
    Gt,
    GtE,
    Is,
    IsNot,
    In,
    NotIn,
}

#[derive(Debug, Clone)]
pub enum Expr {
    /// `ast.Constant`: `None`, bool, int, float, str, bytes (complex is
    /// rejected by the lexer: no `Value` representation).
    Constant(Value),
    Name(String),
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Dict {
        /// `None` marks a `**mapping` unpack (keys are aligned with values).
        keys: Vec<Option<Expr>>,
        values: Vec<Expr>,
    },
    Set(Vec<Expr>),
    BinOp {
        left: Box<Expr>,
        op: BinOpKind,
        right: Box<Expr>,
        /// `True` when used as an in-place operator (`x += 1`, `INPLACE_*`).
        inplace: bool,
    },
    UnaryOp {
        op: UnaryOpKind,
        operand: Box<Expr>,
    },
    BoolOp {
        op: BoolOpKind,
        values: Vec<Expr>,
    },
    Compare {
        left: Box<Expr>,
        ops: Vec<CmpOpKind>,
        comparators: Vec<Expr>,
    },
    IfExp {
        test: Box<Expr>,
        body: Box<Expr>,
        orelse: Box<Expr>,
    },
    Lambda {
        params: Params,
        body: Box<Expr>,
    },
    Call {
        func: Box<Expr>,
        args: Vec<Expr>,
        keywords: Vec<Keyword>,
    },
    /// `*iterable` inside a call argument list or a list/set literal.
    Starred(Box<Expr>),
    Attribute {
        value: Box<Expr>,
        attr: String,
    },
    Subscript {
        value: Box<Expr>,
        slice: Box<Expr>,
    },
    /// `ast.Slice`: the `1:2:3` inside a subscript.
    Slice {
        lower: Option<Box<Expr>>,
        upper: Option<Box<Expr>>,
        step: Option<Box<Expr>>,
    },
    ListComp {
        elt: Box<Expr>,
        generators: Vec<Comprehension>,
    },
    SetComp {
        elt: Box<Expr>,
        generators: Vec<Comprehension>,
    },
    DictComp {
        key: Box<Expr>,
        value: Box<Expr>,
        generators: Vec<Comprehension>,
    },
    /// `ast.GeneratorExp`: `(x for x in y)`, or the bare `f(x for x in y)`
    /// call argument. Evaluated eagerly into a list (the builtins consume it
    /// at once; nothing in a safe_eval expression can observe the laziness).
    GeneratorExp {
        elt: Box<Expr>,
        generators: Vec<Comprehension>,
    },
    /// f-string (`FORMAT_VALUE`, `BUILD_STRING`).
    JoinedStr {
        parts: Vec<JStrPart>,
    },
    /// `(x := expr)`; Python allows it, the opcodes are whitelisted.
    NamedExpr {
        target: Box<Expr>,
        value: Box<Expr>,
    },
    /// `yield` / `yield from`: generators are not supported by the Rust
    /// interpreter (no resumable frames); the parser rejects them.
    Yield(Option<Box<Expr>>),
    /// `await expr`; parsed so the opcode check can reject it like Python does.
    Await(Box<Expr>),
}

#[derive(Debug, Clone)]
pub struct ExceptHandler {
    /// The exception expression (`Exception`); `None` for a bare `except:`.
    pub type_: Option<Expr>,
    /// `as name` binding.
    pub name: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Expr(Expr),
    Assign {
        targets: Vec<Target>,
        value: Expr,
    },
    AugAssign {
        target: Target,
        op: BinOpKind,
        value: Expr,
    },
    Return(Option<Expr>),
    If {
        test: Expr,
        body: Vec<Stmt>,
        orelse: Vec<Stmt>,
    },
    While {
        test: Expr,
        body: Vec<Stmt>,
        orelse: Vec<Stmt>,
    },
    For {
        target: Target,
        iter: Expr,
        body: Vec<Stmt>,
        orelse: Vec<Stmt>,
    },
    Break,
    Continue,
    Pass,
    FunctionDef(FuncDef),
    /// `lambda` and `def` create functions; classes are rejected by the opcode
    /// check (`LOAD_BUILD_CLASS` is not whitelisted) — kept so the parser can
    /// produce the exact Python error.
    ClassDef {
        name: String,
        body: Vec<Stmt>,
    },
    Raise {
        exc: Option<Expr>,
        cause: Option<Expr>,
    },
    Try {
        body: Vec<Stmt>,
        handlers: Vec<ExceptHandler>,
        orelse: Vec<Stmt>,
        finalbody: Vec<Stmt>,
    },
    Assert {
        test: Expr,
        msg: Option<Expr>,
    },
    Delete {
        targets: Vec<Target>,
    },
    /// `import x` / `from x import y`: parsed so the opcode check rejects them
    /// exactly like Python (`IMPORT_NAME` is blacklisted).
    Import {
        names: Vec<String>,
        from: Option<String>,
    },
    /// `global` / `nonlocal`: `STORE_GLOBAL`/`DELETE_GLOBAL` are blacklisted;
    /// parsed to produce the same rejection.
    GlobalLike {
        keyword: &'static str,
        names: Vec<String>,
    },
    /// `with` / `async with`: `SETUP_WITH` etc. are not whitelisted.
    With {
        body: Vec<Stmt>,
    },
    /// `async def`: rejected (`GET_AWAITABLE` machinery is not whitelisted).
    AsyncFunctionDef(FuncDef),
    /// `async for`, `async with` inside `async def`, or a bare `match`:
    /// parsed so the checks can reject them.
    Unsupported {
        keyword: &'static str,
    },
}

impl Expr {
    /// The CPython (3.12-ish) opcode names that implement this node; used by
    /// `assert_valid_codeobj` to build its "forbidden opcode(s)" message.
    pub fn opcode_names(&self) -> &'static [&'static str] {
        match self {
            Expr::Constant(_) => &["LOAD_CONST", "RETURN_CONST", "LOAD_SMALL_INT"],
            Expr::Name(_) => &["LOAD_NAME"],
            Expr::Tuple(elts) => {
                if elts.iter().any(|e| matches!(e, Expr::Starred(_))) {
                    &["BUILD_TUPLE", "LIST_EXTEND"]
                } else {
                    &["BUILD_TUPLE"]
                }
            }
            Expr::List(elts) => {
                if elts.iter().any(|e| matches!(e, Expr::Starred(_))) {
                    &["BUILD_LIST", "LIST_EXTEND"]
                } else {
                    &["BUILD_LIST"]
                }
            }
            Expr::Dict { keys, .. } => {
                if keys.iter().any(Option::is_none) {
                    &["BUILD_MAP", "DICT_UPDATE"]
                } else {
                    &["BUILD_MAP", "BUILD_CONST_KEY_MAP"]
                }
            }
            Expr::Set(elts) => {
                if elts.iter().any(|e| matches!(e, Expr::Starred(_))) {
                    &["BUILD_SET", "SET_UPDATE"]
                } else {
                    &["BUILD_SET"]
                }
            }
            Expr::BinOp { .. } => &["BINARY_OP"],
            Expr::UnaryOp { .. } => &["UNARY_POSITIVE", "UNARY_NEGATIVE", "UNARY_NOT", "UNARY_INVERT"],
            Expr::BoolOp { .. } => &["TO_BOOL", "POP_JUMP_IF_FALSE", "POP_JUMP_IF_TRUE"],
            Expr::Compare { ops, .. } => match ops.first() {
                Some(CmpOpKind::Is) | Some(CmpOpKind::IsNot) => &["IS_OP", "TO_BOOL"],
                Some(CmpOpKind::In) | Some(CmpOpKind::NotIn) => &["CONTAINS_OP", "TO_BOOL"],
                _ => &["COMPARE_OP", "TO_BOOL"],
            },
            Expr::IfExp { .. } => &["POP_JUMP_FORWARD_IF_FALSE"],
            Expr::Lambda { .. } => &["MAKE_FUNCTION", "SET_FUNCTION_ATTRIBUTE", "STORE_NAME"],
            Expr::Call { func, .. } => {
                if matches!(**func, Expr::Attribute { .. }) {
                    &["LOAD_ATTR", "CALL", "KW_NAMES"]
                } else {
                    &["PUSH_NULL", "LOAD_NAME", "CALL", "KW_NAMES"]
                }
            }
            Expr::Starred(_) => &["LIST_EXTEND", "DICT_MERGE"],
            Expr::Attribute { .. } => &["LOAD_ATTR"],
            Expr::Subscript { slice, .. } => match &**slice {
                Expr::Slice { .. } => &["BINARY_SLICE"],
                _ => &["BINARY_SUBSCR"],
            },
            Expr::Slice { .. } => &["BUILD_SLICE"],
            Expr::ListComp { .. } => &["GET_ITER", "FOR_ITER", "LIST_APPEND"],
            Expr::SetComp { .. } => &["GET_ITER", "FOR_ITER", "SET_ADD"],
            Expr::DictComp { .. } => &["GET_ITER", "FOR_ITER", "MAP_ADD"],
            Expr::GeneratorExp { .. } => {
                &["RETURN_GENERATOR", "GET_ITER", "FOR_ITER", "END_FOR", "YIELD_VALUE"]
            }
            Expr::JoinedStr { parts } => {
                if parts.iter().any(|p| matches!(p, JStrPart::Value(v) if v.spec.is_some())) {
                    &["FORMAT_WITH_SPEC", "FORMAT_VALUE", "BUILD_STRING"]
                } else {
                    &["FORMAT_SIMPLE", "FORMAT_VALUE", "BUILD_STRING"]
                }
            }
            Expr::NamedExpr { .. } => &["COPY", "STORE_NAME"],
            Expr::Yield(_) => &["YIELD_VALUE", "RETURN_GENERATOR"],
            Expr::Await(_) => &["GET_AWAITABLE", "SEND"],
        }
    }

    /// Collect every identifier-like name of the expression (`co_names`).
    pub fn collect_names(&self, out: &mut Vec<String>) {
        match self {
            Expr::Constant(_) => {}
            Expr::Name(id) => out.push(id.clone()),
            Expr::Tuple(es) | Expr::List(es) | Expr::Set(es) => es.iter().for_each(|e| e.collect_names(out)),
            Expr::Dict { keys, values } => {
                keys.iter().flatten().for_each(|k| k.collect_names(out));
                values.iter().for_each(|v| v.collect_names(out));
            }
            Expr::BinOp { left, right, .. } => {
                left.collect_names(out);
                right.collect_names(out);
            }
            Expr::UnaryOp { operand, .. } => operand.collect_names(out),
            Expr::BoolOp { values, .. } => values.iter().for_each(|v| v.collect_names(out)),
            Expr::Compare { left, comparators, .. } => {
                left.collect_names(out);
                comparators.iter().for_each(|v| v.collect_names(out));
            }
            Expr::IfExp { test, body, orelse } => {
                test.collect_names(out);
                body.collect_names(out);
                orelse.collect_names(out);
            }
            Expr::Lambda { params, body } => {
                params.names.iter().for_each(|n| out.push(n.clone()));
                if let Some(v) = &params.vararg {
                    out.push(v.clone());
                }
                if let Some(v) = &params.kwarg {
                    out.push(v.clone());
                }
                body.collect_names(out);
            }
            Expr::Call { func, args, keywords } => {
                func.collect_names(out);
                args.iter().for_each(|a| a.collect_names(out));
                keywords.iter().for_each(|k| k.value.collect_names(out));
            }
            Expr::Starred(v) | Expr::Await(v) => v.collect_names(out),
            Expr::Attribute { value, attr } => {
                value.collect_names(out);
                out.push(attr.clone());
            }
            Expr::Subscript { value, slice } => {
                value.collect_names(out);
                slice.collect_names(out);
            }
            Expr::Slice { lower, upper, step } => {
                lower.iter().for_each(|e| e.collect_names(out));
                upper.iter().for_each(|e| e.collect_names(out));
                step.iter().for_each(|e| e.collect_names(out));
            }
            Expr::ListComp { elt, generators }
            | Expr::SetComp { elt, generators }
            | Expr::GeneratorExp { elt, generators } => {
                elt.collect_names(out);
                generators.iter().for_each(|g| {
                    g.target.collect_names_expr(out);
                    g.iter.collect_names(out);
                    g.ifs.iter().for_each(|i| i.collect_names(out));
                });
            }
            Expr::DictComp { key, value, generators } => {
                key.collect_names(out);
                value.collect_names(out);
                generators.iter().for_each(|g| {
                    g.target.collect_names_expr(out);
                    g.iter.collect_names(out);
                    g.ifs.iter().for_each(|i| i.collect_names(out));
                });
            }
            Expr::JoinedStr { parts } => parts.iter().for_each(|p| match p {
                JStrPart::Literal(_) => {}
                JStrPart::Value(v) => v.value.collect_names(out),
            }),
            Expr::NamedExpr { target, value } => {
                target.collect_names(out);
                value.collect_names(out);
            }
            Expr::Yield(v) => {
                if let Some(v) = v {
                    v.collect_names(out);
                }
            }
        }
    }
}

impl Target {
    /// Names of a target for the dunder check.
    pub fn collect_names_expr(&self, out: &mut Vec<String>) {
        match self {
            Target::Name(id) => out.push(id.clone()),
            Target::Tuple(parts) => parts.iter().for_each(|t| t.collect_names_expr(out)),
            Target::Starred(t) => t.collect_names_expr(out),
            Target::Subscript { obj, index } => {
                obj.collect_names(out);
                index.collect_names(out);
            }
            Target::Attribute { obj, attr } => {
                obj.collect_names(out);
                out.push(attr.clone());
            }
        }
    }
}

impl Stmt {
    /// The CPython opcode names that implement this statement.
    pub fn opcode_names(&self) -> &'static [&'static str] {
        match self {
            Stmt::Expr(e) => match e {
                Expr::Call { .. } => &["PUSH_NULL", "CALL"],
                _ => &["LOAD_CONST", "POP_TOP"],
            },
            Stmt::Assign { .. } => &["STORE_NAME", "STORE_FAST", "STORE_SUBSCR", "UNPACK_SEQUENCE"],
            Stmt::AugAssign { .. } => &["BINARY_OP", "STORE_NAME"],
            Stmt::Return(_) => &["RETURN_VALUE"],
            Stmt::If { .. } => &["POP_JUMP_FORWARD_IF_FALSE", "JUMP_FORWARD"],
            Stmt::While { .. } => &["JUMP_BACKWARD", "POP_JUMP_FORWARD_IF_FALSE"],
            Stmt::For { .. } => &["GET_ITER", "FOR_ITER", "END_FOR", "STORE_NAME"],
            Stmt::Break => &["POP_JUMP_FORWARD_IF_FALSE"],
            Stmt::Continue => &["JUMP_BACKWARD"],
            Stmt::Pass => &[],
            Stmt::FunctionDef(f) => {
                if f.decorators.is_empty() {
                    &["MAKE_FUNCTION", "SET_FUNCTION_ATTRIBUTE", "STORE_NAME"]
                } else {
                    &["MAKE_FUNCTION", "SET_FUNCTION_ATTRIBUTE", "CALL", "STORE_NAME"]
                }
            }
            Stmt::ClassDef { .. } => &["LOAD_BUILD_CLASS", "MAKE_FUNCTION", "CALL", "STORE_NAME"],
            Stmt::Raise { .. } => &["RAISE_VARARGS"],
            Stmt::Try { .. } => &["SETUP_FINALLY", "POP_EXCEPT", "CHECK_EXC_MATCH", "PUSH_EXC_INFO", "RERAISE"],
            Stmt::Assert { .. } => &["POP_JUMP_FORWARD_IF_TRUE", "RAISE_VARARGS", "LOAD_ASSERTION_ERROR"],
            Stmt::Delete { .. } => &["DELETE_NAME", "DELETE_FAST"],
            Stmt::Import { .. } => &["IMPORT_NAME", "IMPORT_FROM", "IMPORT_STAR"],
            Stmt::GlobalLike { keyword, .. } => {
                if *keyword == "global" {
                    &["STORE_GLOBAL", "DELETE_GLOBAL"]
                } else {
                    &["STORE_DEREF"]
                }
            }
            Stmt::With { .. } => &["SETUP_WITH", "WITH_EXCEPT_START", "LOAD_COMMON_CONSTANT"],
            Stmt::AsyncFunctionDef(_) => &["RETURN_GENERATOR", "GET_AWAITABLE", "SEND", "MAKE_FUNCTION"],
            Stmt::Unsupported { keyword } => {
                if *keyword == "match" {
                    &["MATCH_CLASS", "MATCH_MAPPING"]
                } else {
                    &["GET_AWAITABLE", "SEND"]
                }
            }
        }
    }

    /// Collect the expression names of the statement.
    pub fn collect_names(&self, out: &mut Vec<String>) {
        match self {
            Stmt::Expr(e) => e.collect_names(out),
            Stmt::Assign { targets, value } => {
                targets.iter().for_each(|t| t.collect_names_expr(out));
                value.collect_names(out);
            }
            Stmt::AugAssign { target, value, .. } => {
                target.collect_names_expr(out);
                value.collect_names(out);
            }
            Stmt::Return(e) => {
                if let Some(e) = e {
                    e.collect_names(out);
                }
            }
            Stmt::If { test, body, orelse } => {
                test.collect_names(out);
                body.iter().for_each(|s| s.collect_names(out));
                orelse.iter().for_each(|s| s.collect_names(out));
            }
            Stmt::While { test, body, orelse } => {
                test.collect_names(out);
                body.iter().for_each(|s| s.collect_names(out));
                orelse.iter().for_each(|s| s.collect_names(out));
            }
            Stmt::For { target, iter, body, orelse } => {
                target.collect_names_expr(out);
                iter.collect_names(out);
                body.iter().for_each(|s| s.collect_names(out));
                orelse.iter().for_each(|s| s.collect_names(out));
            }
            Stmt::Break | Stmt::Continue | Stmt::Pass => {}
            Stmt::FunctionDef(f) | Stmt::AsyncFunctionDef(f) => {
                out.push(f.name.clone());
                f.params.names.iter().for_each(|n| out.push(n.clone()));
                if let Some(v) = &f.params.vararg {
                    out.push(v.clone());
                }
                if let Some(v) = &f.params.kwarg {
                    out.push(v.clone());
                }
                f.decorators.iter().for_each(|d| d.collect_names(out));
                f.body.iter().for_each(|s| s.collect_names(out));
                if let Some(e) = &f.lambda_expr {
                    e.collect_names(out);
                }
            }
            Stmt::ClassDef { name, body } => {
                out.push(name.clone());
                body.iter().for_each(|s| s.collect_names(out));
            }
            Stmt::Raise { exc, cause } => {
                exc.iter().for_each(|e| e.collect_names(out));
                cause.iter().for_each(|e| e.collect_names(out));
            }
            Stmt::Try { body, handlers, orelse, finalbody } => {
                body.iter().for_each(|s| s.collect_names(out));
                handlers.iter().for_each(|h| {
                    h.type_.iter().for_each(|t| t.collect_names(out));
                    if let Some(n) = &h.name {
                        out.push(n.clone());
                    }
                    h.body.iter().for_each(|s| s.collect_names(out));
                });
                orelse.iter().for_each(|s| s.collect_names(out));
                finalbody.iter().for_each(|s| s.collect_names(out));
            }
            Stmt::Assert { test, msg } => {
                test.collect_names(out);
                msg.iter().for_each(|m| m.collect_names(out));
            }
            Stmt::Delete { targets } => targets.iter().for_each(|t| t.collect_names_expr(out)),
            Stmt::Import { names, from } => {
                names.iter().for_each(|n| {
                    for part in n.split('.') {
                        out.push(part.to_string());
                    }
                });
                if let Some(f) = from {
                    out.push(f.clone());
                }
            }
            Stmt::GlobalLike { names, .. } => names.iter().for_each(|n| out.push(n.clone())),
            Stmt::With { body } => body.iter().for_each(|s| s.collect_names(out)),
            Stmt::Unsupported { .. } => {}
        }
    }
}
