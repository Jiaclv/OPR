//! Port of `odoo/addons/base/models/ir_qweb.py` lines 1478-1715 (unit
//! base-ir-qweb): the compilation of python expressions and format strings â€"
//! `_compile_format`, `_compile_expr_tokens`, `_compile_expr`,
//! `_compile_bool` and `_compile_to_str`.
//!
//! The Python code feeds the expression to `tokenize.tokenize` and rebuilds a
//! namespaced expression from the token stream (`_compile_expr_tokens`). The
//! Rust port embeds the same three passes on top of a small python-expression
//! tokenizer ([`py_tokenize`]) reproducing the token shapes the compiler
//! consumes (NAME/OP brackets, positions, NL/COMMENT tokens, f-strings as
//! Python 3.12+ tokenizes them).
//!
//! Deviations (see the unit status):
//! - the opcode whitelist check (`assert_valid_codeobj(_SAFE_QWEB_OPCODES, ..)`)
//!   becomes a parse with the `safe_eval` grammar, whose accepted syntax is
//!   the same whitelist;
//! - the `safe_eval.unsafe_policy()` CALL_ID rewriting branch has no
//!   equivalent (the Rust safe_eval does not instrument calls).

use std::collections::HashSet;

use odoo::prelude::*;

use super::compiler::CompileContext;
use super::helpers::{ALLOWED_KEYWORD, python_repr};

// ---------------------------------------------------------------------------
// the tokenizer (stands for `tokenize.tokenize` on the wrapped expression)
// ---------------------------------------------------------------------------

/// The `exact_type` of a token: the member of `token` the compiler tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exact {
    Name,
    Number,
    Str,
    FStringStart,
    FStringMiddle,
    FStringEnd,
    LPar,
    RPar,
    LSqb,
    RSqb,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Equal,
    Dot,
    /// any other operator / punctuation (the compiler tests none of them)
    Op,
    /// a line break inside brackets (string `'\n'`)
    NL,
    /// the final line break (string `''` when the input has no trailing one)
    Newline,
    Comment,
    Encoding,
    EndMarker,
    /// `token.DEDENT`, in the skip list of the emission pass â€" an expression
    /// in brackets never produces one; the variant mirrors the condition.
    Dedent,
    /// the pseudo token `token.QWEB` a bracket group is replaced with
    Qweb,
}

/// `tokenize.TokenInfo`: an `exact_type`, the source text, and the
/// `(row, column)` start and end the spacing logic of `_compile_expr_tokens`
/// works with.
#[derive(Clone, Debug)]
pub struct PyToken {
    pub exact: Exact,
    pub string: String,
    pub start: (u32, u32),
    pub end: (u32, u32),
}

