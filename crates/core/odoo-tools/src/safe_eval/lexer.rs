//! Lexer for the Python subset accepted by `safe_eval` (unit: tools-c).
//!
//! A hand-written tokenizer in the spirit of CPython's `tokenizer.c`: logical
//! lines with INDENT/DEDENT, bracket continuation, comments, line joins, and
//! the string literal flavours of the Python sources evaluated by Odoo
//! (plain/raw/bytes/f-strings, single/double quotes, triple quotes).

use super::ast::EvalMode;
use odoo::prelude::*;

/// Syntax-level error mirroring Python's `SyntaxError`
/// (`{message} ({filename}, line {lineno})`).
pub fn syntax_error(message: &str, filename: &str, lineno: u32) -> OdooError {
    OdooError::internal(format!("{message} ({filename}, line {lineno})"))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    // Values
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    /// An f-string, split into literal text and raw replacement fields
    /// (`{expr!conv:spec}`); the parser parses each raw expression text.
    FString(Vec<RawJStr>),
    Name(String),
    // Keywords
    KwAnd,
    KwOr,
    KwNot,
    KwIf,
    KwElse,
    KwElif,
    KwWhile,
    KwFor,
    KwIn,
    KwIs,
    KwLambda,
    KwDef,
    KwReturn,
    KwPass,
    KwBreak,
    KwContinue,
    KwRaise,
    KwTry,
    KwExcept,
    KwFinally,
    KwAssert,
    KwDel,
    KwGlobal,
    KwNonlocal,
    KwImport,
    KwFrom,
    KwAs,
    KwClass,
    KwWith,
    KwAsync,
    KwAwait,
    KwYield,
    KwNone,
    KwTrue,
    KwFalse,
    // Punctuation
    Newline,
    Indent,
    Dedent,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Semi,
    Dot,
    RArrow,
    At,
    Plus,
    Minus,
    Star,
    DoubleStar,
    Slash,
    DoubleSlash,
    Percent,
    Amper,
    VBar,
    Circumflex,
    Tilde,
    LeftShift,
    RightShift,
    Less,
    Greater,
    Le,
    Ge,
    EqEq,
    NotEq,
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    DoubleSlashEq,
    PercentEq,
    StarStarEq,
    LeftShiftEq,
    RightShiftEq,
    AmperEq,
    VBarEq,
    CircumflexEq,
    AtEq,
    Walrus,
    EndMarker,
}

/// A raw f-string part, before the replacement fields are parsed.
#[derive(Debug, Clone, PartialEq)]
pub enum RawJStr {
    Literal(String),
    Field {
        expr: String,
        conversion: Option<char>,
        spec: Option<String>,
    },
}

