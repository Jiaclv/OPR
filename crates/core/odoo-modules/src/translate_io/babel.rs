//! The Babel code extractors of `TranslationModuleReader._babel_extract_terms`
//! (translate.py:2070, `babel.messages.extract.extract`):
//! `extract_python` (babel `extract.py::extract_python`, driven by the Python
//! `tokenize` module) for the `_('...')` / `_lt('...')` terms of `.py` files,
//! and `extract_javascript` (babel `extract.py::extract_javascript` with the
//! `babel.messages.jslexer` hand lexer) for the `_t('...')` terms of `.js`
//! files.
//!
//! Both extractors yield `(lineno, funcname, message, comments)` tuples, like
//! the [`BabelExtracted`] alias of the XML side. Odoo calls them without
//! `comment_tags` (translate.py:2070), so the translator-comment collection is
//! dead code and `comments` is always empty; the keyword specs are all `None`
//! ("the first positional argument"), the only case implemented here.

use odoo::prelude::*;

use super::xml::BabelExtracted;

/// `_match_messages_against_spec` for the `None` keyword spec, i.e. `(1,)`:
/// the first message must exist, be a string and not be empty (an empty msgid
/// is reserved by GNU gettext).
fn first_argument_message(messages: &[Option<String>]) -> Option<String> {
    match messages.first() {
        Some(Some(message)) if !message.is_empty() => Some(message.clone()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// extract_python (babel.messages.extract.extract_python)
// ---------------------------------------------------------------------------

/// One token of the simplified Python lexer below. The extraction only reads
/// the NAME/STRING/OP/NL distinctions of `tokenize.generate_tokens` (the
/// comment tokens are dead: Odoo passes no comment tags; INDENT/DEDENT never
/// appear between a `(` and its argument because parens open a continuation).
#[derive(Debug, Clone, PartialEq)]
enum PyToken {
    Name(String),
    /// A string literal token (prefix and quotes included, as tokenize yields
    /// it).
    Str(String),
    /// An f-string (`f"..."`): tokenize exposes it as FSTRING_* tokens; babel
    /// extracts constant f-strings and skips the dynamic ones with a warning.
    /// The port skips every f-string with the warning (deviation, see the
    /// status file).
    FString,
    /// A single-character operator token.
    Op(char),
    /// Any other token (numbers, keywords like `if`...): only its presence
    /// matters to the extractor.
    Other,
    /// NEWLINE / NL.
    Nl,
}

/// `extract_python(source, keywords)`: the translatable terms of the Python
/// source as `(lineno, funcname, message, comments)`.
///
/// The source is UTF-8 text (the Python extractor decodes it with the
/// `encoding` option or the coding cookie; the Odoo sources are UTF-8).
pub fn extract_python(source: &str, keywords: &[&str]) -> OdooResult<Vec<BabelExtracted>> {
    let tokens = PyLexer::new(source).lex()?;
    let mut results = Vec::new();

    // the state machine of babel's extract_python
    let mut funcname: Option<String> = None;
    let mut message_lineno: Option<u64> = None;
    let mut call_stack: Vec<u64> = Vec::new();
    let mut buf = String::new();
    let mut messages: Vec<Option<String>> = Vec::new();
    let mut in_def = false;

    for (token, lineno) in tokens {
        if call_stack.is_empty() && matches!(&token, PyToken::Name(v) if v == "def" || v == "class") {
            in_def = true;
        } else if in_def && token == PyToken::Op('(') {
            // Avoid false positives for declarations such as:
            // def gettext(arg='message'):
            in_def = false;
            continue;
        } else if funcname.is_some() && matches!(token, PyToken::Op('(') | PyToken::Op('[')) {
            call_stack.push(lineno);
        } else if in_def && token == PyToken::Op(':') {
            // End of a class definition without parens
            in_def = false;
            continue;
        } else if funcname.is_some() && call_stack.len() == 1 {
            // collecting the arguments of the keyword call
            let nested = matches!(&token, PyToken::Name(v) if keywords.contains(&v.as_str()));
            if token == PyToken::Op(')') || nested {
                if !buf.is_empty() {
                    messages.push(Some(std::mem::take(&mut buf)));
                } else {
                    messages.push(None);
                }

                // keywords[funcname] is None: the first argument only
                if let Some(message) = first_argument_message(&messages) {
                    results.push((
                        message_lineno,
                        funcname.clone(),
                        message,
                        Vec::new(), // no comment tags: no translator comments
                    ));
                }

                funcname = None;
                message_lineno = None;
                call_stack.clear();
                messages.clear();
                if nested {
                    funcname = match &token {
                        PyToken::Name(v) => Some(v.clone()),
                        _ => unreachable!("nested is only set by a Name token"),
                    };
                }
            } else if let PyToken::Str(raw) = &token {
                match parse_python_string(raw) {
                    Some(val) => {
                        if message_lineno.is_none() {
                            message_lineno = Some(lineno);
                        }
                        buf.push_str(&val);
                    }
                    None => {
                        // a bytes literal: babel warns about a skipped f-string
                        log::warn!(
                            "skipping a string that cannot be translated as written (line {lineno})"
                        );
                    }
                }
            } else if token == PyToken::Op(',') {
                if !buf.is_empty() {
                    messages.push(Some(std::mem::take(&mut buf)));
                } else {
                    messages.push(None);
                }
            } else if token != PyToken::Nl && message_lineno.is_none() {
                message_lineno = Some(lineno);
            }
        } else if call_stack.len() > 1 && matches!(token, PyToken::Op(')') | PyToken::Op(']')) {
            call_stack.pop();
        } else if funcname.is_some() && call_stack.is_empty() {
            funcname = None;
        } else if let PyToken::Name(v) = &token {
            if keywords.contains(&v.as_str()) {
                funcname = Some(v.clone());
            }
        }
    }
    Ok(results)
}

/// A hand lexer over Python source producing the NAME/STRING/OP/NL tokens
/// `extract_python` consumes (`tokenize.generate_tokens` minus the pieces it
/// never uses here). An unterminated string literal raises, like
/// `tokenize.TokenError` would (the caller logs and drops the file's terms).
struct PyLexer<'a> {
    chars: Vec<char>,
    pos: usize,
    lineno: u64,
    _source: &'a str,
}

impl<'a> PyLexer<'a> {
    fn new(source: &'a str) -> PyLexer<'a> {
        PyLexer { chars: source.chars().collect(), pos: 0, lineno: 1, _source: source }
    }

    fn lex(mut self) -> OdooResult<Vec<(PyToken, u64)>> {
        let mut tokens = Vec::new();
        while let Some(&c) = self.chars.get(self.pos) {
            let token_lineno = self.lineno;
            match c {
                ' ' | '\t' | '\x0c' => {
                    self.pos += 1;
                }
                '\r' => {
                    // \r\n is one line end
                    self.pos += 1;
                    if self.chars.get(self.pos) == Some(&'\n') {
                        self.pos += 1;
                    }
                    tokens.push((PyToken::Nl, token_lineno));
                    self.lineno += 1;
                }
                '\n' => {
                    self.pos += 1;
                    tokens.push((PyToken::Nl, token_lineno));
                    self.lineno += 1;
                }
                '\\' => {
                    // line continuation: join the lines, no token
                    self.pos += 1;
                    match self.chars.get(self.pos) {
                        Some('\r') => {
                            self.pos += 1;
                            if self.chars.get(self.pos) == Some(&'\n') {
                                self.pos += 1;
                            }
                            self.lineno += 1;
                        }
                        Some('\n') => {
                            self.pos += 1;
                            self.lineno += 1;
                        }
                        _ => {
                            return Err(OdooError::internal(
                                "unexpected character after line continuation character",
                            ))
                        }
                    }
                }
                '#' => {
                    while let Some(&c) = self.chars.get(self.pos) {
                        if c == '\n' || c == '\r' {
                            break;
                        }
                        self.pos += 1;
                    }
                    // the comment token is dead for this extraction
                }
                '\'' | '"' => {
                    let raw = self.scan_string("", c)?;
                    tokens.push((PyToken::Str(raw), token_lineno));
                }
                _ if c.is_alphanumeric() || c == '_' => {
                    // a NAME, or a string with a prefix (`r'...'`, `rb'...'`)
                    let start = self.pos;
                    while let Some(&c) = self.chars.get(self.pos) {
                        if c.is_alphanumeric() || c == '_' {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    let name: String = self.chars[start..self.pos].iter().collect();
                    let is_quote = matches!(self.chars.get(self.pos), Some(q) if *q == '\'' || *q == '"');
                    let lowered = name.to_ascii_lowercase();
                    let is_prefix = is_quote
                        && !lowered.is_empty()
                        && lowered.len() <= 2
                        && lowered.chars().all(|c| matches!(c, 'r' | 'u' | 'b' | 'f'));
                    if is_prefix {
                        let quote = self.chars[self.pos];
                        let raw = self.scan_string(&name, quote)?;
                        if lowered.contains('f') {
                            tokens.push((PyToken::FString, token_lineno));
                        } else {
                            tokens.push((PyToken::Str(raw), token_lineno));
                        }
                    } else {
                        tokens.push((PyToken::Name(name), token_lineno));
                    }
                }
                _ if c.is_ascii_digit() => {
                    // a number token (its value never matters here, only that
                    // it is not a string and not NL)
                    while let Some(&c) = self.chars.get(self.pos) {
                        if c.is_alphanumeric() || c == '_' || c == '.' {
                            self.pos += 1;
                        } else if (c == '+' || c == '-')
                            && matches!(self.chars.get(self.pos.wrapping_sub(1)), Some('e') | Some('E'))
                        {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    tokens.push((PyToken::Other, token_lineno));
                }
                _ => {
                    // operators: one character at a time; only ( ) [ ] , : and
                    // (indirectly) their absence matter to the extractor
                    self.pos += 1;
                    tokens.push((PyToken::Op(c), token_lineno));
                }
            }
        }
        Ok(tokens)
    }

    /// Consume one string literal starting at the current position (its
    /// opening quote), given the prefix already consumed; return the raw
    /// token (prefix and quotes included), like the STRING token of tokenize.
    fn scan_string(&mut self, prefix: &str, quote: char) -> OdooResult<String> {
        let mut raw = String::from(prefix);
        raw.push(quote);
        // triple quotes first
        let triple =
            self.chars.get(self.pos + 1) == Some(&quote) && self.chars.get(self.pos + 2) == Some(&quote);
        if triple {
            raw.push(quote);
            raw.push(quote);
            self.pos += 3;
            let mut quote_run = 0;
            loop {
                let Some(&c) = self.chars.get(self.pos) else {
                    return Err(OdooError::internal("unterminated triple-quoted string literal"));
                };
                raw.push(c);
                self.pos += 1;
                if c == '\n' {
                    self.lineno += 1;
                    quote_run = 0;
                } else if c == quote {
                    quote_run += 1;
                    if quote_run == 3 {
                        return Ok(raw);
                    }
                } else {
                    quote_run = 0;
                }
            }
        }
        self.pos += 1;
        loop {
            let Some(&c) = self.chars.get(self.pos) else {
                return Err(OdooError::internal("unterminated string literal"));
            };
            if c == '\r' || c == '\n' {
                return Err(OdooError::internal(
                    "unterminated string literal (EOL in single-quoted string)",
                ));
            }
            if c == '\\' {
                raw.push(c);
                self.pos += 1;
                // the escape consumes the next character; a raw string keeps
                // it, and even there it cannot be the closing quote. A
                // backslash before a line end is a continuation inside the
                // string, so it is kept (the escape loop drops it later).
                if let Some(&escaped) = self.chars.get(self.pos) {
                    raw.push(escaped);
                    self.pos += 1;
                    if escaped == '\n' {
                        self.lineno += 1;
                    } else if escaped == '\r' {
                        self.lineno += 1;
                        if self.chars.get(self.pos) == Some(&'\n') {
                            raw.push('\n');
                            self.pos += 1;
                        }
                    }
                }
                continue;
            }
            if c == quote {
                raw.push(c);
                self.pos += 1;
                return Ok(raw);
            }
            raw.push(c);
            self.pos += 1;
        }
    }
}

/// `_parse_python_string(value, encoding, future_flags)`: evaluate the string
/// token (prefix and quotes included) the way Python would and return its
/// value. Byte literals (`b'...'`) return `None` like in babel; `\N{...}`
/// named escapes and unknown escapes return `None` too (they would fail the
/// `compile()` of babel — named escapes would need the Unicode name database).
fn parse_python_string(raw: &str) -> Option<String> {
    let chars: Vec<char> = raw.chars().collect();
    // the prefix: the letters before the first quote
    let mut index = 0;
    while matches!(chars.get(index), Some(c) if c.is_ascii_alphabetic()) {
        index += 1;
    }
    let prefix: String = chars[..index].iter().collect();
    let quote = *chars.get(index)?;
    let quote_len = if chars.get(index + 1) == Some(&quote) && chars.get(index + 2) == Some(&quote) {
        3
    } else {
        1
    };
    if chars.len() < index + 2 * quote_len {
        return None;
    }
    let body: String = chars[index + quote_len..chars.len() - quote_len].iter().collect();
    let lowered_prefix = prefix.to_ascii_lowercase();
    if lowered_prefix.contains('b') {
        // byte strings are not translatable (babel returns None)
        return None;
    }
    let is_raw = lowered_prefix.contains('r');
    let mut out = String::with_capacity(body.len());
    let body_chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    while i < body_chars.len() {
        let c = body_chars[i];
        if c != '\\' || is_raw {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        let Some(escaped) = body_chars.get(i) else {
            // a trailing backslash cannot happen inside a well-formed literal
            return None;
        };
        i += 1;
        match escaped {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'v' => out.push('\x0b'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '\n' => {} // line continuation
            '\r' => {
                if body_chars.get(i) == Some(&'\n') {
                    i += 1;
                }
            }
            '0'..='7' => {
                // up to three octal digits
                let mut value: u32 = escaped.to_digit(8).unwrap_or(0);
                let mut digits = 1;
                while digits < 3 {
                    match body_chars.get(i).and_then(|c| c.to_digit(8)) {
                        Some(digit) => {
                            value = value * 8 + digit;
                            i += 1;
                            digits += 1;
                        }
                        None => break,
                    }
                }
                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
            }
            'x' => {
                let mut value = 0u32;
                let mut digits = 0;
                while digits < 2 {
                    match body_chars.get(i).and_then(|c| c.to_digit(16)) {
                        Some(digit) => {
                            value = value * 16 + digit;
                            i += 1;
                            digits += 1;
                        }
                        None => break,
                    }
                }
                if digits == 0 {
                    return None; // invalid escape, like the SyntaxError of compile()
                }
                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
            }
            'u' | 'U' => {
                let want = if *escaped == 'u' { 4 } else { 8 };
                let mut value = 0u32;
                let mut digits = 0;
                while digits < want {
                    match body_chars.get(i).and_then(|c| c.to_digit(16)) {
                        Some(digit) => {
                            value = value * 16 + digit;
                            i += 1;
                            digits += 1;
                        }
                        None => break,
                    }
                }
                if digits != want {
                    return None;
                }
                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
            }
            // \N{...} named escapes would need the Unicode name database
            _ => return None,
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// extract_javascript (babel.messages.extract.extract_javascript + jslexer)
// ---------------------------------------------------------------------------

/// One token of the JavaScript lexer (`babel.messages.jslexer.Token`).
#[derive(Debug, Clone, PartialEq)]
enum JsToken {
    Name(String),
    /// A single-quote or double-quote string, quotes included.
    Str(String),
    /// A template string, back-ticks included.
    TemplateString(String),
    /// A regular-expression literal (classified, never parsed).
    Regexp(String),
    Operator(String),
    /// The (limited) JSX tag token of the lexer.
    JsxTag(String),
    LineComment,
    MultilineComment,
}

/// `may_divide = _indicates_division(last_token)`.
fn js_indicates_division(token: &JsToken) -> bool {
    match token {
        JsToken::Operator(op) => matches!(op.as_str(), ")" | "]" | "}" | "++" | "--"),
        JsToken::Name(_) | JsToken::Str(_) | JsToken::Regexp(_) => true,
        _ => false,
    }
}

/// The operator list of the lexer (`jslexer.operators`, sorted longest first;
/// the sort is stable, so same-length operators keep their original order).
const JS_OPERATORS: [&str; 43] = [
    ">>>=", "<<=", ">>=", ">>>", "!=", "==", "<=", ">=", "+=", "-=", "*=", "%=", "<<", ">>", "&=",
    "|=", "&&", "||", "^=", "--", "++", "+", "-", "*", "%", "<", ">", "=", "&", "|", "^", "(", ")",
    "[", "]", "{", "}", "!", "~", ",", ";", ".", ":",
];

/// `line_re = (\r\n|\n|\r)`: count the line ends of a token value.
fn count_line_ends(text: &str) -> u64 {
    let mut count = 0u64;
    let mut rest = text;
    while let Some(idx) = rest.find(|c| c == '\r' || c == '\n') {
        count += 1;
        let end_len = if rest[idx..].starts_with("\r\n") { 2 } else { 1 };
        rest = &rest[idx + end_len..];
    }
    count
}

/// `_tokenize(source, jsx=True, dotted=False, template_string=True)`: the
/// hand lexer of `babel.messages.jslexer`. `dotted` is false for the Odoo
/// keywords (none carries a dot), so dotted names tokenize as separate name
/// tokens. Tokens that the Python lexer drops (`\s+` and the `<!--` HTML-open
/// comment carry no type) are not yielded at all.
fn js_lex(source: &str) -> Vec<(JsToken, u64)> {
    let chars: Vec<char> = source.chars().collect();
    let len = chars.len();
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    let mut lineno: u64 = 1;
    let mut may_divide = false;

    while pos < len {
        let token_lineno = lineno;
        // whitespace: no token
        if chars[pos].is_whitespace() {
            let start = pos;
            while pos < len && chars[pos].is_whitespace() {
                pos += 1;
            }
            let text: String = chars[start..pos].iter().collect();
            lineno += count_line_ends(&text);
            continue;
        }
        // `<!--[^\r\n]*`: no token
        if chars[pos] == '<' && chars[pos..].starts_with(&['<', '!']) {
            let mut end = pos + 4;
            while end < len && !matches!(chars[end], '\r' | '\n') {
                end += 1;
            }
            let text: String = chars[pos..end].iter().collect();
            pos = end;
            lineno += count_line_ends(&text);
            continue;
        }
        let step = js_next_token(&chars, &mut pos, may_divide);
        let Some((token, text)) = step else {
            // woops. invalid syntax. jump one char ahead and try again.
            pos += 1;
            continue;
        };
        may_divide = js_indicates_division(&token);
        lineno += count_line_ends(&text);
        tokens.push((token, token_lineno));
    }
    tokens
}

/// One step of the JS lexer: the token starting at `*pos` (which it advances),
/// or `None` when no rule matched (`_tokenize` then jumps one character
/// ahead).
fn js_next_token(
    chars: &[char],
    pos: &mut usize,
    may_divide: bool,
) -> Option<(JsToken, String)> {
    let len = chars.len();
    if chars[*pos] == '/' && chars.get(*pos + 1) == Some(&'/') {
        let mut end = *pos + 2;
        while end < len && !matches!(chars[end], '\r' | '\n') {
            end += 1;
        }
        let text: String = chars[*pos..end].iter().collect();
        *pos = end;
        return Some((JsToken::LineComment, text));
    }
    if chars[*pos] == '/' && chars.get(*pos + 1) == Some(&'*') {
        // `/\*.*?\*/`; an unterminated comment runs to the end
        let mut end = *pos + 2;
        while end + 1 < len && !(chars[end] == '*' && chars[end + 1] == '/') {
            end += 1;
        }
        let text_end = if end + 1 < len { end + 2 } else { len };
        let text: String = chars[*pos..text_end].iter().collect();
        *pos = text_end;
        return Some((JsToken::MultilineComment, text));
    }
    if chars[*pos].is_alphanumeric() || chars[*pos] == '_' || chars[*pos] == '$' {
        // name_re `[\w$_][\w\d$_]*`: tried before the number rule, so a
        // digit-starting word is a name token too, like in babel
        let start = *pos;
        while *pos < len && (chars[*pos].is_alphanumeric() || chars[*pos] == '_' || chars[*pos] == '$') {
            *pos += 1;
        }
        let text: String = chars[start..*pos].iter().collect();
        return Some((JsToken::Name(text.clone()), text));
    }
    // jsx_tag `(?:</?[^>\s]+|/>)` (case-insensitive), tried before the
    // operator rule like in babel
    if let Some(text) = js_match_jsx_tag(chars, *pos) {
        *pos += text.chars().count();
        return Some((JsToken::JsxTag(text.clone()), text));
    }
    let matched = JS_OPERATORS.iter().find(|op| {
        let op_chars: Vec<char> = op.chars().collect();
        chars[*pos..].starts_with(&op_chars)
    });
    if let Some(op) = matched {
        let text = op.to_string();
        *pos += text.chars().count();
        return Some((JsToken::Operator(text.clone()), text));
    }
    if chars[*pos] == '/' {
        if may_divide {
            // division_re `/=?`
            let end = if chars.get(*pos + 1) == Some(&'=') { *pos + 2 } else { *pos + 1 };
            let text: String = chars[*pos..end].iter().collect();
            *pos = end;
            return Some((JsToken::Operator(text.clone()), text));
        }
        // regex_re `/(?:[^/\\]*(?:\\.[^/\\]*)*)/[a-zA-Z]*`
        let mut end = *pos + 1;
        while end < len {
            if chars[end] == '\\' {
                end += 2;
            } else if chars[end] == '/' {
                end += 1;
                break;
            } else {
                end += 1;
            }
        }
        while end < len && chars[end].is_ascii_alphabetic() {
            end += 1;
        }
        let end = end.min(len);
        let text: String = chars[*pos..end].iter().collect();
        *pos = end;
        return Some((JsToken::Regexp(text.clone()), text));
    }
    if chars[*pos] == '`' {
        // template_string `` `(?:[^`\\]*(?:\\.[^`\\]*)*)` ``
        let start = *pos;
        *pos += 1;
        while *pos < len {
            if chars[*pos] == '\\' {
                *pos += 2;
            } else if chars[*pos] == '`' {
                *pos += 1;
                break;
            } else {
                *pos += 1;
            }
        }
        let end = (*pos).min(len);
        let text: String = chars[start..end].iter().collect();
        return Some((JsToken::TemplateString(text.clone()), text));
    }
    if chars[*pos] == '\'' || chars[*pos] == '"' {
        // string: to the (unescaped) closing quote, newlines included
        let quote = chars[*pos];
        let start = *pos;
        *pos += 1;
        while *pos < len {
            if chars[*pos] == '\\' {
                *pos += 2;
            } else if chars[*pos] == quote {
                *pos += 1;
                break;
            } else {
                *pos += 1;
            }
        }
        let end = (*pos).min(len);
        let text: String = chars[start..end].iter().collect();
        return Some((JsToken::Str(text.clone()), text));
    }
    None
}

/// The `jsx_tag` rule of the lexer: `</?[^>\s]+` or `/>` (case-insensitive).
fn js_match_jsx_tag(chars: &[char], pos: usize) -> Option<String> {
    let len = chars.len();
    if chars[pos] == '/' {
        // `/>' only
        if chars.get(pos + 1) == Some(&'>') {
            return Some("/>".to_string());
        }
        return None;
    }
    if chars[pos] != '<' {
        return None;
    }
    // one optional '/' after '<', then at least one non-space, non-'>'
    let mut end = pos + 1;
    if chars.get(end) == Some(&'/') {
        end += 1;
    }
    let start = end;
    while end < len && chars[end] != '>' && !chars[end].is_whitespace() {
        end += 1;
    }
    if end == start {
        return None;
    }
    Some(chars[pos..end].iter().collect())
}

/// `extract_javascript(source, keywords)`: the translatable terms of the
/// JavaScript source as `(lineno, funcname, message, comments)`.
pub fn extract_javascript(source: &str, keywords: &[&str]) -> OdooResult<Vec<BabelExtracted>> {
    let tokens = js_lex(source);
    let mut results = Vec::new();

    // the state machine of babel's extract_javascript
    let mut funcname: Option<String> = None;
    let mut message_lineno: Option<u64> = None;
    let mut messages: Vec<Option<String>> = Vec::new();
    let mut last_argument: Option<String> = None;
    let mut concatenate_next = false;
    let mut call_stack: isize = -1;
    let mut last_token: Option<JsToken> = None;

    for (token, lineno) in tokens {
        // Turn keyword`foo` expressions into keyword("foo") calls: a keyword,
        // nothing seen after it yet, and a template string
        let template_call = funcname.is_some()
            && matches!(last_token, Some(JsToken::Name(_)))
            && matches!(&token, JsToken::TemplateString(_));
        let token = if let JsToken::TemplateString(value) = &token {
            if template_call {
                message_lineno = Some(lineno);
                messages = vec![Some(js_unquote_string(value))];
                call_stack = 0;
                JsToken::Operator(")".to_string())
            } else {
                token.clone()
            }
        } else {
            token.clone()
        };
        // parse_template_string is not enabled by the Odoo call

        if token == JsToken::Operator("(".to_string()) {
            if funcname.is_some() {
                message_lineno = Some(lineno);
                call_stack += 1;
            }
        } else if call_stack == -1 && token == JsToken::LineComment {
            // no comment tags: the translator comments never fill
        } else if token == JsToken::MultilineComment {
            // only one multi-line comment may precede a translation (the
            // comment list is cleared; nothing is collected without tags)
        } else if funcname.is_some() && call_stack == 0 {
            if token == JsToken::Operator(")".to_string()) {
                if last_argument.is_some() {
                    messages.push(last_argument.take());
                }
                // keywords[funcname] is None: the first argument only, which
                // must be a non-empty string (`_match_messages_against_spec`)
                if let Some(message) = first_argument_message(&messages) {
                    results.push((message_lineno, funcname.clone(), message, Vec::new()));
                }
                funcname = None;
                message_lineno = None;
                last_argument = None;
                concatenate_next = false;
                messages.clear();
                call_stack = -1;
            } else if let JsToken::Str(value) | JsToken::TemplateString(value) = &token {
                let new_value = js_unquote_string(value);
                if concatenate_next {
                    let mut merged = last_argument.take().unwrap_or_default();
                    merged.push_str(&new_value);
                    last_argument = Some(merged);
                    concatenate_next = false;
                } else {
                    last_argument = Some(new_value);
                }
            } else if let JsToken::Operator(op) = &token {
                if op == "," {
                    if last_argument.is_some() {
                        messages.push(last_argument.take());
                        last_argument = None;
                    } else {
                        messages.push(None);
                    }
                    concatenate_next = false;
                } else if op == "+" {
                    concatenate_next = true;
                }
            }
        } else if call_stack > 0 && token == JsToken::Operator(")".to_string()) {
            call_stack -= 1;
        } else if funcname.is_some() && call_stack == -1 {
            funcname = None;
        } else if let JsToken::Name(name) = &token {
            let not_a_function_declaration =
                !matches!(&last_token, Some(JsToken::Name(previous)) if previous == "function");
            if keywords.contains(&name.as_str()) && not_a_function_declaration {
                funcname = Some(name.clone());
            }
        }
        last_token = Some(token);
    }
    Ok(results)
}

/// `_unquote_string` of the JS lexer: unquote a `'...'` / `"..."` / `` `...` ``
/// token with the JavaScript escape rules, including babel's quirks (the
/// `\<newline>` join keeps the newline, `u` escapes consume up to four hex
/// digits, bogus escapes lose their backslash).
fn js_unquote_string(string: &str) -> String {
    let chars: Vec<char> = string.chars().collect();
    let count = chars.len();
    let inner: &[char] = if count >= 2 { &chars[1..count - 1] } else { &[] };
    // line_join_re: a backslash before a line end disappears (the line end
    // itself is kept, like babel's `sub('\\1', ...)`)
    let mut joined: Vec<char> = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        if inner[i] == '\\' {
            match inner.get(i + 1) {
                // babel replaces `\<newline>` with the newline itself (the
                // backslash only disappears), so the line end stays
                Some('\n') => {
                    joined.push('\n');
                    i += 2;
                    continue;
                }
                Some('\r') => {
                    joined.push('\r');
                    i += 1;
                    if inner.get(i + 1) == Some(&'\n') {
                        joined.push('\n');
                        i += 1;
                    }
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }
        joined.push(inner[i]);
        i += 1;
    }

    let mut result = String::with_capacity(joined.len());
    let mut pos = 0usize;
    while pos < joined.len() {
        let escape_pos = match joined[pos..].iter().position(|c| *c == '\\') {
            Some(offset) => pos + offset,
            None => break,
        };
        result.extend(&joined[pos..escape_pos]);
        let Some(next_char) = joined.get(escape_pos + 1).copied() else {
            result.push('\\');
            pos = escape_pos + 1;
            continue;
        };
        match next_char {
            'b' | 'f' | 'n' | 'r' | 't' | 'v' => {
                result.push(match next_char {
                    'b' => '\x08',
                    'f' => '\x0c',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    _ => '\x0b',
                });
                pos = escape_pos + 2;
            }
            'u' | 'U' => {
                // `\u{1F600}` codepoint escapes first (`u` only)
                if next_char == 'u' && joined.get(escape_pos + 2) == Some(&'{') {
                    let mut digits = String::new();
                    let mut scan = escape_pos + 3;
                    while scan < joined.len() && joined[scan].is_ascii_hexdigit() {
                        digits.push(joined[scan]);
                        scan += 1;
                    }
                    if scan < joined.len() && joined[scan] == '}' && !digits.is_empty() {
                        if let Ok(value) = u32::from_str_radix(&digits, 16) {
                            if value <= 0x10FFFF {
                                result.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                                pos = scan + 1;
                                continue;
                            }
                        }
                    }
                }
                // consume up to four hex digits; four make a character,
                // fewer are kept after the `u` (babel's quirk)
                let mut hex = String::new();
                let mut consumed = 0usize;
                while consumed < 4
                    && escape_pos + 2 + consumed < joined.len()
                    && joined[escape_pos + 2 + consumed].is_ascii_hexdigit()
                {
                    hex.push(joined[escape_pos + 2 + consumed]);
                    consumed += 1;
                }
                if consumed == 4 {
                    if let Ok(value) = u32::from_str_radix(&hex, 16) {
                        result.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                        pos = escape_pos + 6;
                        continue;
                    }
                }
                if !hex.is_empty() {
                    result.push(next_char);
                    result.push_str(&hex);
                    pos = escape_pos + 2 + consumed;
                } else {
                    result.push(next_char);
                    pos = escape_pos + 2;
                }
            }
            'x' | 'X' => {
                let mut hex = String::new();
                let mut consumed = 0usize;
                while consumed < 2
                    && escape_pos + 2 + consumed < joined.len()
                    && joined[escape_pos + 2 + consumed].is_ascii_hexdigit()
                {
                    hex.push(joined[escape_pos + 2 + consumed]);
                    consumed += 1;
                }
                if !hex.is_empty() {
                    if let Ok(value) = u32::from_str_radix(&hex, 16) {
                        result.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                        pos = escape_pos + 2 + consumed;
                        continue;
                    }
                }
                result.push(next_char);
                pos = escape_pos + 2;
            }
            // a bogus escape: just remove the backslash
            other => {
                result.push(other);
                pos = escape_pos + 2;
            }
        }
    }
    if pos < joined.len() {
        result.extend(&joined[pos..]);
    }
    result
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn py_terms(source: &str) -> Vec<(Option<u64>, String)> {
        extract_python(source, &["_", "_lt"])
            .unwrap()
            .into_iter()
            .map(|(lineno, _funcname, message, _comments)| (lineno, message))
            .collect()
    }

    #[test]
    fn test_extract_python_simple_call() {
        // babel's doctest: print(_('Hello, world!')) on line 3
        let source = "# foo module\ndef run(argv):\n   print(_('Hello, world!'))\n";
        assert_eq!(py_terms(source), vec![(Some(3), "Hello, world!".to_string())]);
    }

    #[test]
    fn test_extract_python_keywords_and_escapes() {
        let source = concat!(
            "a = _('One')\n",
            "b = _lt(\"Two\")\n",
            "c = _('Three\\\n",
            "arg')\n",
            "d = _('multi\\nline')\n",
            "e = _('\\u00e9t\\u00e9')\n",
            "f = _lt(r'raw\\n stays')\n",
        );
        let terms = py_terms(source);
        assert_eq!(terms[0], (Some(1), "One".to_string()));
        assert_eq!(terms[1], (Some(2), "Two".to_string()));
        assert_eq!(terms[2], (Some(3), "Threearg".to_string()));
        assert_eq!(terms[3], (Some(5), "multi\nline".to_string()));
        assert_eq!(terms[4], (Some(6), "été".to_string()));
        assert_eq!(terms[5], (Some(7), "raw\\n stays".to_string()));
    }

    #[test]
    fn test_extract_python_skips_non_string_and_empty() {
        let source = "x = _(variable)\ny = _('')\nz = _(f'dynamic {name}')\nw = _(b'bytes')\n";
        assert!(py_terms(source).is_empty());
    }

    #[test]
    fn test_extract_python_second_argument_not_extracted() {
        // the spec is the first argument only: a None first argument discards
        // the call, and only the first string is the message
        let source = "a = _(ctx, 'second')\nb = _('first', 'second')\n";
        assert_eq!(py_terms(source), vec![(Some(2), "first".to_string())]);
    }

    #[test]
    fn test_extract_python_nested_calls() {
        // the nested `_` call overwrites the keyword while deep in the outer
        // arguments; its close is consumed as a paren pop, so only the outer
        // first argument is extracted, like in babel
        let source = "a = _('inner %s', other(_('nested')))\nb = _lt('after')\n";
        let terms = py_terms(source);
        assert_eq!(terms[0].1, "inner %s");
        assert_eq!(terms[1].1, "after");
    }

    #[test]
    fn test_extract_python_underscore_not_a_call() {
        // an identifier `_` not followed by a call, and a default argument in
        // a def line, do not produce terms
        let source = "x = _\ndef gettext(arg='message'):\n    pass\n";
        assert!(py_terms(source).is_empty());
    }

    #[test]
    fn test_extract_python_bracket_after_keyword_does_not_confuse() {
        // `_[key]` closes its "call" at the `]` and the next `_('ok')` opens a
        // second one: two terms, exactly like real babel yields them
        // (checked against babel.messages.extract.extract_python)
        let source = "d = {'k': 1}\nv = _['k']\nw = _('ok')\n";
        let terms = py_terms(source);
        assert_eq!(
            terms,
            vec![(Some(2), "k".to_string()), (Some(3), "ok".to_string())]
        );
    }

    #[test]
    fn test_extract_python_triple_quoted_string() {
        let source = "t = _('''goof\nball''')\n";
        assert_eq!(py_terms(source), vec![(Some(1), "goof\nball".to_string())]);
    }

    #[test]
    fn test_extract_python_unterminated_string_is_an_error() {
        let err = extract_python("x = _('oops\n", &["_"]);
        assert!(err.is_err());
    }

    fn js_terms(source: &str) -> Vec<String> {
        extract_javascript(source, &["_t"])
            .unwrap()
            .into_iter()
            .map(|(_lineno, _funcname, message, _comments)| message)
            .collect()
    }

    #[test]
    fn test_extract_javascript_simple_calls() {
        let source = "const a = _t('Hello');\nconst b = _t(\"World\");\n";
        assert_eq!(js_terms(source), vec!["Hello".to_string(), "World".to_string()]);
    }

    #[test]
    fn test_extract_javascript_escapes_and_concatenation() {
        // `_t('x', 1)` yields 'x': the spec is the first argument, the second
        // one is ignored (babel behaves the same)
        let source = "a = _t('line\\nbreak');\nb = _t('one' + ' two');\nc = _t('x', 1);\n";
        assert_eq!(
            js_terms(source),
            vec!["line\nbreak".to_string(), "one two".to_string(), "x".to_string()]
        );
    }

    #[test]
    fn test_extract_javascript_template_call() {
        // keyword`foo` (no parens) turns into keyword("foo") and closes the
        // call there
        let source = "const a = _t`back`;\n";
        assert_eq!(js_terms(source), vec!["back".to_string()]);
        // inside a call, a template string is a plain string argument and
        // `+` concatenates, like in babel
        let source = "const a = _t(`back` + \"tick\");\n";
        assert_eq!(js_terms(source), vec!["backtick".to_string()]);
    }

    #[test]
    fn test_extract_javascript_regex_and_division() {
        // a regex literal after a name must not swallow the strings; a
        // division after a number neither
        let source = "var re = /x\\/y/g;\nvar half = 10/2;\nconst t = _t('kept');\n";
        assert_eq!(js_terms(source), vec!["kept".to_string()]);
    }

    #[test]
    fn test_extract_javascript_comments_and_keywords_not_extracted() {
        let source = concat!(
            "// _t('in a comment');\n",
            "/* _t('in a block'); */\n",
            "function _t(x) { return x; }\n",
            "_t('real');\n",
        );
        // the `function _t` declaration is skipped (`last_token` is 'function')
        assert_eq!(js_terms(source), vec!["real".to_string()]);
    }

    #[test]
    fn test_extract_javascript_unquote_escapes() {
        assert_eq!(js_unquote_string("'a\\tb\\u00e9\\x41\\q'"), "a\tbéAq");
    }

    #[test]
    fn test_extract_javascript_unquote_line_join() {
        // babel's line join keeps the newline (the backslash only disappears)
        assert_eq!(js_unquote_string("`line1\\\nline2`"), "line1\nline2");
    }

    #[test]
    fn test_extract_javascript_nothing_extracted_without_string_argument() {
        let source = "a = _t(x);\nb = _t('');\n";
        assert!(js_terms(source).is_empty());
    }
}