impl PyToken {
    fn new(exact: Exact, string: impl Into<String>, start: (u32, u32), end: (u32, u32)) -> PyToken {
        PyToken { exact, string: string.into(), start, end }
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_cont(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

/// Tokenize `({expr})` the way `_compile_expr` does (ir_qweb.py:1671). The
/// errors stand for `tokenize.TokenError` â€" `_compile_expr` turns them into
/// `ValueError("Can not compile expression: ..")`.
pub fn py_tokenize(expr: &str) -> Result<Vec<PyToken>, OdooError> {
    let err = |message: String| OdooError::internal(message);
    let mut out = vec![PyToken::new(Exact::Encoding, "utf-8", (0, 0), (0, 0))];

    // the wrapped source, as one line of chars (newline positions tracked)
    let mut chars: Vec<char> = Vec::with_capacity(expr.len() + 2);
    chars.push('(');
    chars.extend(expr.replace("\r\n", "\n").replace('\r', "\n").chars());
    chars.push(')');

    let mut row: u32 = 1;
    let mut col: u32 = 1;
    let mut pos = 1usize;
    let len = chars.len();
    // the wrapping '(' counts: the source is one balanced statement
    let mut depth: i32 = 1;

    let push = |out: &mut Vec<PyToken>, exact: Exact, start_text: usize, end_text: usize, start: (u32, u32), end: (u32, u32)| {
        let string: String = chars[start_text..end_text].iter().collect();
        out.push(PyToken::new(exact, string, start, end));
    };

    // the wrapping '(' â€" the caller always opens the expression with it
    push(&mut out, Exact::LPar, 0, 1, (1, 0), (1, 1));

    while pos < len {
        let c = chars[pos];
        // insignificant whitespace (inside brackets)
        if c == ' ' || c == '\t' || c == '\x0c' {
            pos += 1;
            col += 1;
            continue;
        }
        // line continuation: no token, the logical line goes on
        if c == '\\' && chars.get(pos + 1) == Some(&'\n') {
            pos += 2;
            row += 1;
            col = 0;
            continue;
        }
        // comment up to the end of the line
        if c == '#' {
            let start = (row, col);
            let text_start = pos;
            while pos < len && chars[pos] != '\n' {
                pos += 1;
                col += 1;
            }
            push(&mut out, Exact::Comment, text_start, pos, start, (row, col));
            continue;
        }
        // line break inside brackets: NL token
        if c == '\n' {
            let start = (row, col);
            pos += 1;
            let end = (row, col + 1);
            row += 1;
            col = 0;
            if depth > 0 {
                push(&mut out, Exact::NL, pos - 1, pos, start, end);
            } else {
                // only reachable when the input itself had a top-level break:
                // push a Newline with the actual text
                push(&mut out, Exact::Newline, pos - 1, pos, start, end);
            }
            continue;
        }

        let start = (row, col);
        let text_start = pos;

        // string literal, with an optional prefix (r, b, f, rb, fr, ...)
        if c == '"' || c == '\'' || (is_ident_start(c) && starts_string_prefix(&chars, pos)) {
            lex_string(&chars, &mut pos, &mut row, &mut col, &mut out, depth, &err)?;
            continue;
        }

        // name or number
        if is_ident_start(c) {
            while pos < len && is_ident_cont(chars[pos]) {
                pos += 1;
                col += 1;
            }
            push(&mut out, Exact::Name, text_start, pos, start, (row, col));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && matches!(chars.get(pos + 1), Some(d) if d.is_ascii_digit())) {
            lex_number(&chars, &mut pos, &mut col);
            push(&mut out, Exact::Number, text_start, pos, start, (row, col));
            continue;
        }

        // operators and punctuation, longest first
        let two: String = chars[pos..(pos + 2).min(len)].iter().collect();
        let three: String = chars[pos..(pos + 3).min(len)].iter().collect();
        let (exact, width) = if three == "..." {
            (Exact::Op, 3)
        } else if ["**=", "//=", ">>=", "<<="].contains(&two.as_str()) {
            (Exact::Op, 2)
        } else {
            match two.as_str() {
                "**" | "//" | ">>" | "<<" | "<=" | ">=" | "==" | "!=" | "->" | ":=" => (Exact::Op, 2),
                _ => match c {
                    '(' => {
                        depth += 1;
                        (Exact::LPar, 1)
                    }
                    '[' => {
                        depth += 1;
                        (Exact::LSqb, 1)
                    }
                    '{' => {
                        depth += 1;
                        (Exact::LBrace, 1)
                    }
                    ')' => {
                        depth -= 1;
                        (Exact::RPar, 1)
                    }
                    ']' => {
                        depth -= 1;
                        (Exact::RSqb, 1)
                    }
                    '}' => {
                        depth -= 1;
                        (Exact::RBrace, 1)
                    }
                    ',' => (Exact::Comma, 1),
                    ':' => (Exact::Colon, 1),
                    '=' => (Exact::Equal, 1),
                    '.' => (Exact::Dot, 1),
                    _ => (Exact::Op, 1),
                },
            }
        };
        pos += width;
        col += width as u32;
        push(&mut out, exact, text_start, pos, start, (row, col));
    }

    // the source must come back to the wrapping '(' level, like the
    // `EOF in multi-line statement` TokenError of tokenize
    if depth != 0 {
        return Err(err("unexpected EOF in multi-line statement".to_string()));
    }

    // the virtual final newline and the end marker, like tokenize (their
    // string is `''`: the newline is past the end of the wrapped source)
    out.push(PyToken::new(Exact::Newline, "", (row, col), (row, col + 1)));
    out.push(PyToken::new(Exact::EndMarker, "", (row + 1, 0), (row + 1, 0)));
    Ok(out)
}

/// Whether the identifier starting at `pos` is a string prefix (`[rbuf]`+
/// combinations) immediately followed by a quote.
fn starts_string_prefix(chars: &[char], pos: usize) -> bool {
    let mut i = pos;
    while i < chars.len() && is_ident_cont(chars[i]) {
        i += 1;
    }
    if i == pos || i >= chars.len() || (chars[i] != '"' && chars[i] != '\'') {
        return false;
    }
    chars[pos..i]
        .iter()
        .all(|c| matches!(c.to_ascii_lowercase(), 'r' | 'b' | 'u' | 'f'))
}

/// How many quote characters open the string at `pos` (1 or 3).
fn quote_run(chars: &[char], pos: usize, quote: char) -> usize {
    if chars.get(pos) == Some(&quote) && chars.get(pos + 1) == Some(&quote) && chars.get(pos + 2) == Some(&quote) {
        3
    } else {
        1
    }
}

/// Lex a string literal starting at `pos` (a quote or a prefix). F-strings
/// emit `FSTRING_START`, then literal `FSTRING_MIDDLE` and interpolation
/// tokens (`LBRACE` .. `RBRACE`), then `FSTRING_END` â€" the Python 3.12+
/// token shapes the compiler passes through verbatim.
#[allow(clippy::too_many_arguments)]
fn lex_string(
    chars: &[char],
    pos: &mut usize,
    row: &mut u32,
    col: &mut u32,
    out: &mut Vec<PyToken>,
    depth: i32,
    err: &dyn Fn(String) -> OdooError,
) -> Result<(), OdooError> {
    let start = (*row, *col);
    let text_start = *pos;
    // prefix
    while is_ident_cont(chars[*pos]) {
        *pos += 1;
        *col += 1;
    }
    let is_fstring = chars[text_start..*pos].iter().any(|&c| c.to_ascii_lowercase() == 'f');
    let quote = chars[*pos];
    let run = quote_run(chars, *pos, quote);
    if is_fstring {
        // FSTRING_START: prefix + opening quote
        *pos += run;
        *col += run as u32;
        out.push(PyToken::new(Exact::FStringStart, chars[text_start..*pos].iter().collect::<String>(), start, (*row, *col)));

        // literal parts and interpolations
        loop {
            let lit_start_pos = (*row, *col);
            let mut literal = String::new();
            let mut broke = false;
            while *pos < chars.len() {
                let c = chars[*pos];
                if c == '\\' && *pos + 1 < chars.len() {
                    // escapes stay raw in FSTRING_MIDDLE
                    literal.push(c);
                    literal.push(chars[*pos + 1]);
                    *pos += 2;
                    *col += 2;
                    continue;
                }
                if c == quote {
                    if quote_run(chars, *pos, quote) == run {
                        broke = true;
                        break;
                    }
                }
                if c == '{' {
                    if chars.get(*pos + 1) == Some(&'{') {
                        literal.push('{'); // doubled braces collapse (3.12+)
                        *pos += 2;
                        *col += 2;
                        continue;
                    }
                    break;
                }
                if c == '}' {
                    if chars.get(*pos + 1) == Some(&'}') {
                        literal.push('}');
                        *pos += 2;
                        *col += 2;
                        continue;
                    }
                    // a lone '}' inside an f-string is an error in Python
                    return Err(err("f-string: single '}' is not allowed".to_string()));
                }
                if c == '\n' {
                    if run == 1 {
                        return Err(err("unterminated f-string literal".to_string()));
                    }
                    literal.push('\n');
                    *pos += 1;
                    *row += 1;
                    *col = 0;
                    continue;
                }
                literal.push(c);
                *pos += 1;
                *col += 1;
            }
            if !literal.is_empty() {
                out.push(PyToken::new(
                    Exact::FStringMiddle,
                    literal,
                    lit_start_pos,
                    (*row, *col),
                ));
            }
            if broke {
                // FSTRING_END: the closing quote
                let end_start = (*row, *col);
                *pos += run;
                *col += run as u32;
                out.push(PyToken::new(
                    Exact::FStringEnd,
                    chars[(*pos - run)..*pos].iter().collect::<String>(),
                    end_start,
                    (*row, *col),
                ));
                return Ok(());
            }
            if *pos >= chars.len() {
                return Err(err("unterminated f-string".to_string()));
            }
            // an interpolation: '{' expression ['!' conversion] [':' spec] '}'
            let brace_start = (*row, *col);
            *pos += 1;
            *col += 1;
            out.push(PyToken::new(Exact::LBrace, "{", brace_start, (*row, *col)));

            // the expression itself, up to '!' / ':' / '}' at this level
            let mut sub = 0i32;
            loop {
                if *pos >= chars.len() {
                    return Err(err("unterminated f-string interpolation".to_string()));
                }
                let c = chars[*pos];
                if c == '{' {
                    sub += 1;
                }
                if c == '}' {
                    if sub == 0 {
                        break;
                    }
                    sub -= 1;
                }
                if sub == 0 && (c == ':' || (c == '!' && chars.get(*pos + 1) != Some(&'='))) {
                    break;
                }
                // reuse the main tokenizer for one token of the expression
                lex_one_token(chars, pos, row, col, out, depth + 1 + sub, err)?;
            }
            // optional conversion
            if *pos < chars.len() && chars[*pos] == '!' {
                let b = (*row, *col);
                *pos += 1;
                *col += 1;
                out.push(PyToken::new(Exact::Op, "!", b, (*row, *col)));
                if *pos < chars.len() && is_ident_cont(chars[*pos]) {
                    let n = (*row, *col);
                    let nt = *pos;
                    while *pos < chars.len() && is_ident_cont(chars[*pos]) {
                        *pos += 1;
                        *col += 1;
                    }
                    out.push(PyToken::new(Exact::Name, chars[nt..*pos].iter().collect::<String>(), n, (*row, *col)));
                }
            }
            // optional format spec: raw text up to the matching '}'
            if *pos < chars.len() && chars[*pos] == ':' {
                let c = (*row, *col);
                *pos += 1;
                *col += 1;
                out.push(PyToken::new(Exact::Colon, ":", c, (*row, *col)));
                let mut spec = String::new();
                let spec_start = (*row, *col);
                let mut nesting = 0i32;
                while *pos < chars.len() {
                    let sc = chars[*pos];
                    if sc == '}' && nesting == 0 {
                        break;
                    }
                    if sc == '{' {
                        nesting += 1;
                    } else if sc == '}' {
                        nesting -= 1;
                    } else if sc == '\n' {
                        if run == 1 {
                            return Err(err("unterminated f-string format spec".to_string()));
                        }
                        spec.push('\n');
                        *pos += 1;
                        *row += 1;
                        *col = 0;
                        continue;
                    }
                    spec.push(sc);
                    *pos += 1;
                    *col += 1;
                }
                if !spec.is_empty() {
                    out.push(PyToken::new(Exact::FStringMiddle, spec, spec_start, (*row, *col)));
                }
            }
            if *pos >= chars.len() || chars[*pos] != '}' {
                return Err(err("f-string: expecting '}'".to_string()));
            }
            let rb = (*row, *col);
            *pos += 1;
            *col += 1;
            out.push(PyToken::new(Exact::RBrace, "}", rb, (*row, *col)));
        }
    }

    // plain string: one STRING token with the raw source
    *pos = text_start;
    *row = start.0;
    *col = start.1;
    while is_ident_cont(chars[*pos]) {
        *pos += 1;
        *col += 1;
    }
    let quote = chars[*pos];
    let run = quote_run(chars, *pos, quote);
    *pos += run;
    *col += run as u32;
    loop {
        if *pos >= chars.len() {
            return Err(err("unterminated string literal".to_string()));
        }
        let c = chars[*pos];
        if c == '\\' && *pos + 1 < chars.len() {
            *pos += 2;
            *col += 2;
            continue;
        }
        if c == quote && quote_run(chars, *pos, quote) == run {
            *pos += run;
            *col += run as u32;
            break;
        }
        if c == '\n' {
            if run == 1 {
                return Err(err("unterminated string literal".to_string()));
            }
            *pos += 1;
            *row += 1;
            *col = 0;
            continue;
        }
        *pos += 1;
        *col += 1;
    }
    out.push(PyToken::new(Exact::Str, chars[text_start..*pos].iter().collect::<String>(), start, (*row, *col)));
    Ok(())
}

/// Lex exactly one token of an interpolation expression (a helper of the
/// f-string handling; brackets update the depth so the closing `}` of the
/// interpolation is not consumed by a nested group).
fn lex_one_token(
    chars: &[char],
    pos: &mut usize,
    row: &mut u32,
    col: &mut u32,
    out: &mut Vec<PyToken>,
    depth: i32,
    err: &dyn Fn(String) -> OdooError,
) -> Result<(), OdooError> {
    // skip insignificant whitespace
    while matches!(chars.get(*pos), Some(' ') | Some('\t')) {
        *pos += 1;
        *col += 1;
    }
    if *pos >= chars.len() {
        return Err(err("unterminated f-string interpolation".to_string()));
    }
    let c = chars[*pos];
    let start = (*row, *col);
    let text_start = *pos;
    if c == '"' || c == '\'' || (is_ident_start(c) && starts_string_prefix(chars, *pos)) {
        return lex_string(chars, pos, row, col, out, depth, err);
    }
    if is_ident_start(c) {
        while *pos < chars.len() && is_ident_cont(chars[*pos]) {
            *pos += 1;
            *col += 1;
        }
        out.push(PyToken::new(Exact::Name, chars[text_start..*pos].iter().collect::<String>(), start, (*row, *col)));
        return Ok(());
    }
    if c.is_ascii_digit() {
        lex_number(chars, pos, col);
        out.push(PyToken::new(Exact::Number, chars[text_start..*pos].iter().collect::<String>(), start, (*row, *col)));
        return Ok(());
    }
    let two: String = chars[*pos..(*pos + 2).min(chars.len())].iter().collect();
    let (exact, width) = match two.as_str() {
        "**" | "//" | ">>" | "<<" | "<=" | ">=" | "==" | "!=" | "->" | ":=" => (Exact::Op, 2),
        _ => match c {
            '(' => (Exact::LPar, 1),
            '[' => (Exact::LSqb, 1),
            '{' => (Exact::LBrace, 1),
            ')' => (Exact::RPar, 1),
            ']' => (Exact::RSqb, 1),
            '}' => (Exact::RBrace, 1),
            ',' => (Exact::Comma, 1),
            ':' => (Exact::Colon, 1),
            '=' => (Exact::Equal, 1),
            '.' => (Exact::Dot, 1),
            _ => (Exact::Op, 1),
        },
    };
    let _ = depth;
    *pos += width;
    *col += width as u32;
    out.push(PyToken::new(exact, chars[text_start..*pos].iter().collect::<String>(), start, (*row, *col)));
    Ok(())
}

/// The NUMBER token: int/float/hex/oct/bin/complex, with underscores.
fn lex_number(chars: &[char], pos: &mut usize, col: &mut u32) {
    if chars[*pos] == '0' && matches!(chars.get(*pos + 1), Some('x') | Some('X') | Some('o') | Some('O') | Some('b') | Some('B')) {
        *pos += 2;
        *col += 2;
        while *pos < chars.len() && (chars[*pos].is_ascii_alphanumeric() || chars[*pos] == '_') {
            *pos += 1;
            *col += 1;
        }
        return;
    }
    while *pos < chars.len() && (chars[*pos].is_ascii_digit() || chars[*pos] == '_') {
        *pos += 1;
        *col += 1;
    }
    if *pos < chars.len() && chars[*pos] == '.' {
        *pos += 1;
        *col += 1;
        while *pos < chars.len() && (chars[*pos].is_ascii_digit() || chars[*pos] == '_') {
            *pos += 1;
            *col += 1;
        }
    }
    if *pos < chars.len() && matches!(chars[*pos], 'e' | 'E') {
        let save = (*pos, *col);
        *pos += 1;
        *col += 1;
        if matches!(chars.get(*pos), Some('+') | Some('-')) {
            *pos += 1;
            *col += 1;
        }
        if matches!(chars.get(*pos), Some(d) if d.is_ascii_digit()) {
            while *pos < chars.len() && (chars[*pos].is_ascii_digit() || chars[*pos] == '_') {
                *pos += 1;
                *col += 1;
            }
        } else {
            // not an exponent after all
            *pos = save.0;
            *col = save.1;
        }
    }
    if matches!(chars.get(*pos), Some('j') | Some('J')) {
        *pos += 1;
        *col += 1;
    }
}

// ---------------------------------------------------------------------------
// _compile_expr_tokens (ir_qweb.py:1498)
// ---------------------------------------------------------------------------

/// `_compile_expr_tokens(self, tokens, allowed_keys, argument_names=None,
/// raise_on_missing=False)` (ir_qweb.py:1498): transform the token list into
/// a python instruction in textual form by adding the namespaces for the
/// dynamic values.
///
/// Example: `5 + a + b.c` becomes `5 + values.get('a') + values['b'].c`.
/// Unknown values are considered to be None, but using `values['b']` gives a
/// clear error message in cases where there is an attribute for example.
pub fn _compile_expr_tokens(
    tokens: &mut Vec<PyToken>,
    allowed_keys: &HashSet<&'static str>,
    argument_names: Option<&Vec<String>>,
    raise_on_missing: bool,
) -> OdooResult<String> {
    // Pass 1 (ir_qweb.py:1521-1557): find and extract the current scope's
    // allowed values â€" the local variables of a lambda and the targets of a
    // comprehension, which are accessed directly instead of through the
    // rendering environment.
    let mut argument_names = argument_names.cloned().unwrap_or_default();
    let mut bracket_depth: i32 = 0;
    for index in 0..tokens.len() {
        let exact = tokens[index].exact;
        if matches!(exact, Exact::LPar | Exact::LSqb | Exact::LBrace) {
            bracket_depth += 1;
        } else if matches!(exact, Exact::RPar | Exact::RSqb | Exact::RBrace) {
            bracket_depth -= 1;
        } else if bracket_depth == 0 && exact == Exact::Name {
            let string = tokens[index].string.clone();
            if string == "lambda" {
                // lambda => allowed values for the current bracket depth
                let mut i = index + 1;
                while i < tokens.len() {
                    let t = &tokens[i];
                    if t.exact == Exact::Name {
                        argument_names.push(t.string.clone());
                    } else if t.exact == Exact::Comma {
                        // pass
                    } else if t.exact == Exact::Colon {
                        break;
                    } else if t.exact == Exact::Equal {
                        return Err(OdooError::internal("Lambda default values are not supported"));
                    } else {
                        return Err(OdooError::internal("This lambda code style is not implemented."));
                    }
                    i += 1;
                }
            } else if string == "for" {
                // list comprehensions => allowed values for the current depth
                let mut i = index + 1;
                while i < tokens.len() {
                    let t = &tokens[i];
                    if t.exact == Exact::Name {
                        if t.string == "in" {
                            break;
                        }
                        argument_names.push(t.string.clone());
                    } else if matches!(t.exact, Exact::Comma | Exact::LPar | Exact::RPar) {
                        // pass
                    } else {
                        return Err(OdooError::internal("This loop code style is not implemented."));
                    }
                    i += 1;
                }
            }
        }
    }

    // Pass 2 (ir_qweb.py:1559-1589): recursively process the bracketed
    // sub-scopes and replace their content with a compiled QWEB token.
    let mut index: usize = 0;
    let mut open_bracket_index: Option<usize> = None;
    let mut bracket_depth: i32 = 0;
    while index < tokens.len() {
        let exact = tokens[index].exact;
        let string = tokens[index].string.clone();
        if matches!(exact, Exact::LPar | Exact::LSqb | Exact::LBrace) {
            if bracket_depth == 0 {
                open_bracket_index = Some(index);
            }
            bracket_depth += 1;
        } else if matches!(exact, Exact::RPar | Exact::RSqb | Exact::RBrace) {
            bracket_depth -= 1;
            if bracket_depth == 0 {
                let open = open_bracket_index.expect("a closing bracket at depth 0 has an opener");
                let mut inner: Vec<PyToken> = tokens[open + 1..index].to_vec();
                let code = _compile_expr_tokens(&mut inner, allowed_keys, Some(&argument_names), raise_on_missing)?;
                let code = format!("{}{}{}", tokens[open].string, code, string);
                let start = tokens[open].start;
                let end = tokens[index].end;
                tokens.splice(
                    open..=index,
                    std::iter::once(PyToken::new(Exact::Qweb, code, start, end)),
                );
                index = open;
            }
        }
        index += 1;
    }

    // Pass 3 (ir_qweb.py:1591-1654): emit the code. The keys are namespaced by
    // `values` unless they are allowed; `values['key']` replaces
    // `values.get('key')` when a clear KeyError message is preferable.
    let argument_name = |name: &str| format!("_arg_{name}__");
    let mut code: Vec<String> = Vec::new();
    let mut index: usize = 0;
    let mut pos: Option<(u32, u32)> = tokens.first().map(|t| t.start); // keeps the level on multi-line expressions
    while index < tokens.len() {
        let string = tokens[index].string.clone();
        let start = tokens[index].start;
        let end = tokens[index].end;
        let exact = tokens[index].exact;

        if let Some(p) = pos {
            if start.0 != p.0 {
                pos = Some((start.0, 0));
            }
        } else {
            pos = Some((start.0, 0));
        }
        let p = pos.unwrap();
        let space = start.1 as i64 - p.1 as i64;
        if space > 0 {
            code.push(" ".repeat(space as usize));
        }
        pos = Some(start);
        // the position the end-of-iteration update works with: the python
        // loop reuses `t`, which stays on the COLON token after the lambda
        // argument scan, so the colon ends the iteration there too
        let mut it_end = end;

        if exact == Exact::Name {
            if string.contains("__") {
                return Err(OdooError::internal(format!(
                    "Using variable names with '__' is not allowed: {}",
                    python_repr(&string)
                )));
            }
            if string == "lambda" {
                // lambda => allowed values
                code.push("lambda ".to_string());
                index += 1;
                let mut lambda_end: Option<(u32, u32)> = None;
                while index < tokens.len() {
                    let t = &tokens[index];
                    if t.exact == Exact::Name && argument_names.contains(&t.string) {
                        code.push(argument_name(&t.string));
                    }
                    if matches!(t.exact, Exact::Comma | Exact::Colon) {
                        code.push(t.string.clone());
                    }
                    if t.exact == Exact::Colon {
                        lambda_end = Some(t.end);
                        break;
                    }
                    lambda_end = Some(t.end);
                    index += 1;
                }
                it_end = lambda_end.unwrap_or(end);
                pos = if it_end.0 != pos.unwrap().0 { Some((it_end.0, 0)) } else { Some(it_end) };
            } else if argument_names.contains(&string) {
                code.push(argument_name(&string));
            } else if allowed_keys.contains(string.as_str()) {
                code.push(string);
            } else if index + 1 < tokens.len() && tokens[index + 1].exact == Exact::Equal {
                // function kw
                code.push(string);
            } else if index > 0 && tokens[index - 1].exact == Exact::Dot {
                code.push(string);
            } else if raise_on_missing
                || (index + 1 < tokens.len()
                    && matches!(
                        tokens[index + 1].exact,
                        Exact::Dot | Exact::LPar | Exact::LSqb | Exact::Qweb
                    ))
            {
                // Should have values['product'].price to raise an error when
                // getting the 'product' value instead of a 'NoneType' object
                // has no attribute 'price' error.
                code.push(format!("values[{}]", python_repr(&string)));
            } else {
                // not assignation allowed, only getter
                code.push(format!("values.get({})", python_repr(&string)));
            }
        } else if !matches!(exact, Exact::Encoding | Exact::EndMarker | Exact::Dedent) {
            code.push(string);
        }

        pos = if it_end.0 != pos.unwrap().0 { Some((it_end.0, 0)) } else { Some(it_end) };
        index += 1;
    }

    Ok(code.join(""))
}

// ---------------------------------------------------------------------------
// _compile_expr (ir_qweb.py:1656)
// ---------------------------------------------------------------------------

/// `_compile_expr(self, expr, compile_context, raise_on_missing=False)`
/// (ir_qweb.py:1656): tokenize the python expression and namespace the
/// dynamic values.
///
/// With `raise_on_missing`, the generated code has `values['product'].price`
/// instead of `values.get('product').price`, to raise an error when getting
/// the 'product' value instead of an 'NoneType' object has no attribute
/// 'price' error.
pub fn _compile_expr(expr: &str, compile_context: &mut CompileContext, raise_on_missing: bool) -> OdooResult<String> {
    // `compile_context` is accepted and ignored, as in the Python source.
    let _ = compile_context;

    // Parentheses are useful for compiling multi-line expressions such as
    // conditions existing in some templates: the tokenizer wraps with them.
    let mut tokens = py_tokenize(expr)
        .map_err(|_| OdooError::internal(format!("Can not compile expression: {expr}")))?;

    let expression = _compile_expr_tokens(&mut tokens, &ALLOWED_KEYWORD, None, raise_on_missing)?;

    // The Python validates the generated expression against the safe opcode
    // set (`assert_valid_codeobj(_SAFE_QWEB_OPCODES, compile(expression))`);
    // the Rust safe_eval grammar accepts exactly that whitelist, so parsing
    // is the same check.
    odoo_tools::safe_eval::parser::parse(expression.trim(), "<>", odoo_tools::safe_eval::ast::EvalMode::Eval)?;

    Ok(format!("({expression})"))
}

// ---------------------------------------------------------------------------
// _compile_format (ir_qweb.py:1480)
// ---------------------------------------------------------------------------

/// `FORMAT_REGEX` of `odoo/tools/translate.py:178`.
static FORMAT_REGEX: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"(?:#\{(.+?)\})|(?:\{\{(.+?)\}\})").unwrap());

/// `_compile_format(self, expr, compile_context)` (ir_qweb.py:1480): parse
/// the provided format string and compile it to a single python expression
/// using `%`-formatting.
pub fn _compile_format(expr: &str, compile_context: &mut CompileContext) -> OdooResult<String> {
    let mut values = Vec::new();
    for m in FORMAT_REGEX.captures_iter(expr) {
        // group(1) is the `#{expr}` form, group(2) the `{{expr}}` one
        let inner = m.get(1).or_else(|| m.get(2)).map(|g| g.as_str()).unwrap_or("");
        values.push(format!("self._compile_to_str({})", _compile_expr(inner, compile_context, false)?));
    }
    if values.is_empty() {
        return Ok(python_repr(expr));
    }
    let mut code = python_repr(&FORMAT_REGEX.replace_all(&expr.replace('%', "%%"), "%s"));
    code.push_str(&format!(" % ({},)", values.join(", ")));
    Ok(code)
}

// ---------------------------------------------------------------------------
// _compile_bool / _compile_to_str (ir_qweb.py:1691-1715)
// ---------------------------------------------------------------------------

/// `_compile_bool(self, attr, default=False)` (ir_qweb.py:1691): convert the
/// statements as a boolean.
pub fn _compile_bool(attr: Option<&Value>, default: bool) -> bool {
    if let Some(attr) = attr {
        if attr.is_truthy() {
            if matches!(attr, Value::Bool(true)) {
                return true;
            }
            if let Some(text) = attr.as_str() {
                let attr = text.to_lowercase();
                if attr == "false" || attr == "0" {
                    return false;
                } else if attr == "true" || attr == "1" {
                    return true;
                }
            }
        }
    }
    default
}

/// `_compile_to_str(self, expr)` (ir_qweb.py:1703): generate a text value
/// from an arbitrary source.
pub fn _compile_to_str(expr: &Value) -> OdooResult<String> {
    if expr.is_null() || matches!(expr, Value::Bool(false)) {
        return Ok(String::new());
    }
    if let Some(s) = expr.as_str() {
        return Ok(s.to_string());
    }
    if let Some(bytes) = expr.as_binary() {
        // a Buffer (bytes) decodes to text
        return String::from_utf8(bytes.to_vec())
            .map_err(|e| OdooError::internal(format!("'utf-8' codec can't decode byte sequence: {e}")));
    }
    Ok(expr.to_string())
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(expr: &str) -> String {
        let mut ctx = CompileContext::new(String::new());
        _compile_expr(expr, &mut ctx, false).unwrap()
    }

    /// test_compile_expr lines 759 and 764: `sum(x for x in range(4)) + ((x))`
    /// (with `x: 10` -> 16) and `list(x for x in (1,2))` (-> `[1, 2]`)
    /// compile and evaluate in Python. The Rust safe_eval parser does not
    /// accept a bare generator expression as a call argument yet (unit
    /// tools-c), so the compile-time validation of the generated code fails â€"
    /// the cases are kept visible as the known gap.
    #[test]
    fn test_compile_expr_genexp_gap() {
        for expr in ["sum(x for x in range(4)) + ((x))", "list(x for x in (1,2))"] {
            let mut ctx = CompileContext::new(String::new());
            let err = _compile_expr(expr, &mut ctx, false).unwrap_err();
            assert!(
                err.to_string().contains("invalid syntax in call arguments"),
                "unexpected error for {expr}: {err}"
            );
        }
    }

    fn compile_missing(expr: &str) -> String {
        let mut ctx = CompileContext::new(String::new());
        _compile_expr(expr, &mut ctx, true).unwrap()
    }

    /// The ground truth of these expectations is CPython 3.13 running the
    /// algorithm of ir_qweb.py:1498-1689 (test_compile_expr of
    /// `base/tests/test_ir_qweb.py` compiles them the same way).
    #[test]
    fn test_compile_expr_basic() {
        assert_eq!(compile("1 +2+ 3"), "((1 +2+ 3))");
        assert_eq!(compile("(((1 +2+ 3)))"), "(((((1 +2+ 3)))))");
        assert_eq!(compile("(1) +(2+ (3))"), "(((1) +(2+ (3))))");
        assert_eq!(compile("a == 5"), "((values.get('a') == 5))");
        assert_eq!(compile("{'a': True}"), "(({'a': True}))");
        assert_eq!(compile("object.count(1)"), "((values['object'].count(1)))");
        // builtin names are in ALLOWED_KEYWORD: they stay un-namespaced and
        // resolve through the safe_eval builtins at evaluation time
        assert_eq!(compile("dict(a=True)"), "((dict(a=True)))");
        assert_eq!(
            compile("fn(a=11, b=22) or a"),
            "((values['fn'](a=11, b=22) or values.get('a')))"
        );
    }

    #[test]
    fn test_compile_expr_lambdas_and_comprehensions() {
        assert_eq!(compile("(lambda a: a)(5)"), "(((lambda _arg_a__: _arg_a__)(5)))");
        assert_eq!(compile("(lambda a: a[0])([5])"), "(((lambda _arg_a__: _arg_a__[0])([5])))");
        assert_eq!(
            compile("(lambda test: len(test))('aaa')"),
            "(((lambda _arg_test__: len(_arg_test__))('aaa')))"
        );
        assert_eq!(
            compile("{'a': lambda a: a[0], 'b': 3}['a']([5])"),
            "(({'a': lambda _arg_a__: _arg_a__[0], 'b': 3}['a']([5])))"
        );
        assert_eq!(
            compile("list(map(lambda a: a[0], r))"),
            "((list(map(lambda _arg_a__: _arg_a__[0], values.get('r')))))"
        );
        assert_eq!(
            compile("z + (head or 'z')"),
            "((values.get('z') + (values.get('head') or 'z')))"
        );
        assert_eq!(
            compile("{a:b for a, b in [(1,11), (2, 22)]}"),
            "(({_arg_a__:_arg_b__ for _arg_a__, _arg_b__ in [(1,11), (2, 22)]}))"
        );
        assert_eq!(
            compile("any({x == 2 for x in [1,2,3]})"),
            "((any({_arg_x__ == 2 for _arg_x__ in [1,2,3]})))"
        );
        assert_eq!(
            compile("[(y,x) for x,y in [(1, 11),(2, 22)]]"),
            "(([(_arg_y__,_arg_x__) for _arg_x__,_arg_y__ in [(1, 11),(2, 22)]]))"
        );
        assert_eq!(compile("(lambda a: a + 5)(x)"), "(((lambda _arg_a__: _arg_a__ + 5)(values.get('x'))))");
        assert_eq!(
            compile("(lambda a: a + x)(5)"),
            "(((lambda _arg_a__: _arg_a__ + values.get('x'))(5)))"
        );
        // `sum(x for x in range(4)) + ((x))` is covered by
        // test_compile_expr_genexp_gap below.
        assert_eq!(
            compile("['test_' + x for x in ['a', 'b']]"),
            "((['test_' + _arg_x__ for _arg_x__ in ['a', 'b']]))"
        );
        assert_eq!(compile("[x for x in (1,2)]"), "(([_arg_x__ for _arg_x__ in (1,2)]))");
        assert_eq!(compile("{a for a in (1, 2)}"), "(({_arg_a__ for _arg_a__ in (1, 2)}))");
    }

    #[test]
    fn test_compile_expr_conditionals_and_attributes() {
        assert_eq!(
            compile("v if v is None else w"),
            "((values.get('v') if values.get('v') is None else values.get('w')))"
        );
        assert_eq!(
            compile("v if v is not None else w"),
            "((values.get('v') if values.get('v') is not None else values.get('w')))"
        );
        assert_eq!(compile("product.price"), "((values['product'].price))");
        assert_eq!(
            compile("not a and b in c"),
            "((not values.get('a') and values.get('b') in values.get('c')))"
        );
        assert_eq!(compile("a == 5 and not b"), "((values.get('a') == 5 and not values.get('b')))");
        assert_eq!(
            compile("a if not b else c"),
            "((values.get('a') if not values.get('b') else values.get('c')))"
        );
        assert_eq!(compile("'test' + str(x)"), "(('test' + str(values.get('x'))))");
        assert_eq!(compile("a.b.c"), "((values['a'].b.c))");
        assert_eq!(compile("a[0].b"), "((values['a'][0].b))");
        assert_eq!(compile("x == y.z"), "((values.get('x') == values['y'].z))");
        assert_eq!(compile("True and False or None"), "((True and False or None))");
        assert_eq!(compile("doc.ids[:2]"), "((values['doc'].ids[:2]))");
        assert_eq!(compile("var.attr if var else None"), "((values['var'].attr if values.get('var') else None))");
    }

    #[test]
    fn test_compile_expr_multiline_and_comments() {
        // tokens keep the source layout; the trailing spaces come from the
        // position bookkeeping on the replaced QWEB token (CPython behaviour)
        assert_eq!(
            compile("1 and 2 and 0\n                or 9"),
            "((1 and 2 and 0\n                or 9)                     )"
        );
        assert_eq!(
            compile("(a +\n b)"),
            "(((values.get('a') +\n values.get('b')))    )"
        );
        assert_eq!(
            compile("a + # comment\n b"),
            "((values.get('a') + # comment\n values.get('b'))   )"
        );
    }

    #[test]
    fn test_compile_expr_errors() {
        let mut ctx = CompileContext::new(String::new());
        let err = _compile_expr("fn(a=open", &mut ctx, false).unwrap_err();
        assert_eq!(err.to_string(), "Can not compile expression: fn(a=open");

        let mut ctx = CompileContext::new(String::new());
        let err = _compile_expr("lambda a, b=", &mut ctx, false).unwrap_err();
        assert_eq!(err.to_string(), "Lambda default values are not supported");

        let mut ctx = CompileContext::new(String::new());
        let err = _compile_expr("__class__", &mut ctx, false).unwrap_err();
        assert_eq!(err.to_string(), "Using variable names with '__' is not allowed: '__class__'");

        // test_compile_expr_security of test_ir_qweb.py: the lambda default
        // must be rejected
        let mut ctx = CompileContext::new(String::new());
        let err = _compile_expr("(lambda a=open: a)()", &mut ctx, false).unwrap_err();
        assert_eq!(err.to_string(), "Lambda default values are not supported");
    }

    #[test]
    fn test_compile_expr_raise_on_missing() {
        assert_eq!(compile_missing("record"), "((values['record']))");
        assert_eq!(compile_missing("x + y"), "((values['x'] + values['y']))");
        assert_eq!(compile_missing("product.price"), "((values['product'].price))");
    }

    #[test]
    fn test_compile_expr_fstring() {
        // f-strings are tokenized like Python 3.12+ does and pass through
        assert_eq!(compile("f\"{x} y\""), "((f\"{values.get('x')} y\"))");
    }

    #[test]
    fn test_compile_format() {
        let mut ctx = CompileContext::new(String::new());
        assert_eq!(
            _compile_format("Hello #{world} !", &mut ctx).unwrap(),
            "'Hello %s !' % (self._compile_to_str(((values.get('world')))),)"
        );
        assert_eq!(
            _compile_format("{{var}}", &mut ctx).unwrap(),
            "'%s' % (self._compile_to_str(((values.get('var')))),)"
        );
        assert_eq!(_compile_format("100%", &mut ctx).unwrap(), "'100%'");
        assert_eq!(_compile_format("no placeholder", &mut ctx).unwrap(), "'no placeholder'");
        assert_eq!(_compile_format("a%b #{x}", &mut ctx).unwrap(), "'a%%b %s' % (self._compile_to_str(((values.get('x')))),)");
        assert_eq!(
            _compile_format("%s and {{y}}", &mut ctx).unwrap(),
            "'%%s and %s' % (self._compile_to_str(((values.get('y')))),)"
        );
        assert_eq!(
            _compile_format("#{a}#{b}", &mut ctx).unwrap(),
            "'%s%s' % (self._compile_to_str(((values.get('a')))), self._compile_to_str(((values.get('b')))),)"
        );
        assert_eq!(
            _compile_format("cost: {{o.cost}}% #{vat}", &mut ctx).unwrap(),
            "'cost: %s%% %s' % (self._compile_to_str(((values['o'].cost))), self._compile_to_str(((values.get('vat')))),)"
        );
    }

    #[test]
    fn test_compile_bool() {
        assert!(_compile_bool(Some(&Value::Bool(true)), false));
        assert!(!_compile_bool(Some(&Value::from("false")), false));
        assert!(!_compile_bool(Some(&Value::from("False")), true));
        assert!(!_compile_bool(Some(&Value::from("0")), true));
        assert!(_compile_bool(Some(&Value::from("true")), false));
        assert!(_compile_bool(Some(&Value::from("True")), false));
        assert!(_compile_bool(Some(&Value::from("1")), false));
        // truthy values that are no bool literal keep the default
        assert!(!_compile_bool(Some(&Value::from("2")), false));
        assert!(_compile_bool(Some(&Value::from("2")), true));
        // falsy values keep the default
        assert!(!_compile_bool(Some(&Value::Null), false));
        assert!(_compile_bool(Some(&Value::Bool(false)), true));
        assert!(!_compile_bool(Some(&Value::from("")), false));
        assert!(!_compile_bool(None, false));
        assert!(_compile_bool(None, true));
    }

    #[test]
    fn test_compile_to_str() {
        assert_eq!(_compile_to_str(&Value::Null).unwrap(), "");
        assert_eq!(_compile_to_str(&Value::Bool(false)).unwrap(), "");
        assert_eq!(_compile_to_str(&Value::Bool(true)).unwrap(), "True");
        assert_eq!(_compile_to_str(&Value::from("abc")).unwrap(), "abc");
        assert_eq!(_compile_to_str(&Value::binary(b"bytes")).unwrap(), "bytes");
        assert_eq!(_compile_to_str(&Value::from(5)).unwrap(), "5");
        assert_eq!(_compile_to_str(&Value::from(5.5)).unwrap(), "5.5");
        assert_eq!(_compile_to_str(&v!([1, "a"])).unwrap(), "[1, 'a']");
    }

    // -----------------------------------------------------------------------
    // test_compile_expr of base/tests/test_ir_qweb.py: compile the expression,
    // evaluate the generated code with the safe_eval interpreter and compare
    // with the expected result of the Python test (no database involved).
    // -----------------------------------------------------------------------

    use odoo_tools::safe_eval::ast::EvalMode;
    use odoo_tools::safe_eval::eval::Interpreter;
    use odoo_tools::safe_eval::evaluation::compile_codeobj;

    /// Evaluate `values['result'] = <expr_namespace>` with the safe_eval
    /// interpreter (the Python test compiles the same statement and runs it).
    fn eval_namespaced(expr_namespace: &str, q_values: Object, preamble: &str) -> Object {
        let src = format!("{preamble}values['result'] = {expr_namespace}\n");
        let code = compile_codeobj(&src, "<test>", EvalMode::Exec)
            .unwrap_or_else(|e| panic!("parse failed for {src:?}: {:?}", e.repr()));
        let mut globals = Object::new();
        globals.insert("values".to_string(), Value::Object(q_values));
        let mut interp = Interpreter::new(globals, src.clone(), "<test>".to_string());
        interp
            .run(&code)
            .unwrap_or_else(|e| panic!("run failed for {src:?}: {:?}", e.repr()));
        let mut out = interp.writeback();
        match out.shift_remove("values").unwrap() {
            Value::Object(o) => o,
            other => panic!("values must stay a dict, got {other}"),
        }
    }

    fn assert_expr(expr: &str, q_values: Object, expected: Value) {
        let mut ctx = CompileContext::new(String::new());
        let namespace = _compile_expr(expr, &mut ctx, false).unwrap();
        let out = eval_namespaced(&namespace, q_values, "");
        assert_eq!(out.get("result").unwrap(), &expected, "Should compile: {expr}");
    }

    #[test]
    fn test_compile_expr_evaluations() {
        assert_expr("1 +2+ 3", Object::new(), Value::from(6i64));
        assert_expr("(((1 +2+ 3)))", Object::new(), Value::from(6i64));
        assert_expr("(1) +(2+ (3))", Object::new(), Value::from(6i64));
        assert_expr("a == 5", vals! {"a": 5}, Value::Bool(true));
        assert_expr("{'a': True}", Object::new(), v!({"a": true}));
        assert_expr("object.count(1)", vals! {"object": v!([1, 2, 1, 1])}, Value::from(3i64));
        assert_expr("dict(a=True)", Object::new(), v!({"a": true}));
        assert_expr("(lambda a: a)(5)", Object::new(), Value::from(5i64));
        assert_expr("(lambda a: a[0])([5])", Object::new(), Value::from(5i64));
        assert_expr("(lambda test: len(test))('aaa')", Object::new(), Value::from(3i64));
        assert_expr(
            "{'a': lambda a: a[0], 'b': 3}['a']([5])",
            Object::new(),
            Value::from(5i64),
        );
        assert_expr(
            "list(map(lambda a: a[0], r))",
            vals! {"r": v!([(1, 11), (2, 22)])},
            v!([1, 2]),
        );
        assert_expr("z + (head or 'z')", vals! {"z": "a"}, Value::from("az"));
        assert_expr("z + (head or 'z')", vals! {"z": "a", "head": "b"}, Value::from("ab"));
        assert_expr(
            "{a:b for a, b in [(1,11), (2, 22)]}",
            Object::new(),
            v!({"1": 11, "2": 22}),
        );
        assert_expr("any({x == 2 for x in [1,2,3]})", Object::new(), Value::Bool(true));
        assert_expr("any({x == 5 for x in [1,2,3]})", Object::new(), Value::Bool(false));
        assert_expr(
            "[(y,x) for x,y in [(1, 11),(2, 22)]]",
            Object::new(),
            v!([(11, 1), (22, 2)]),
        );
        assert_expr("(lambda a: a + 5)(x)", vals! {"x": 10}, Value::from(15i64));
        assert_expr("(lambda a: a + x)(5)", vals! {"x": 10}, Value::from(15i64));
        // `sum(x for x in range(4)) + ((x))` (test_compile_expr line 759) is
        // covered by test_compile_expr_genexp_gap below: the safe_eval parser
        // does not accept a bare generator expression as a call argument yet.
        assert_expr(
            "['test_' + x for x in ['a', 'b']]",
            Object::new(),
            v!(["test_a", "test_b"]),
        );
        assert_expr("1 and 2 and 0\n                or 9", Object::new(), Value::from(9i64));
        assert_expr("[x for x in (1,2)]", Object::new(), v!([1, 2]));
        assert_expr(
            "v if v is None else w",
            vals! {"v": false, "w": "foo"},
            Value::from("foo"),
        );
        assert_expr(
            "v if v is not None else w",
            vals! {"v": null, "w": "foo"},
            Value::from("foo"),
        );
        // Python expects the set {1, 2}; the safe_eval interpreter represents
        // sets as deduplicated arrays
        assert_expr("{a for a in (1, 2)}", Object::new(), v!([1, 2]));
    }

    /// The `fn(a=11, b=22) or a` cases need a callable `fn` in the values;
    /// the Python test puts a lambda in the dict, which the Rust test defines
    /// in the evaluated program itself.
    #[test]
    fn test_compile_expr_fn_call() {
        let mut ctx = CompileContext::new(String::new());
        let namespace = _compile_expr("fn(a=11, b=22) or a", &mut ctx, false).unwrap();
        let out = eval_namespaced(
            &namespace,
            vals! {"a": 1},
            "values['fn'] = lambda a, b: 0\n",
        );
        assert_eq!(out.get("result").unwrap(), &Value::from(1i64));

        let mut ctx = CompileContext::new(String::new());
        let namespace = _compile_expr("fn(a=11, b=22) or a", &mut ctx, false).unwrap();
        let out = eval_namespaced(
            &namespace,
            vals! {"a": 1},
            "values['fn'] = lambda a, b: b\n",
        );
        assert_eq!(out.get("result").unwrap(), &Value::from(22i64));
    }

    #[test]
    fn test_compile_expr_tokens_namespaces() {
        // `5 + a + b.c` to be `5 + values.get('a') + values['b'].c` (docstring)
        assert_eq!(compile("5 + a + b.c"), "((5 + values.get('a') + values['b'].c))");
    }
}