impl Tok {
    /// Token rendered as Python source, for error messages.
    pub fn describe(&self) -> String {
        match self {
            Tok::Int(i) => i.to_string(),
            Tok::Float(f) => format!("{f:?}"),
            Tok::Str(_) | Tok::Bytes(_) | Tok::FString(_) => "string".to_string(),
            Tok::Name(n) => format!("'{n}'"),
            Tok::Newline => "newline".to_string(),
            Tok::Indent => "an indented block".to_string(),
            Tok::Dedent => "unindent".to_string(),
            Tok::LParen => "'('".to_string(),
            Tok::RParen => "')'".to_string(),
            Tok::LBracket => "'['".to_string(),
            Tok::RBracket => "']'".to_string(),
            Tok::LBrace => "'{'".to_string(),
            Tok::RBrace => "'}'".to_string(),
            Tok::Comma => "','".to_string(),
            Tok::Colon => "':'".to_string(),
            Tok::Semi => "';'".to_string(),
            Tok::Dot => "'.'".to_string(),
            Tok::Eq => "'='".to_string(),
            Tok::EndMarker => "end of input".to_string(),
            _ => "operator".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

/// Tokenize `src` for `mode`. `eval` mode produces no NEWLINE/INDENT/DEDENT
/// bookkeeping around the single expression (like `compile(src, f, 'eval')`).
pub fn tokenize(src: &str, mode: EvalMode, filename: &str) -> Result<Vec<Token>, OdooError> {
    let mut lx = Lexer::new(src, mode, filename);
    lx.run()?;
    Ok(lx.out)
}

const MAX_NESTING: usize = 100;

struct Lexer<'a> {
    chars: Vec<char>,
    pos: usize,
    line: u32,
    filename: &'a str,
    mode: EvalMode,
    out: Vec<Token>,
    indent_stack: Vec<u32>,
    paren_stack: Vec<char>,
    at_line_start: bool,
}

impl<'a> Lexer<'a> {
    fn new(src: &str, mode: EvalMode, filename: &'a str) -> Lexer<'a> {
        let normalized: String = src.chars().filter(|&c| c != '\r').collect();
        Lexer {
            chars: normalized.chars().collect(),
            pos: 0,
            line: 1,
            filename,
            mode,
            out: Vec::new(),
            indent_stack: vec![0],
            paren_stack: Vec::new(),
            at_line_start: true,
        }
    }

    fn err(&self, message: &str) -> OdooError {
        syntax_error(message, self.filename, self.line)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, off: usize) -> Option<char> {
        self.chars.get(self.pos + off).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.chars.get(self.pos).copied();
        if c == Some('\n') {
            self.line += 1;
        }
        self.pos += 1;
        c
    }

    fn push(&mut self, tok: Tok) {
        self.out.push(Token { tok, line: self.line });
    }

    fn run(&mut self) -> Result<(), OdooError> {
        if self.mode == EvalMode::Eval {
            return self.run_eval();
        }
        loop {
            match self.peek() {
                None => break,
                // blank lines and comment-only lines produce no tokens
                Some('\n') | Some('#') if self.at_line_start => {
                    if self.peek() == Some('#') {
                        self.skip_comment();
                    } else {
                        self.bump();
                    }
                }
                _ => {
                    if self.at_line_start && self.paren_stack.is_empty() {
                        // handle_indent measures the indentation itself,
                        // then lexes the logical line
                        self.handle_indent()?;
                        continue;
                    }
                    // insignificant whitespace (inside brackets)
                    if matches!(self.peek(), Some(' ') | Some('\t') | Some('\x0c')) {
                        self.bump();
                        continue;
                    }
                    self.at_line_start = false;
                    self.lex_line()?;
                }
            }
        }
        if !self.paren_stack.is_empty() {
            return Err(self.err("unexpected EOF in multi-line statement"));
        }
        // terminate the last logical line
        match self.out.last().map(|t| &t.tok) {
            None | Some(Tok::Newline) => {}
            Some(_) => self.push(Tok::Newline),
        }
        while self.indent_stack.len() > 1 {
            self.indent_stack.pop();
            self.push(Tok::Dedent);
        }
        self.push(Tok::EndMarker);
        Ok(())
    }

    fn run_eval(&mut self) -> Result<(), OdooError> {
        // eval() does not like leading/trailing whitespace (compile_codeobj
        // strips it in the Python source); skip blank lines and comments.
        loop {
            match self.peek() {
                Some(' ') | Some('\t') | Some('\n') => {
                    self.bump();
                }
                Some('#') => self.skip_comment(),
                _ => break,
            }
        }
        loop {
            if self.peek().is_none() {
                break;
            }
            self.at_line_start = false;
            self.lex_line()?;
            // a comment may follow the expression on the same line
            while let Some(c) = self.peek() {
                match c {
                    ' ' | '\t' | '\n' => {
                        self.bump();
                    }
                    '#' => self.skip_comment(),
                    _ => break,
                }
            }
        }
        if !self.paren_stack.is_empty() {
            return Err(self.err("unexpected EOF in multi-line statement"));
        }
        self.push(Tok::EndMarker);
        Ok(())
    }

    fn handle_indent(&mut self) -> Result<(), OdooError> {
        let mut col: u32 = 0;
        while let Some(c) = self.peek() {
            match c {
                ' ' => {
                    col += 1;
                    self.bump();
                }
                '\t' => {
                    col = col - (col % 8) + 8;
                    self.bump();
                }
                '\x0c' => {
                    col = 0;
                    self.bump();
                }
                _ => break,
            }
        }
        if matches!(self.peek(), None | Some('\n') | Some('#')) {
            // blank or comment-only line: no indent level change
            if self.peek() == Some('#') {
                self.skip_comment();
            }
            if self.peek() == Some('\n') {
                self.bump();
            }
            return Ok(());
        }
        let top = *self.indent_stack.last().unwrap();
        if col > top {
            self.indent_stack.push(col);
            self.push(Tok::Indent);
        } else if col < top {
            while *self.indent_stack.last().unwrap() > col {
                self.indent_stack.pop();
                self.push(Tok::Dedent);
            }
            if *self.indent_stack.last().unwrap() != col {
                return Err(self.err("unindent does not match any outer indentation level"));
            }
        }
        self.at_line_start = false;
        self.lex_line()
    }

    fn skip_comment(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' {
                break;
            }
            self.bump();
        }
    }

    /// Lex one logical line (brackets open across physical lines); ends with
    /// a NEWLINE token (or EOF inside brackets).
    fn lex_line(&mut self) -> Result<(), OdooError> {
        loop {
            let c = match self.peek() {
                None => break,
                Some(c) => c,
            };
            match c {
                ' ' | '\t' | '\x0c' => {
                    self.bump();
                }
                '\\' => {
                    self.bump();
                    match self.peek() {
                        Some('\n') => {
                            self.bump();
                        }
                        None => return Err(self.err("unexpected EOF while parsing")),
                        _ => {
                            return Err(
                                self.err("unexpected character after line continuation character")
                            )
                        }
                    }
                }
                '#' => self.skip_comment(),
                '\n' => {
                    self.bump();
                    if self.paren_stack.is_empty() {
                        self.push(Tok::Newline);
                        self.at_line_start = true;
                        return Ok(());
                    }
                }
                '(' | '[' | '{' => {
                    if self.paren_stack.len() >= MAX_NESTING {
                        return Err(self.err("too many nested parentheses"));
                    }
                    self.paren_stack.push(c);
                    self.push(match c {
                        '(' => Tok::LParen,
                        '[' => Tok::LBracket,
                        _ => Tok::LBrace,
                    });
                    self.bump();
                }
                ')' | ']' | '}' => {
                    let expected = match c {
                        ')' => '(',
                        ']' => '[',
                        _ => '{',
                    };
                    match self.paren_stack.pop() {
                        Some(open) if open == expected => {}
                        _ => {
                            let (w, g) = match c {
                                ')' => (")", "'('"),
                                ']' => ("]", "'['"),
                                _ => ("}", "'{'"),
                            };
                            return Err(self.err(&format!("closing parenthesis '{w}' does not match opening parenthesis {g}")));
                        }
                    }
                    self.push(match c {
                        ')' => Tok::RParen,
                        ']' => Tok::RBracket,
                        _ => Tok::RBrace,
                    });
                    self.bump();
                }
                _ => self.lex_atom()?,
            }
        }
        if !self.paren_stack.is_empty() {
            return Err(self.err("unexpected EOF in multi-line statement"));
        }
        self.push(Tok::Newline);
        self.at_line_start = true;
        Ok(())
    }

    fn lex_atom(&mut self) -> Result<(), OdooError> {
        // string prefixes (r, b, f, u and 2-letter combos) must be detected
        // before names, because the quote terminates the name scan
        if let Some(tok) = self.try_lex_string()? {
            self.push(tok);
            return Ok(());
        }
        let rest: String = self.chars[self.pos..].iter().take(3).collect();
        // multi-char operators (longest first)
        let tripled: [(&str, Tok); 5] = [
            ("**=", Tok::StarStarEq),
            ("//=", Tok::DoubleSlashEq),
            ("<<=", Tok::LeftShiftEq),
            (">>=", Tok::RightShiftEq),
            ("...", Tok::Dot),
        ];
        let doubled: [(&str, Tok); 12] = [
            ("**", Tok::DoubleStar),
            ("//", Tok::DoubleSlash),
            ("==", Tok::EqEq),
            ("!=", Tok::NotEq),
            ("<=", Tok::Le),
            (">=", Tok::Ge),
            (":=", Tok::Walrus),
            ("->", Tok::RArrow),
            ("+=", Tok::PlusEq),
            ("-=", Tok::MinusEq),
            ("*=", Tok::StarEq),
            ("/=", Tok::SlashEq),
        ];
        let doubled2: [(&str, Tok); 7] = [
            ("%=", Tok::PercentEq),
            ("&=", Tok::AmperEq),
            ("|=", Tok::VBarEq),
            ("^=", Tok::CircumflexEq),
            ("@=", Tok::AtEq),
            ("<<", Tok::LeftShift),
            (">>", Tok::RightShift),
        ];
        for (pat, tok) in tripled {
            if rest.starts_with(pat) {
                if tok == Tok::Dot {
                    return Err(self.err("Ellipsis (...) is not supported"));
                }
                for _ in 0..3 {
                    self.bump();
                }
                self.push(tok);
                return Ok(());
            }
        }
        for (pat, tok) in doubled.iter().chain(doubled2.iter()) {
            if rest.starts_with(pat) {
                for _ in 0..2 {
                    self.bump();
                }
                self.push(tok.clone());
                return Ok(());
            }
        }
        let c = self.peek().unwrap();
        match c {
            '@' | '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^' | '~' | '<' | '>' => {
                let t = match c {
                    '@' => Tok::At,
                    '+' => Tok::Plus,
                    '-' => Tok::Minus,
                    '*' => Tok::Star,
                    '/' => Tok::Slash,
                    '%' => Tok::Percent,
                    '&' => Tok::Amper,
                    '|' => Tok::VBar,
                    '^' => Tok::Circumflex,
                    '~' => Tok::Tilde,
                    '<' => Tok::Less,
                    _ => Tok::Greater,
                };
                self.bump();
                self.push(t);
                Ok(())
            }
            '=' | ':' | ';' | ',' | '.' => {
                let t = match c {
                    '=' => Tok::Eq,
                    ':' => Tok::Colon,
                    ';' => Tok::Semi,
                    ',' => Tok::Comma,
                    _ => Tok::Dot,
                };
                self.bump();
                self.push(t);
                Ok(())
            }
            '0'..='9' => self.lex_number(),
            '"' | '\'' => {
                let tok = self.lex_quoted_string(false, false, false)?;
                self.push(tok);
                Ok(())
            }
            _ if c.is_alphabetic() || c == '_' => self.lex_name(),
            _ => Err(self.err(&format!("invalid character {c:?}"))),
        }
    }

    /// If the cursor sits on a string prefix (`r`, `b`, `f`, `u`, 1-2 letters,
    /// possibly followed by more prefix letters), lex the whole string literal.
    fn try_lex_string(&mut self) -> Result<Option<Tok>, OdooError> {
        if !self.peek().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) {
            return Ok(None);
        }
        // check if a quote follows a valid prefix starting here
        let mut raw = false;
        let mut bytes = false;
        let mut fstring = false;
        let mut len = 0usize;
        for off in 0..2 {
            match self.peek_at(off) {
                Some('r') | Some('R') if !raw => {
                    raw = true;
                    len += 1;
                }
                Some('b') | Some('B') if !bytes && !fstring => {
                    bytes = true;
                    len += 1;
                }
                Some('f') | Some('F') if !fstring && !bytes => {
                    fstring = true;
                    len += 1;
                }
                Some('u') | Some('U') if len == 0 && self.peek_at(1).map(|q| q == '"' || q == '\'').unwrap_or(false) => {
                    len += 1; // u prefix ignored
                }
                Some(q) if q == '"' || q == '\'' => break,
                _ => break,
            }
        }
        if !self.peek_at(len).map(|q| q == '"' || q == '\'').unwrap_or(false) || len == 0 {
            return Ok(None);
        }
        for _ in 0..len {
            self.bump();
        }
        let tok = self.lex_quoted_string(raw, bytes, fstring)?;
        Ok(Some(tok))
    }

