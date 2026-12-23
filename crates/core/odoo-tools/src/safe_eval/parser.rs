//! Recursive-descent parser for the Python subset accepted by `safe_eval`
//! (unit: tools-c).
//!
//! The grammar mirrors what CPython compiles with opcodes inside
//! `_SAFE_OPCODES`. Constructs whose opcodes are blacklisted (`import`,
//! `global`, `class`, `x.y = ...`, generators, ...) are *parsed* like CPython
//! does and then rejected by `assert_valid_codeobj` with the same
//! `ValueError("forbidden opcode(s) ...")` message, instead of failing at
//! parse time with a less faithful error.

use super::ast::*;
use super::lexer::{syntax_error, tokenize, RawJStr, Tok, Token};
use odoo::prelude::*;
use std::cell::Cell;

const MAX_DEPTH: u32 = 100;

/// Parse `src` into a [`CodeObj`], like `compile_codeobj` in CPython.
pub fn parse(src: &str, filename: &str, mode: EvalMode) -> Result<CodeObj, OdooError> {
    let mut src = src.to_string();
    if mode == EvalMode::Eval {
        src = src.trim().to_string();
        if src.is_empty() {
            return Err(syntax_error("invalid syntax", filename, 1));
        }
    }
    let tokens = tokenize(&src, mode, filename)?;
    let mut p = Parser {
        tokens,
        pos: 0,
        depth: Cell::new(0),
        filename: filename.to_string(),
    };
    let (body, expression) = match mode {
        EvalMode::Eval => {
            let expr = p.parse_expr()?;
            // the lexer terminates the logical line
            while p.eat(&Tok::Newline) {}
            p.expect_end()?;
            (Vec::new(), Some(expr))
        }
        EvalMode::Exec => {
            let body = p.parse_statements()?;
            p.expect_end()?;
            (body, None)
        }
    };
    let mut names = Vec::new();
    for stmt in &body {
        stmt.collect_names(&mut names);
    }
    if let Some(e) = &expression {
        e.collect_names(&mut names);
    }
    let mut lines = Vec::new();
    for stmt in &body {
        let _ = stmt;
        lines.push(1); // per-statement lines are approximated by error-time tokens
    }
    Ok(CodeObj {
        mode,
        body,
        expression,
        filename: filename.to_string(),
        names,
        lines,
        source: src,
    })
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: Cell<u32>,
    filename: String,
}

impl Parser {
    fn err(&self, message: &str) -> OdooError {
        let line = self.tokens.get(self.pos).map(|t| t.line).unwrap_or(1);
        syntax_error(message, &self.filename, line)
    }

    fn enter(&self) -> Result<(), OdooError> {
        let d = self.depth.get() + 1;
        if d > MAX_DEPTH {
            return Err(self.err("expression is too deeply nested"));
        }
        self.depth.set(d);
        Ok(())
    }

    fn leave(&self) {
        self.depth.set(self.depth.get() - 1);
    }

    fn peek(&self) -> &Tok {
        &self.tokens[self.pos.min(self.tokens.len() - 1)].tok
    }

    fn peek_at(&self, off: usize) -> &Tok {
        &self.tokens[(self.pos + off).min(self.tokens.len() - 1)].tok
    }

    fn next(&mut self) -> Tok {
        let tok = self.peek().clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        tok
    }