    fn lex_number(&mut self) -> Result<(), OdooError> {
        let start = self.pos;
        if self.peek() == Some('0')
            && matches!(
                self.peek_at(1),
                Some('x') | Some('X') | Some('o') | Some('O') | Some('b') | Some('B')
            )
        {
            let base_ch = self.peek_at(1).unwrap().to_ascii_lowercase();
            self.bump();
            self.bump();
            let digits_start = self.pos;
            while let Some(c) = self.peek() {
                let ok = match base_ch {
                    'x' => c.is_ascii_hexdigit(),
                    'o' => ('0'..='7').contains(&c),
                    _ => c == '0' || c == '1',
                } || c == '_';
                if !ok {
                    break;
                }
                self.bump();
            }
            let raw: String = self.chars[digits_start..self.pos]
                .iter()
                .filter(|&&c| c != '_')
                .collect();
            if raw.is_empty() {
                return Err(self.err("invalid number"));
            }
            let base = match base_ch {
                'x' => 16,
                'o' => 8,
                _ => 2,
            };
            let value = i64::from_str_radix(&raw, base).map_err(|_| self.err("integer literal too large"))?;
            self.push(Tok::Int(value));
            return Ok(());
        }
        let mut has_dot = false;
        let mut has_exp = false;
        while let Some(c) = self.peek() {
            match c {
                '0'..='9' | '_' => {
                    self.bump();
                }
                '.' => {
                    if has_dot || has_exp {
                        break;
                    }
                    has_dot = true;
                    self.bump();
                }
                'e' | 'E' => {
                    if has_exp {
                        break;
                    }
                    let next = self.peek_at(1).unwrap_or(' ');
                    if next.is_ascii_digit() || next == '+' || next == '-' {
                        has_exp = true;
                        self.bump();
                        self.bump();
                    } else {
                        break;
                    }
                }
                'j' | 'J' => {
                    return Err(self.err("complex numbers are not supported (Rust port)"));
                }
                _ => break,
            }
        }
        let raw: String = self.chars[start..self.pos]
            .iter()
            .filter(|&&c| c != '_')
            .collect();
        if has_dot || has_exp {
            let f: f64 = raw.parse().map_err(|_| self.err("invalid decimal literal"))?;
            self.push(Tok::Float(f));
        } else {
            let i: i64 = raw
                .parse()
                .map_err(|_| self.err("integer literal too large (Rust port uses 64-bit ints)"))?;
            self.push(Tok::Int(i));
        }
        Ok(())
    }

    fn lex_name(&mut self) -> Result<(), OdooError> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' {
                self.bump();
            } else {
                break;
            }
        }
        let word: String = self.chars[start..self.pos].iter().collect();
        let tok = match word.as_str() {
            "and" => Tok::KwAnd,
            "or" => Tok::KwOr,
            "not" => Tok::KwNot,
            "if" => Tok::KwIf,
            "else" => Tok::KwElse,
            "elif" => Tok::KwElif,
            "while" => Tok::KwWhile,
            "for" => Tok::KwFor,
            "in" => Tok::KwIn,
            "is" => Tok::KwIs,
            "lambda" => Tok::KwLambda,
            "def" => Tok::KwDef,
            "return" => Tok::KwReturn,
            "pass" => Tok::KwPass,
            "break" => Tok::KwBreak,
            "continue" => Tok::KwContinue,
            "raise" => Tok::KwRaise,
            "try" => Tok::KwTry,
            "except" => Tok::KwExcept,
            "finally" => Tok::KwFinally,
            "assert" => Tok::KwAssert,
            "del" => Tok::KwDel,
            "global" => Tok::KwGlobal,
            "nonlocal" => Tok::KwNonlocal,
            "import" => Tok::KwImport,
            "from" => Tok::KwFrom,
            "as" => Tok::KwAs,
            "class" => Tok::KwClass,
            "with" => Tok::KwWith,
            "async" => Tok::KwAsync,
            "await" => Tok::KwAwait,
            "yield" => Tok::KwYield,
            "None" => Tok::KwNone,
            "True" => Tok::KwTrue,
            "False" => Tok::KwFalse,
            _ => Tok::Name(word),
        };
        self.push(tok);
        Ok(())
    }

    /// Lex the quoted string at the cursor (prefix letters already consumed).
    fn lex_quoted_string(&mut self, raw: bool, bytes: bool, fstring: bool) -> Result<Tok, OdooError> {
        let quote = self.peek().ok_or_else(|| self.err("unexpected EOF"))?;
        if quote != '"' && quote != '\'' {
            return Err(self.err("expected string literal"));
        }
        let triple = self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote);
        let mut raw_text = String::new();
        if triple {
            for _ in 0..3 {
                self.bump();
            }
            loop {
                let c = match self.peek() {
                    None => return Err(self.err("unterminated triple-quoted string literal")),
                    Some(c) => c,
                };
                if c == quote && self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote) {
                    for _ in 0..3 {
                        self.bump();
                    }
                    break;
                }
                raw_text.push(c);
                self.bump();
            }
        } else {
            self.bump();
            loop {
                let c = match self.peek() {
                    None => return Err(self.err("unterminated string literal")),
                    Some(c) => c,
                };
                if c == '\n' {
                    return Err(self.err("unterminated string literal"));
                }
                if c == quote {
                    self.bump();
                    break;
                }
                if c == '\\' {
                    raw_text.push(c);
                    self.bump();
                    if let Some(nc) = self.peek() {
                        raw_text.push(nc);
                        self.bump();
                    }
                } else {
                    raw_text.push(c);
                    self.bump();
                }
            }
        }
        if fstring {
            let parts = self.split_fstring(&raw_text)?;
            return Ok(Tok::FString(parts));
        }
        if bytes {
            let decoded = decode_escapes_bytes(&raw_text, raw).map_err(|e| self.err(&e))?;
            return Ok(Tok::Bytes(decoded));
        }
        let decoded = decode_escapes(&raw_text, raw, false).map_err(|e| self.err(&e))?;
        Ok(Tok::Str(decoded))
    }

    /// Split an f-string body into literal chunks and replacement fields,
    /// keeping `{{`/`}}` escapes (PEP 701 lite: single-quoted fields only,
    /// no nested strings inside fields).
    fn split_fstring(&self, body: &str) -> Result<Vec<RawJStr>, OdooError> {
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut it = body.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '{' => {
                    if it.peek() == Some(&'{') {
                        literal.push('{');
                        it.next();
                        continue;
                    }
                    // flush pending literal
                    if !literal.is_empty() {
                        parts.push(RawJStr::Literal(std::mem::take(&mut literal)));
                    }
                    // read field until the matching } (depth-aware for dicts;
                    // quoted strings inside the field are skipped verbatim)
                    let mut field = String::new();
                    let mut depth = 1usize;
                    let mut in_string: Option<char> = None;
                    let mut conversion = None;
                    let mut spec: Option<String> = None;
                    loop {
                        let fc = match it.next() {
                            None => return Err(self.err("f-string: expecting '}'")),
                            Some(fc) => fc,
                        };
                        if let Some(q) = in_string {
                            field.push(fc);
                            if fc == q {
                                in_string = None;
                            }
                            continue;
                        }
                        match fc {
                            '{' => {
                                depth += 1;
                                field.push('{');
                            }
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                                field.push('}');
                            }
                            '"' | '\'' => {
                                in_string = Some(fc);
                                field.push(fc);
                            }
                            '!' if depth == 1 && conversion.is_none() && spec.is_none() => {
                                let conv = match it.peek() {
                                    Some('r') => 'r',
                                    Some('s') => 's',
                                    Some('a') => 'a',
                                    _ => return Err(self.err("f-string: invalid conversion character")),
                                };
                                it.next();
                                conversion = Some(conv);
                            }
                            ':' if depth == 1 && spec.is_none() => {
                                // rest is the format spec (literal text)
                                let mut sp = String::new();
                                for sc in it.by_ref() {
                                    if sc == '}' {
                                        break;
                                    }
                                    if sc == '{' {
                                        return Err(self
                                            .err("f-string: nested format specs are not supported"));
                                    }
                                    sp.push(sc);
                                }
                                spec = Some(sp);
                                break;
                            }
                            _ => field.push(fc),
                        }
                    }
                    if field.trim().is_empty() {
                        return Err(self.err("f-string: empty expression not allowed"));
                    }
                    parts.push(RawJStr::Field {
                        expr: field,
                        conversion,
                        spec,
                    });
                }
                '}' => {
                    if it.peek() == Some(&'}') {
                        literal.push('}');
                        it.next();
                    } else {
                        return Err(self.err("f-string: single '}' is not allowed"));
                    }
                }
                _ => literal.push(c),
            }
        }
        if !literal.is_empty() {
            parts.push(RawJStr::Literal(literal));
        }
        // literals keep their escape sequences; decode them like plain strings
        for part in parts.iter_mut() {
            if let RawJStr::Literal(text) = part {
                *text = decode_escapes(text, false, false).map_err(|e| self.err(&e))?;
            }
        }
        Ok(parts)
    }
}