    fn at_end(&self) -> bool {
        matches!(self.peek(), Tok::EndMarker)
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == tok {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, tok: &Tok) -> Result<(), OdooError> {
        if self.eat(tok) {
            Ok(())
        } else {
            Err(self.err(&format!(
                "invalid syntax: expected {}, found {}",
                tok.describe(),
                self.peek().describe()
            )))
        }
    }

    fn expect_end(&mut self) -> Result<(), OdooError> {
        if self.at_end() {
            Ok(())
        } else {
            Err(self.err(&format!(
                "invalid syntax: unexpected {}",
                self.peek().describe()
            )))
        }
    }

    fn expect_name(&mut self) -> Result<String, OdooError> {
        match self.next() {
            Tok::Name(n) => Ok(n),
            other => Err(self.err(&format!(
                "invalid syntax: expected a name, found {}",
                other.describe()
            ))),
        }
    }

    fn expect_newline(&mut self) -> Result<(), OdooError> {
        // optional semicolons, then a NEWLINE or EOF
        while self.eat(&Tok::Semi) {}
        match self.peek() {
            Tok::Newline | Tok::EndMarker | Tok::Dedent => {
                if self.peek() == &Tok::Newline {
                    self.pos += 1;
                }
                Ok(())
            }
            _ => Err(self.err(&format!(
                "invalid syntax: expected end of line, found {}",
                self.peek().describe()
            ))),
        }
    }

    // ---------- statements ----------

    fn parse_statements(&mut self) -> Result<Vec<Stmt>, OdooError> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Tok::EndMarker => break,
                Tok::Newline => {
                    self.pos += 1;
                }
                Tok::Dedent => {
                    self.pos += 1;
                }
                Tok::Indent => {
                    self.pos += 1;
                }
                _ => out.push(self.parse_statement()?),
            }
        }
        Ok(out)
    }

    /// One statement or a suite with its indentation block.
    fn parse_statement(&mut self) -> Result<Stmt, OdooError> {
        self.enter()?;
        let result = self.parse_statement_inner();
        self.leave();
        result
    }

    fn parse_statement_inner(&mut self) -> Result<Stmt, OdooError> {
        let mut decorators = Vec::new();
        while self.peek() == &Tok::At {
            self.pos += 1;
            decorators.push(self.parse_expr()?);
            self.expect_newline()?;
        }
        let mut stmt = self.parse_statement_core()?;
        if let Stmt::FunctionDef(f) = &mut stmt {
            f.decorators = decorators;
        } else if !decorators.is_empty() {
            return Err(self.err("invalid syntax: decorators are only allowed on functions"));
        }
        Ok(stmt)
    }

    fn parse_statement_core(&mut self) -> Result<Stmt, OdooError> {
        match self.peek().clone() {
            Tok::KwPass => {
                self.pos += 1;
                self.expect_newline()?;
                Ok(Stmt::Pass)
            }
            Tok::KwBreak => {
                self.pos += 1;
                self.expect_newline()?;
                Ok(Stmt::Break)
            }
            Tok::KwContinue => {
                self.pos += 1;
                self.expect_newline()?;
                Ok(Stmt::Continue)
            }
            Tok::KwReturn => {
                self.pos += 1;
                let value = match self.peek() {
                    Tok::Newline | Tok::Semi | Tok::EndMarker | Tok::Dedent => None,
                    _ => Some(self.parse_expr()?),
                };
                self.expect_newline()?;
                Ok(Stmt::Return(value))
            }
            Tok::KwIf => self.parse_if(),
            Tok::KwWhile => self.parse_while(),
            Tok::KwFor => self.parse_for(false),
            Tok::KwDef => {
                let f = self.parse_def()?;
                Ok(Stmt::FunctionDef(f))
            }
            Tok::KwTry => self.parse_try(),
            Tok::KwRaise => self.parse_raise(),
            Tok::KwAssert => self.parse_assert(),
            Tok::KwDel => self.parse_del(),
            Tok::KwImport | Tok::KwFrom => self.parse_import(),
            Tok::KwGlobal | Tok::KwNonlocal => self.parse_global_like(),
            Tok::KwClass => self.parse_class(),
            Tok::KwWith => self.parse_with(false),
            Tok::KwAsync => self.parse_async(),
            Tok::Name(ref n) if n == "match" || n == "case" => {
                // soft keywords: reject only when used as match-case statements
                match self.peek_at(1) {
                    Tok::Name(_) | Tok::LParen | Tok::LBracket | Tok::LBrace | Tok::Str(_)
                    | Tok::Int(_) | Tok::Float(_) | Tok::FString(_) => {
                        if n == "match" {
                            Err(self.err("match-case statements are not supported"))
                        } else {
                            self.parse_simple_line()
                        }
                    }
                    _ => self.parse_simple_line(),
                }
            }
            _ => self.parse_simple_line(),
        }
    }

    fn parse_if(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1; // if
        let test = self.parse_expr()?;
        self.expect(&Tok::Colon)?;
        let body = self.parse_suite()?;
        let orelse = if self.peek() == &Tok::KwElif {
            vec![self.parse_elif()?]
        } else if self.eat(&Tok::KwElse) {
            self.expect(&Tok::Colon)?;
            self.parse_suite()?
        } else {
            Vec::new()
        };
        Ok(Stmt::If { test, body, orelse })
    }

    /// Parse an `elif` chain into nested `Stmt::If` (the current token is
    /// `elif`).
    fn parse_elif(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1;
        let test = self.parse_expr()?;
        self.expect(&Tok::Colon)?;
        let body = self.parse_suite()?;
        let orelse = if self.peek() == &Tok::KwElif {
            vec![self.parse_elif()?]
        } else if self.eat(&Tok::KwElse) {
            self.expect(&Tok::Colon)?;
            self.parse_suite()?
        } else {
            Vec::new()
        };
        Ok(Stmt::If { test, body, orelse })
    }

    fn parse_while(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1;
        let test = self.parse_expr()?;
        self.expect(&Tok::Colon)?;
        let body = self.parse_suite()?;
        let orelse = if self.eat(&Tok::KwElse) {
            self.expect(&Tok::Colon)?;
            self.parse_suite()?
        } else {
            Vec::new()
        };
        Ok(Stmt::While {
            test,
            body,
            orelse,
        })
    }

    fn parse_for(&mut self, _is_async: bool) -> Result<Stmt, OdooError> {
        self.pos += 1;
        let target = self.parse_target_list()?;
        self.expect(&Tok::KwIn)?;
        let iter = self.parse_expr_list()?;
        self.expect(&Tok::Colon)?;
        let body = self.parse_suite()?;
        let orelse = if self.eat(&Tok::KwElse) {
            self.expect(&Tok::Colon)?;
            self.parse_suite()?
        } else {
            Vec::new()
        };
        Ok(Stmt::For {
            target,
            iter,
            body,
            orelse,
        })
    }

    fn parse_def(&mut self) -> Result<FuncDef, OdooError> {
        self.pos += 1; // def
        let name = self.expect_name()?;
        let params = self.parse_params()?;
        self.expect(&Tok::Colon)?;
        let body = self.parse_suite()?;
        Ok(FuncDef {
            name,
            params,
            body,
            lambda_expr: None,
            decorators: Vec::new(),
        })
    }

    fn parse_params(&mut self) -> Result<Params, OdooError> {
        self.expect(&Tok::LParen)?;
        let mut params = Params::default();
        let mut seen_star = false;
        let mut default_exprs: Vec<(String, Option<Expr>)> = Vec::new();
        loop {
            match self.peek().clone() {
                Tok::RParen => {
                    self.pos += 1;
                    break;
                }
                Tok::Star => {
                    self.pos += 1;
                    seen_star = true;
                    if self.peek() == &Tok::Comma {
                        // bare * (keyword-only marker)
                        self.pos += 1;
                        continue;
                    }
                    params.vararg = Some(self.expect_name()?);
                }
                Tok::DoubleStar => {
                    self.pos += 1;
                    params.kwarg = Some(self.expect_name()?);
                }
                Tok::Name(_) => {
                    let name = self.expect_name()?;
                    if self.eat(&Tok::Colon) {
                        // annotation: parse and discard (rare in safe_eval code)
                        self.parse_expr()?;
                    }
                    let default = if self.eat(&Tok::Eq) {
                        Some(self.parse_expr()?)
                    } else {
                        None
                    };
                    default_exprs.push((name, default));
                }
                other => {
                    return Err(self.err(&format!(
                        "invalid syntax in parameter list: found {}",
                        other.describe()
                    )))
                }
            }
            if self.eat(&Tok::Comma) {
                continue;
            }
            if self.peek() == &Tok::RParen {
                self.pos += 1;
                break;
            }
            return Err(self.err("invalid syntax in parameter list"));
        }
        for (name, default) in default_exprs {
            if !seen_star {
                params.pos_count += 1;
            }
            let idx = params.names.len();
            params.names.push(name);
            if let Some(e) = default {
                params.defaults.push((idx, e));
            }
        }
        Ok(params)
    }

    fn parse_try(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1;
        self.expect(&Tok::Colon)?;
        let body = self.parse_suite()?;
        let mut handlers = Vec::new();
        let mut orelse = Vec::new();
        let mut finalbody = Vec::new();
        loop {
            match self.peek().clone() {
                Tok::KwExcept => {
                    self.pos += 1;
                    let type_ = match self.peek() {
                        Tok::Colon => None,
                        _ => Some(self.parse_expr()?),
                    };
                    let name = if self.eat(&Tok::KwAs) {
                        Some(self.expect_name()?)
                    } else {
                        None
                    };
                    self.expect(&Tok::Colon)?;
                    let hbody = self.parse_suite()?;
                    handlers.push(ExceptHandler {
                        type_,
                        name,
                        body: hbody,
                    });
                }
                Tok::KwElse => {
                    self.pos += 1;
                    self.expect(&Tok::Colon)?;
                    orelse = self.parse_suite()?;
                }
                Tok::KwFinally => {
                    self.pos += 1;
                    self.expect(&Tok::Colon)?;
                    finalbody = self.parse_suite()?;
                    break;
                }
                _ => break,
            }
        }
        if handlers.is_empty() && finalbody.is_empty() {
            return Err(self.err("expected 'except' or 'finally' block"));
        }
        Ok(Stmt::Try {
            body,
            handlers,
            orelse,
            finalbody,
        })
    }

    fn parse_raise(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1;
        let exc = match self.peek() {
            Tok::Newline | Tok::Semi | Tok::EndMarker | Tok::Dedent => None,
            _ => Some(self.parse_expr()?),
        };
        let cause = if self.eat(&Tok::KwFrom) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        self.expect_newline()?;
        Ok(Stmt::Raise { exc, cause })
    }

    fn parse_assert(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1;
        let test = self.parse_expr()?;
        let msg = if self.eat(&Tok::Comma) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        self.expect_newline()?;
        Ok(Stmt::Assert { test, msg })
    }

    fn parse_del(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1;
        let mut targets = Vec::new();
        loop {
            targets.push(self.parse_target_atom()?);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect_newline()?;
        Ok(Stmt::Delete { targets })
    }

    fn parse_import(&mut self) -> Result<Stmt, OdooError> {
        let mut names = Vec::new();
        let mut from = None;
        if self.eat(&Tok::KwFrom) {
            let mut module = self.expect_name()?;
            while self.eat(&Tok::Dot) {
                module.push('.');
                module.push_str(&self.expect_name()?);
            }
            self.expect(&Tok::KwImport)?;
            let parenthesized = self.eat(&Tok::LParen);
            loop {
                let mut name = self.expect_name()?;
                while self.eat(&Tok::Dot) {
                    name.push('.');
                    name.push_str(&self.expect_name()?);
                }
                if self.eat(&Tok::KwAs) {
                    self.expect_name()?;
                }
                names.push(name);
                if !self.eat(&Tok::Comma) {
                    break;
                }
                if parenthesized && self.peek() == &Tok::RParen {
                    break;
                }
            }
            if parenthesized {
                self.expect(&Tok::RParen)?;
            }
            from = Some(module);
        } else {
            self.pos += 1; // import
            loop {
                let mut name = self.expect_name()?;
                while self.eat(&Tok::Dot) {
                    name.push('.');
                    name.push_str(&self.expect_name()?);
                }
                if self.eat(&Tok::KwAs) {
                    self.expect_name()?;
                }
                names.push(name);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        self.expect_newline()?;
        Ok(Stmt::Import { names, from })
    }

    fn parse_global_like(&mut self) -> Result<Stmt, OdooError> {
        let keyword: &'static str = match self.next() {
            Tok::KwGlobal => "global",
            Tok::KwNonlocal => "nonlocal",
            _ => unreachable!(),
        };
        let mut names = vec![self.expect_name()?];
        while self.eat(&Tok::Comma) {
            names.push(self.expect_name()?);
        }
        self.expect_newline()?;
        Ok(Stmt::GlobalLike { keyword, names })
    }

    fn parse_class(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1;
        let name = self.expect_name()?;
        if self.peek() == &Tok::LParen {
            // skip bases/keywords
            let mut depth = 0usize;
            loop {
                match self.next() {
                    Tok::LParen => depth += 1,
                    Tok::RParen => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    Tok::EndMarker => return Err(self.err("invalid class definition")),
                    _ => {}
                }
            }
        }
        self.expect(&Tok::Colon)?;
        let body = self.parse_suite()?;
        Ok(Stmt::ClassDef { name, body })
    }

    fn parse_with(&mut self, _is_async: bool) -> Result<Stmt, OdooError> {
        self.pos += 1;
        // skip the `expr [as name]` items up to the colon
        let mut depth = 0i32;
        loop {
            match self.peek() {
                Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
                Tok::RParen | Tok::RBracket | Tok::RBrace => depth -= 1,
                Tok::Colon if depth == 0 => break,
                Tok::EndMarker | Tok::Newline => return Err(self.err("invalid syntax")),
                _ => {}
            }
            self.pos += 1;
        }
        self.expect(&Tok::Colon)?;
        let body = self.parse_suite()?;
        Ok(Stmt::With { body })
    }

    fn parse_async(&mut self) -> Result<Stmt, OdooError> {
        self.pos += 1;
        match self.peek().clone() {
            Tok::KwDef => {
                let f = self.parse_def()?;
                Ok(Stmt::AsyncFunctionDef(f))
            }
            Tok::KwFor => {
                self.parse_for(true)?;
                Ok(Stmt::Unsupported { keyword: "async for" })
            }
            Tok::KwWith => {
                self.parse_with(true)?;
                Ok(Stmt::Unsupported { keyword: "async with" })
            }
            _ => Err(self.err("invalid syntax after 'async'")),
        }
    }

    /// Simple one-logical-line statements: expression / assignment / augmented
    /// assignment.
    fn parse_simple_line(&mut self) -> Result<Stmt, OdooError> {
        let first = self.parse_expr_list()?;
        // assignment?
        match self.peek().clone() {
            Tok::Eq => {
                let mut targets = vec![self.expr_to_target(first)?];
                let mut value = Expr::Constant(Value::Null);
                let mut rhs = None;
                while self.eat(&Tok::Eq) {
                    let e = self.parse_expr_list()?;
                    if self.peek() == &Tok::Eq {
                        targets.push(self.expr_to_target(e)?);
                    } else {
                        rhs = Some(e);
                    }
                }
                if let Some(e) = rhs {
                    value = e;
                }
                self.expect_newline()?;
                Ok(Stmt::Assign { targets, value })
            }
            Tok::PlusEq | Tok::MinusEq | Tok::StarEq | Tok::SlashEq | Tok::DoubleSlashEq
            | Tok::PercentEq | Tok::StarStarEq | Tok::LeftShiftEq | Tok::RightShiftEq
            | Tok::AmperEq | Tok::VBarEq | Tok::CircumflexEq | Tok::AtEq => {
                let op = match self.next() {
                    Tok::PlusEq => BinOpKind::Add,
                    Tok::MinusEq => BinOpKind::Sub,
                    Tok::StarEq => BinOpKind::Mult,
                    Tok::SlashEq => BinOpKind::Div,
                    Tok::DoubleSlashEq => BinOpKind::FloorDiv,
                    Tok::PercentEq => BinOpKind::Mod,
                    Tok::StarStarEq => BinOpKind::Pow,
                    Tok::LeftShiftEq => BinOpKind::LShift,
                    Tok::RightShiftEq => BinOpKind::RShift,
                    Tok::AmperEq => BinOpKind::BitAnd,
                    Tok::VBarEq => BinOpKind::BitOr,
                    Tok::CircumflexEq => BinOpKind::BitXor,
                    Tok::AtEq => BinOpKind::MatMult,
                    _ => unreachable!(),
                };
                let target = self.expr_to_target(first)?;
                let value = self.parse_expr_list()?;
                self.expect_newline()?;
                Ok(Stmt::AugAssign { target, op, value })
            }
            _ => {
                self.expect_newline()?;
                Ok(Stmt::Expr(first))
            }
        }
    }

    fn parse_suite(&mut self) -> Result<Vec<Stmt>, OdooError> {
        match self.peek().clone() {
            Tok::Newline => {
                self.pos += 1;
                self.expect(&Tok::Indent)?;
                let mut out = Vec::new();
                loop {
                    match self.peek() {
                        Tok::Dedent => {
                            self.pos += 1;
                            break;
                        }
                        Tok::EndMarker => break,
                        _ => out.push(self.parse_statement()?),
                    }
                }
                Ok(out)
            }
            _ => {
                // simple_stmt on the same line
                Ok(vec![self.parse_statement()?])
            }
        }
    }

    fn expr_to_target(&self, e: Expr) -> Result<Target, OdooError> {
        match e {
            Expr::Name(id) => Ok(Target::Name(id)),
            Expr::Tuple(elts) => Ok(Target::Tuple(
                elts.into_iter().map(|e| self.expr_to_target(e)).collect::<Result<_, _>>()?,
            )),
            Expr::List(elts) => Ok(Target::Tuple(
                elts.into_iter().map(|e| self.expr_to_target(e)).collect::<Result<_, _>>()?,
            )),
            Expr::Starred(v) => Ok(Target::Starred(Box::new(self.expr_to_target(*v)?))),
            Expr::Subscript { value, slice } => Ok(Target::Subscript {
                obj: *value,
                index: *slice,
            }),
            Expr::Attribute { value, attr } => Ok(Target::Attribute {
                obj: *value,
                attr,
            }),
            _ => Err(self.err("invalid syntax: cannot assign to this expression")),
        }
    }

    fn parse_target_atom(&mut self) -> Result<Target, OdooError> {
        let e = self.parse_expr_list()?;
        self.expr_to_target(e)
    }

    /// Comma-separated expressions (tuples without parentheses, assignment RHS).
    fn parse_expr_list(&mut self) -> Result<Expr, OdooError> {
        self.enter()?;
        let result = (|| {
            let first = self.parse_expr()?;
            if self.peek() != &Tok::Comma {
                return Ok(first);
            }
            let mut elts = vec![first];
            while self.eat(&Tok::Comma) {
                if matches!(
                    self.peek(),
                    Tok::Newline | Tok::Semi | Tok::EndMarker | Tok::Dedent | Tok::Eq | Tok::Colon
                        | Tok::KwIn | Tok::KwIf | Tok::KwElse | Tok::KwFor | Tok::RArrow
                ) {
                    break;
                }
                elts.push(self.parse_expr()?);
            }
            Ok(Expr::Tuple(elts))
        })();
        self.leave();
        result
    }

    // ---------- expressions (precedence climbing) ----------

    /// `expr` (ternary), lowest precedence above assignment.
    fn parse_expr(&mut self) -> Result<Expr, OdooError> {
        self.enter()?;
        let result = self.parse_expr_inner();
        self.leave();
        result
    }

    fn parse_expr_inner(&mut self) -> Result<Expr, OdooError> {
        let mut expr = self.parse_or()?;
        if self.eat(&Tok::Walrus) {
            let target = self.expr_to_target(expr)?;
            let value = self.parse_expr()?;
            expr = Expr::NamedExpr {
                target: Box::new(match target {
                    Target::Name(id) => Expr::Name(id),
                    _ => return Err(self.err("invalid syntax: cannot use := with this target")),
                }),
                value: Box::new(value),
            };
            return Ok(expr);
        }
        if self.peek() == &Tok::KwIf {
            self.pos += 1;
            let test = self.parse_or()?;
            self.expect(&Tok::KwElse)?;
            let orelse = self.parse_expr()?;
            expr = Expr::IfExp {
                test: Box::new(test),
                body: Box::new(expr),
                orelse: Box::new(orelse),
            };
        }
        Ok(expr)
    }

    fn parse_or(&mut self) -> Result<Expr, OdooError> {
        let mut left = self.parse_and()?;
        while self.peek() == &Tok::KwOr {
            self.pos += 1;
            let right = self.parse_and()?;
            left = combine_boolop(left, right, BoolOpKind::Or);
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, OdooError> {
        let mut left = self.parse_not()?;
        while self.peek() == &Tok::KwAnd {
            self.pos += 1;
            let right = self.parse_not()?;
            left = combine_boolop(left, right, BoolOpKind::And);
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Expr, OdooError> {
        if self.eat(&Tok::KwNot) {
            let operand = self.parse_not()?;
            return Ok(Expr::UnaryOp {
                op: UnaryOpKind::Not,
                operand: Box::new(operand),
            });
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<Expr, OdooError> {
        let left = self.parse_bitor()?;
        let mut ops = Vec::new();
        let mut comparators = Vec::new();
        loop {
            // consume the operator token(s), then the comparator
            let op = match self.peek() {
                Tok::EqEq => {
                    self.pos += 1;
                    Some(CmpOpKind::Eq)
                }
                Tok::NotEq => {
                    self.pos += 1;
                    Some(CmpOpKind::NotEq)
                }
                Tok::Less => {
                    self.pos += 1;
                    Some(CmpOpKind::Lt)
                }
                Tok::Le => {
                    self.pos += 1;
                    Some(CmpOpKind::LtE)
                }
                Tok::Greater => {
                    self.pos += 1;
                    Some(CmpOpKind::Gt)
                }
                Tok::Ge => {
                    self.pos += 1;
                    Some(CmpOpKind::GtE)
                }
                Tok::KwIn => {
                    self.pos += 1;
                    Some(CmpOpKind::In)
                }
                Tok::KwIs => {
                    self.pos += 1;
                    let is_not = self.eat(&Tok::KwNot);
                    Some(if is_not { CmpOpKind::IsNot } else { CmpOpKind::Is })
                }
                Tok::KwNot => {
                    if self.peek_at(1) == &Tok::KwIn {
                        self.pos += 2;
                        Some(CmpOpKind::NotIn)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            match op {
                Some(op) => {
                    comparators.push(self.parse_bitor()?);
                    ops.push(op);
                }
                None => break,
            }
        }
        if ops.is_empty() {
            Ok(left)
        } else {
            Ok(Expr::Compare {
                left: Box::new(left),
                ops,
                comparators,
            })
        }
    }

    fn parse_bitor(&mut self) -> Result<Expr, OdooError> {
        let mut left = self.parse_bitxor()?;
        while self.peek() == &Tok::VBar {
            self.pos += 1;
            let right = self.parse_bitxor()?;
            left = bin(left, BinOpKind::BitOr, right);
        }
        Ok(left)
    }

    fn parse_bitxor(&mut self) -> Result<Expr, OdooError> {
        let mut left = self.parse_bitand()?;
        while self.peek() == &Tok::Circumflex {
            self.pos += 1;
            let right = self.parse_bitand()?;
            left = bin(left, BinOpKind::BitXor, right);
        }
        Ok(left)
    }

    fn parse_bitand(&mut self) -> Result<Expr, OdooError> {
        let mut left = self.parse_shift()?;
        while self.peek() == &Tok::Amper {
            self.pos += 1;
            let right = self.parse_shift()?;
            left = bin(left, BinOpKind::BitAnd, right);
        }
        Ok(left)
    }

    fn parse_shift(&mut self) -> Result<Expr, OdooError> {
        let mut left = self.parse_arith()?;
        loop {
            let op = match self.peek() {
                Tok::LeftShift => BinOpKind::LShift,
                Tok::RightShift => BinOpKind::RShift,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_arith()?;
            left = bin(left, op, right);
        }
        Ok(left)
    }

    fn parse_arith(&mut self) -> Result<Expr, OdooError> {
        let mut left = self.parse_term()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOpKind::Add,
                Tok::Minus => BinOpKind::Sub,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_term()?;
            left = bin(left, op, right);
        }
        Ok(left)
    }

    fn parse_term(&mut self) -> Result<Expr, OdooError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOpKind::Mult,
                Tok::Slash => BinOpKind::Div,
                Tok::DoubleSlash => BinOpKind::FloorDiv,
                Tok::Percent => BinOpKind::Mod,
                Tok::At => BinOpKind::MatMult,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_unary()?;
            left = bin(left, op, right);
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, OdooError> {
        let op = match self.peek() {
            Tok::Plus => Some(UnaryOpKind::UAdd),
            Tok::Minus => Some(UnaryOpKind::USub),
            Tok::Tilde => Some(UnaryOpKind::Invert),
            _ => None,
        };
        if let Some(op) = op {
            self.pos += 1;
            let operand = self.parse_unary()?;
            return Ok(Expr::UnaryOp {
                op,
                operand: Box::new(operand),
            });
        }
        self.parse_power()
    }

    fn parse_power(&mut self) -> Result<Expr, OdooError> {
        let base = self.parse_trailer()?;
        if self.eat(&Tok::DoubleStar) {
            // right-associative; exponent may carry unary minus: 2 ** -1
            let exp = self.parse_unary()?;
            return Ok(Expr::BinOp {
                left: Box::new(base),
                op: BinOpKind::Pow,
                right: Box::new(exp),
                inplace: false,
            });
        }
        Ok(base)
    }

    fn parse_trailer(&mut self) -> Result<Expr, OdooError> {
        self.enter()?;
        let result = self.parse_trailer_inner();
        self.leave();
        result
    }

    fn parse_trailer_inner(&mut self) -> Result<Expr, OdooError> {
        let mut atom = self.parse_atom()?;
        loop {
            match self.peek() {
                Tok::LParen => {
                    let (args, keywords) = self.parse_call_args()?;
                    atom = Expr::Call {
                        func: Box::new(atom),
                        args,
                        keywords,
                    };
                }
                Tok::LBracket => {
                    self.pos += 1;
                    let slice = self.parse_subscript()?;
                    self.expect(&Tok::RBracket)?;
                    atom = Expr::Subscript {
                        value: Box::new(atom),
                        slice: Box::new(slice),
                    };
                }
                Tok::Dot => {
                    self.pos += 1;
                    let attr = self.expect_name()?;
                    atom = Expr::Attribute {
                        value: Box::new(atom),
                        attr,
                    };
                }
                _ => break,
            }
        }
        Ok(atom)
    }

    fn parse_call_args(&mut self) -> Result<(Vec<Expr>, Vec<Keyword>), OdooError> {
        self.expect(&Tok::LParen)?;
        let mut args = Vec::new();
        let mut keywords = Vec::new();
        loop {
            if self.eat(&Tok::RParen) {
                break;
            }
            match self.peek().clone() {
                Tok::Star => {
                    self.pos += 1;
                    args.push(Expr::Starred(Box::new(self.parse_expr()?)));
                }
                Tok::DoubleStar => {
                    self.pos += 1;
                    keywords.push(Keyword {
                        name: None,
                        value: self.parse_expr()?,
                    });
                }
                Tok::Name(_) if self.peek_at(1) == &Tok::Eq => {
                    let name = self.expect_name()?;
                    self.pos += 1; // =
                    keywords.push(Keyword {
                        name: Some(name),
                        value: self.parse_expr()?,
                    });
                }
                _ => {
                    let first = self.parse_expr()?;
                    // a bare `f(x for x in y)`: the generator expression is
                    // the only argument (Python's `argument: test for_clauses`)
                    if args.is_empty() && keywords.is_empty() && self.is_comp_start(0) {
                        let generators = self.parse_comprehension()?;
                        args.push(Expr::GeneratorExp {
                            elt: Box::new(first),
                            generators,
                        });
                        self.expect(&Tok::RParen)?;
                        break;
                    }
                    args.push(first);
                }
            }
            if self.eat(&Tok::Comma) {
                continue;
            }
            if self.eat(&Tok::RParen) {
                break;
            }
            return Err(self.err("invalid syntax in call arguments"));
        }
        Ok((args, keywords))
    }

    fn parse_subscript(&mut self) -> Result<Expr, OdooError> {
        // slice or single index
        let mut lower: Option<Expr> = None;
        if !matches!(self.peek(), Tok::Colon) {
            lower = Some(self.parse_expr()?);
        }
        if self.peek() != &Tok::Colon {
            return Ok(lower.ok_or_else(|| self.err("invalid subscript"))?);
        }
        self.pos += 1;
        let mut upper: Option<Expr> = None;
        if !matches!(self.peek(), Tok::Colon | Tok::RBracket) {
            upper = Some(self.parse_expr()?);
        }
        let mut step: Option<Expr> = None;
        if self.eat(&Tok::Colon) && !matches!(self.peek(), Tok::RBracket) {
            step = Some(self.parse_expr()?);
        }
        Ok(Expr::Slice {
            lower: lower.map(Box::new),
            upper: upper.map(Box::new),
            step: step.map(Box::new),
        })
    }

    fn parse_atom(&mut self) -> Result<Expr, OdooError> {
        let tok = self.next();
        match tok {
            Tok::Int(i) => Ok(Expr::Constant(Value::Int(i))),
            Tok::Float(f) => Ok(Expr::Constant(Value::Float(f))),
            Tok::Str(s) => Ok(Expr::Constant(Value::Str(s))),
            Tok::Bytes(b) => Ok(Expr::Constant(Value::Binary(b))),
            Tok::FString(parts) => self.build_joined_str(parts),
            Tok::KwNone => Ok(Expr::Constant(Value::Null)),
            Tok::KwTrue => Ok(Expr::Constant(Value::Bool(true))),
            Tok::KwFalse => Ok(Expr::Constant(Value::Bool(false))),
            Tok::Name(n) => Ok(Expr::Name(n)),
            Tok::LParen => self.parse_paren(),
            Tok::LBracket => self.parse_list_literal(),
            Tok::LBrace => self.parse_dict_or_set(),
            Tok::Star => Ok(Expr::Starred(Box::new(self.parse_expr()?))),
            Tok::KwLambda => self.parse_lambda(),
            Tok::KwAwait => {
                let e = self.parse_unary()?;
                Ok(Expr::Await(Box::new(e)))
            }
            Tok::KwYield => {
                if self.eat(&Tok::KwFrom) {
                    return Err(self.err("yield from is not supported"));
                }
                let e = if matches!(self.peek(), Tok::Newline | Tok::RParen | Tok::RBracket
                    | Tok::RBrace | Tok::Comma | Tok::Semi | Tok::EndMarker | Tok::Colon)
                {
                    None
                } else {
                    Some(Box::new(self.parse_expr()?))
                };
                Ok(Expr::Yield(e))
            }
            other => Err(self.err(&format!(
                "invalid syntax: unexpected {}",
                other.describe()
            ))),
        }
    }

    fn parse_paren(&mut self) -> Result<Expr, OdooError> {
        if self.peek() == &Tok::RParen {
            self.pos += 1;
            return Ok(Expr::Tuple(Vec::new()));
        }
        let first = self.parse_expr()?;
        if self.is_comp_start(0) {
            // `(x for x in y)`: a generator expression
            let generators = self.parse_comprehension()?;
            self.expect(&Tok::RParen)?;
            return Ok(Expr::GeneratorExp {
                elt: Box::new(first),
                generators,
            });
        }
        if self.peek() == &Tok::Comma {
            let mut elts = vec![first];
            while self.eat(&Tok::Comma) {
                if self.peek() == &Tok::RParen {
                    break;
                }
                elts.push(self.parse_expr()?);
            }
            self.expect(&Tok::RParen)?;
            return Ok(Expr::Tuple(elts));
        }
        self.expect(&Tok::RParen)?;
        Ok(first)
    }

    fn parse_list_literal(&mut self) -> Result<Expr, OdooError> {
        if self.eat(&Tok::RBracket) {
            return Ok(Expr::List(Vec::new()));
        }
        // list literal or comprehension
        let first = self.parse_expr()?;
        if self.is_comp_start(0) {
            let generators = self.parse_comprehension()?;
            self.expect(&Tok::RBracket)?;
            return Ok(Expr::ListComp {
                elt: Box::new(first),
                generators,
            });
        }
        let mut elts = vec![first];
        while self.eat(&Tok::Comma) {
            if self.peek() == &Tok::RBracket {
                break;
            }
            elts.push(self.parse_expr()?);
        }
        self.expect(&Tok::RBracket)?;
        Ok(Expr::List(elts))
    }

    fn is_comp_start(&self, off: usize) -> bool {
        matches!(self.peek_at(off), Tok::KwFor)
    }

    fn parse_dict_or_set(&mut self) -> Result<Expr, OdooError> {
        if self.eat(&Tok::RBrace) {
            return Ok(Expr::Dict {
                keys: Vec::new(),
                values: Vec::new(),
            });
        }
        // `{**a}` dict unpack, `{k: v}` dict, `{e}` set
        if self.peek() == &Tok::DoubleStar {
            let mut keys = Vec::new();
            let mut values = Vec::new();
            loop {
                if self.eat(&Tok::DoubleStar) {
                    keys.push(None);
                    values.push(self.parse_expr()?);
                } else {
                    let k = self.parse_expr()?;
                    self.expect(&Tok::Colon)?;
                    keys.push(Some(k));
                    values.push(self.parse_expr()?);
                }
                if self.eat(&Tok::Comma) {
                    if self.peek() == &Tok::RBrace {
                        break;
                    }
                    continue;
                }
                break;
            }
            self.expect(&Tok::RBrace)?;
            return Ok(Expr::Dict { keys, values });
        }
        let first = self.parse_expr()?;
        if self.peek() == &Tok::Colon {
            // dict
            self.pos += 1;
            let mut keys = vec![Some(first)];
            let mut values = vec![self.parse_expr()?];
            if self.is_comp_start(0) {
                let generators = self.parse_comprehension()?;
                self.expect(&Tok::RBrace)?;
                return Ok(Expr::DictComp {
                    key: Box::new(
                        keys.pop()
                            .and_then(|k| k)
                            .ok_or_else(|| self.err("invalid dict comprehension"))?,
                    ),
                    value: Box::new(values.pop().unwrap()),
                    generators,
                });
            }
            while self.eat(&Tok::Comma) {
                if self.peek() == &Tok::RBrace {
                    break;
                }
                if self.eat(&Tok::DoubleStar) {
                    keys.push(None);
                    values.push(self.parse_expr()?);
                } else {
                    let k = self.parse_expr()?;
                    self.expect(&Tok::Colon)?;
                    keys.push(Some(k));
                    values.push(self.parse_expr()?);
                }
            }
            self.expect(&Tok::RBrace)?;
            Ok(Expr::Dict { keys, values })
        } else if self.is_comp_start(0) {
            // set comprehension
            let generators = self.parse_comprehension()?;
            self.expect(&Tok::RBrace)?;
            Ok(Expr::SetComp {
                elt: Box::new(first),
                generators,
            })
        } else {
            // set literal
            let mut elts = vec![first];
            while self.eat(&Tok::Comma) {
                if self.peek() == &Tok::RBrace {
                    break;
                }
                elts.push(self.parse_expr()?);
            }
            self.expect(&Tok::RBrace)?;
            Ok(Expr::Set(elts))
        }
    }

    fn parse_comprehension(&mut self) -> Result<Vec<Comprehension>, OdooError> {
        let mut generators = Vec::new();
        while self.eat(&Tok::KwFor) {
            if self.eat(&Tok::KwAsync) {
                return Err(self.err("asynchronous comprehensions are not supported"));
            }
            let target = self.parse_target_list()?;
            self.expect(&Tok::KwIn)?;
            let iter = self.parse_or()?;
            let mut ifs = Vec::new();
            while self.eat(&Tok::KwIf) {
                ifs.push(self.parse_or()?);
            }
            generators.push(Comprehension { target, iter, ifs });
            if generators.len() > MAX_DEPTH as usize {
                return Err(self.err("too many comprehension generators"));
            }
        }
        Ok(generators)
    }

    /// `for a, b in` / `for (a, b) in` target.
    fn parse_target_list(&mut self) -> Result<Target, OdooError> {
        let parse_one = |p: &mut Parser| -> Result<Target, OdooError> {
            match p.next() {
                Tok::Name(n) => Ok(Target::Name(n)),
                Tok::LParen | Tok::LBracket => {
                    let mut parts = Vec::new();
                    let mut starred = false;
                    loop {
                        if p.peek() == &Tok::Star {
                            p.pos += 1;
                            starred = true;
                        }
                        match p.next() {
                            Tok::Name(n) => {
                                let t = if starred {
                                    starred = false;
                                    Target::Starred(Box::new(Target::Name(n)))
                                } else {
                                    Target::Name(n)
                                };
                                parts.push(t);
                            }
                            other => {
                                return Err(p.err(&format!(
                                    "invalid syntax in loop target: found {}",
                                    other.describe()
                                )))
                            }
                        }
                        if p.eat(&Tok::Comma) {
                            if matches!(p.peek(), Tok::RParen | Tok::RBracket) {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                    match p.next() {
                        Tok::RParen | Tok::RBracket => {}
                        other => {
                            return Err(p.err(&format!(
                                "invalid syntax in loop target: found {}",
                                other.describe()
                            )))
                        }
                    }
                    Ok(Target::Tuple(parts))
                }
                other => Err(p.err(&format!(
                    "invalid syntax in loop target: found {}",
                    other.describe()
                ))),
            }
        };
        let mut parts = vec![parse_one(self)?];
        while self.eat(&Tok::Comma) {
            parts.push(parse_one(self)?);
        }
        if parts.len() == 1 {
            Ok(parts.pop().unwrap())
        } else {
            Ok(Target::Tuple(parts))
        }
    }

    fn parse_lambda(&mut self) -> Result<Expr, OdooError> {
        let params = self.parse_lambda_params()?;
        self.expect(&Tok::Colon)?;
        let body = self.parse_expr()?;
        Ok(Expr::Lambda {
            params,
            body: Box::new(body),
        })
    }

    fn parse_lambda_params(&mut self) -> Result<Params, OdooError> {
        let mut params = Params::default();
        let mut seen_star = false;
        let mut default_exprs: Vec<(String, Option<Expr>)> = Vec::new();
        loop {
            match self.peek().clone() {
                Tok::Colon => break,
                Tok::Star => {
                    self.pos += 1;
                    seen_star = true;
                    if matches!(self.peek(), Tok::Comma | Tok::Colon) {
                        continue;
                    }
                    params.vararg = Some(self.expect_name()?);
                }
                Tok::DoubleStar => {
                    self.pos += 1;
                    params.kwarg = Some(self.expect_name()?);
                }
                Tok::Name(_) => {
                    let name = self.expect_name()?;
                    let default = if self.eat(&Tok::Eq) {
                        Some(self.parse_expr()?)
                    } else {
                        None
                    };
                    default_exprs.push((name, default));
                }
                other => {
                    return Err(self.err(&format!(
                        "invalid syntax in lambda parameters: found {}",
                        other.describe()
                    )))
                }
            }
            if self.eat(&Tok::Comma) {
                continue;
            }
            if self.peek() == &Tok::Colon {
                break;
            }
            return Err(self.err("invalid syntax in lambda parameters"));
        }
        for (name, default) in default_exprs {
            if !seen_star {
                params.pos_count += 1;
            }
            let idx = params.names.len();
            params.names.push(name);
            if let Some(e) = default {
                params.defaults.push((idx, e));
            }
        }
        Ok(params)
    }

    fn build_joined_str(&mut self, parts: Vec<RawJStr>) -> Result<Expr, OdooError> {
        let mut out = Vec::new();
        for part in parts {
            match part {
                RawJStr::Literal(text) => out.push(JStrPart::Literal(text)),
                RawJStr::Field {
                    expr,
                    conversion,
                    spec,
                } => {
                    // parse the embedded expression with a nested parser in
                    // eval mode
                    let sub = parse(&expr, &self.filename, EvalMode::Eval)?;
                    let value = match sub.expression {
                        Some(e) => e,
                        None => return Err(self.err("f-string: invalid expression")),
                    };
                    out.push(JStrPart::Value(FormattedValue {
                        value,
                        conversion,
                        spec,
                    }));
                }
            }
        }
        Ok(Expr::JoinedStr { parts: out })
    }
}

fn bin(left: Expr, op: BinOpKind, right: Expr) -> Expr {
    Expr::BinOp {
        left: Box::new(left),
        op,
        right: Box::new(right),
        inplace: false,
    }
}

fn combine_boolop(left: Expr, right: Expr, op: BoolOpKind) -> Expr {
    match (left, op) {
        (Expr::BoolOp {
            op: existing_op,
            mut values,
        }, same_op) if existing_op == same_op => {
            values.push(right);
            Expr::BoolOp {
                op: existing_op,
                values,
            }
        }
        (l, op) => Expr::BoolOp {
            op,
            values: vec![l, right],
        },
    }
}