/// Process Python string escape sequences (`decode_escape` of `tokenizer.c`).
fn decode_escapes(text: &str, raw: bool, bytes: bool) -> Result<String, String> {
    if raw {
        return Ok(text.to_string());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '\\' {
            if bytes && (c as u32) > 127 {
                return Err("bytes can only contain ASCII literal characters".to_string());
            }
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        let c = match chars.get(i) {
            None => {
                out.push('\\');
                break;
            }
            Some(&c) => c,
        };
        i += 1;
        match c {
            '\n' => {} // explicit line join inside the string
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'v' => out.push('\x0b'),
            '0'..='7' => {
                let mut val = c.to_digit(8).unwrap();
                for _ in 0..2 {
                    match chars.get(i).and_then(|d| d.to_digit(8)) {
                        Some(d) => {
                            val = val * 8 + d;
                            i += 1;
                        }
                        None => break,
                    }
                }
                push_codepoint(&mut out, val, bytes)?;
            }
            'x' => {
                let mut val = 0u32;
                for _ in 0..2 {
                    match chars.get(i).and_then(|d| d.to_digit(16)) {
                        Some(d) => {
                            val = val * 16 + d;
                            i += 1;
                        }
                        None => return Err("invalid \\x escape".to_string()),
                    }
                }
                push_codepoint(&mut out, val, bytes)?;
            }
            'u' => {
                if bytes {
                    return Err("unicode escapes are not allowed in bytes literals".to_string());
                }
                let mut val = 0u32;
                for _ in 0..4 {
                    match chars.get(i).and_then(|d| d.to_digit(16)) {
                        Some(d) => {
                            val = val * 16 + d;
                            i += 1;
                        }
                        None => return Err("invalid \\u escape".to_string()),
                    }
                }
                match char::from_u32(val) {
                    Some(ch) => out.push(ch),
                    None => return Err("invalid unicode escape".to_string()),
                }
            }
            'N' => {
                return Err("\\N{...} named escapes are not supported".to_string());
            }
            other => {
                // unknown escapes keep the backslash (CPython behaviour,
                // DeprecationWarning there)
                out.push('\\');
                out.push(other);
            }
        }
    }
    Ok(out)
}

fn push_codepoint(out: &mut String, val: u32, bytes: bool) -> Result<(), String> {
    if bytes {
        out.push((val as u8) as char);
    } else {
        match char::from_u32(val) {
            Some(ch) => out.push(ch),
            None => return Err(format!("invalid codepoint {val:#x}")),
        }
    }
    Ok(())
}

/// Escape processing for bytes literals, producing raw bytes directly
/// (`\xff` is one byte, not UTF-8).
fn decode_escapes_bytes(text: &str, raw: bool) -> Result<Vec<u8>, String> {
    if raw {
        return Ok(text.bytes().collect());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '\\' {
            if (c as u32) > 127 {
                return Err("bytes can only contain ASCII literal characters".to_string());
            }
            out.push(c as u8);
            i += 1;
            continue;
        }
        i += 1;
        let c = match chars.get(i) {
            None => {
                out.push(b'\\');
                break;
            }
            Some(&c) => c,
        };
        i += 1;
        match c {
            '\n' => {}
            '\\' => out.push(b'\\'),
            '\'' => out.push(b'\''),
            '"' => out.push(b'"'),
            'a' => out.push(0x07),
            'b' => out.push(0x08),
            'f' => out.push(0x0c),
            'n' => out.push(b'\n'),
            'r' => out.push(b'\r'),
            't' => out.push(b'\t'),
            'v' => out.push(0x0b),
            '0'..='7' => {
                let mut val = c.to_digit(8).unwrap() as u8;
                for _ in 0..2 {
                    match chars.get(i).and_then(|d| d.to_digit(8)) {
                        Some(d) => {
                            val = val * 8 + d as u8;
                            i += 1;
                        }
                        None => break,
                    }
                }
                out.push(val);
            }
            'x' => {
                let mut val = 0u8;
                for _ in 0..2 {
                    match chars.get(i).and_then(|d| d.to_digit(16)) {
                        Some(d) => {
                            val = val * 16 + d as u8;
                            i += 1;
                        }
                        None => return Err("invalid \\x escape".to_string()),
                    }
                }
                out.push(val);
            }
            other => {
                out.push(b'\\');
                out.push(other as u8);
            }
        }
    }
    Ok(out)
}
