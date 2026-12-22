//! Port of `odoo/addons/account/models/account_report.py` (1081 lines) and
//! `odoo/addons/account/models/account_root.py` (41 lines)
//! (unit account-mdl-account_report): `AccountReport` (`account.report`),
//! `AccountReportLine` (`account.report.line`), `AccountReportExpression`
//! (`account.report.expression`), `AccountReportColumn`
//! (`account.report.column`), `AccountReportExternalValue`
//! (`account.report.external.value`) and `AccountRoot` (`account.root`).
//!
//! The bodies live in the submodules next to this file: [`report`] (the
//! `AccountReport` `ModelDef` description), [`report_methods`] (its method
//! bodies), [`line`] (`AccountReportLine`), [`expression`] (the
//! `AccountReportExpression` `ModelDef`), [`expression_methods`] (its method
//! bodies), [`column`] (the two definition-only classes) and [`root`]
//! (`AccountRoot`, the two-digit account-code roots).

#[path = "account_report/report.rs"]
pub mod report;
#[path = "account_report/report_methods.rs"]
pub mod report_methods;
#[path = "account_report/line.rs"]
pub mod line;
#[path = "account_report/expression.rs"]
pub mod expression;
#[path = "account_report/expression_methods.rs"]
pub mod expression_methods;
#[path = "account_report/column.rs"]
pub mod column;
#[path = "account_report/root.rs"]
pub mod root;
#[cfg(test)]
#[path = "account_report/test_fixture.rs"]
mod test_fixture;

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::SelectionSpec;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use regex::Regex;

// ---------------------------------------------------------------------------
// Module-level constants (account_report.py:12-43).
// ---------------------------------------------------------------------------

/// `FIGURE_TYPE_SELECTION_VALUES` (account_report.py:12): the figure types
/// shared by the `figure_type` fields of the expressions and the columns.
pub(crate) static FIGURE_TYPE_SELECTION_VALUES: &[(&str, &str)] = &[
    ("monetary", "Monetary"),
    ("percentage", "Percentage"),
    ("integer", "Integer"),
    ("float", "Float"),
    ("date", "Date"),
    ("datetime", "Datetime"),
    ("boolean", "Boolean"),
    ("string", "String"),
    ("many2one", "Many2One"),
];

/// The `selection` of the `figure_type` fields.
pub(crate) fn figure_type_selection() -> SelectionSpec {
    selection_pairs(FIGURE_TYPE_SELECTION_VALUES)
}

/// The `selection` of `engine` (account_report.py:670-683); also the
/// `_description_selection` mapping `_validate_engine` takes its error
/// message label from.
pub(crate) static ENGINE_SELECTION: &[(&str, &str)] = &[
    ("domain", "Odoo Domain"),
    ("tax_tags", "Tax Tags"),
    ("aggregation", "Aggregate Other Formulas"),
    ("account_codes", "Prefix of Account Codes"),
    ("external", "External Value"),
    ("custom", "Custom Python Function"),
    ("text", "Plain Text"),
    ("reference", "Record Reference"),
];

/// `dict(..._description_selection(env))[engine]` of `_validate_engine`
/// (account_report.py:795).
pub(crate) fn engine_label(engine: &str) -> &'static str {
    ENGINE_SELECTION
        .iter()
        .find(|(value, _)| *value == engine)
        .map(|(_, label)| *label)
        .unwrap_or("")
}

/// `DOMAIN_REGEX` (account_report.py:24): the `-sum(...)` shortcut of the
/// domain engine. Python `re.match` anchors at the start; `.*` is greedy, so
/// group 2 runs to the last `)`.
pub(crate) static DOMAIN_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(-?sum)\((.*)\)").unwrap());

/// `CROSS_REPORT_REGEX` (account_report.py:25):
/// `cross_report(<id|xml_id>[, force_date_scope])`.
pub(crate) static CROSS_REPORT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^cross_report\((?<report>[^,\s]+)(,\s*(?<force_date_scope>force_date_scope))?\)$")
        .unwrap()
});

/// `number_regex` (account_report.py:35).
const NUMBER_REGEX: &str = r"[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?";
/// `report_line_code_regex` (account_report.py:36).
const REPORT_LINE_CODE_REGEX: &str = r"[+-]?[\s(]*[^().\s*/+\-]+\.[^().\s*/+\-]+";
/// `operator_regex` (account_report.py:37).
const OPERATOR_REGEX: &str = r"[\s*/+\-]";
/// `hard_formulas` (account_report.py:38).
const HARD_FORMULAS: &[&str] = &["sum_children"];

/// `AGGREGATION_ENGINE_FORMULA_REGEX` (account_report.py:39-43): an
/// aggregation formula is `sum_children` or an arithmetic combination of
/// numbers and `code.label` terms (a full match, as Python `fullmatch`).
pub(crate) static AGGREGATION_ENGINE_FORMULA_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    let joined = HARD_FORMULAS.join("|");
    Regex::new(&format!(
        "^(?:{joined}|\
         [\\s(]*(?:{NUMBER_REGEX}|{REPORT_LINE_CODE_REGEX})[\\s)]*\
         (?:{OPERATOR_REGEX}[\\s(]*(?:{NUMBER_REGEX}|{REPORT_LINE_CODE_REGEX})[\\s)]*)*)$"
    ))
    .unwrap()
});

/// `ACCOUNT_CODES_ENGINE_TERM_REGEX` (account_report.py:28-33) as a
/// hand-rolled match: the `regex` crate has no lookahead `(?=\\)` nor
/// lookbehind `(?<=[^CD])`, so the term grammar is matched with the same
/// backtracking order as Python — the plain `[A-Za-z\d.]` prefix first,
/// longest candidate down to the empty one, then the `tag(...)` form.
///
/// Returns the `prefix` group of the match (`Some("")` is a match whose
/// prefix is empty — falsy in Python, hence an invalid formula); `None` when
/// the token does not match at all.
pub(crate) fn account_codes_term_prefix(token: &str) -> Option<String> {
    let chars: Vec<char> = token.chars().collect();
    let mut start = 0usize;
    // (?P<sign>[+-]?)
    if matches!(chars.first(), Some('+' | '-')) {
        start = 1;
    }
    // The longest run of `[A-Za-z\d.]` from `start` (Python `\d` read as an
    // ASCII digit: the account codes are digits).
    let mut plain_end = start;
    while plain_end < chars.len() && is_prefix_char(chars[plain_end]) {
        plain_end += 1;
    }
    // First prefix alternative, greedy with backtracking.
    for end in (start..=plain_end).rev() {
        if let Some(prefix) = match_account_codes_tail(&chars, start, end) {
            return Some(prefix);
        }
    }
    // Second alternative: `tag\([\w.]+\)` — the guard/tail logic is the same.
    if let Some(end) = tag_prefix_end(&chars, start) {
        if let Some(prefix) = match_account_codes_tail(&chars, start, end) {
            return Some(prefix);
        }
    }
    None
}

/// A character of the plain prefix charset `[A-Za-z\d.]`.
fn is_prefix_char(c: char) -> bool {
    c.is_ascii_alphabetic() || c.is_ascii_digit() || c == '.'
}

/// Python `\w`: a word character (of `ref`'s word boundary and the tag
/// content `[\w.]+`).
pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The end (exclusive) of the `tag(<content>)` prefix when the token has that
/// shape at ``start``.
fn tag_prefix_end(chars: &[char], start: usize) -> Option<usize> {
    if !chars[start..].starts_with(&['t', 'a', 'g', '(']) {
        return None;
    }
    let mut i = start + 4;
    let content_start = i;
    while i < chars.len() && (is_word_char(chars[i]) || chars[i] == '.') {
        i += 1;
    }
    if i == content_start {
        return None;
    }
    if chars.get(i) == Some(&')') {
        Some(i + 1)
    } else {
        None
    }
}

/// The tail of an account-codes term once its prefix consumed
/// `[start, prefix_end)`: the guard `((?=\\)|(?<=[^CD]))`, the optional
/// excluded-prefix group `\\\((...)\)`, the optional balance character
/// `[DC]?` and the end of the token.
fn match_account_codes_tail(chars: &[char], start: usize, prefix_end: usize) -> Option<String> {
    // ((?=\\)|(?<=[^CD])): either a backslash follows (the excluded-prefix
    // group) or the character before the prefix is not C or D. An empty
    // prefix fails at the very start of the token, like the Python lookbehind.
    let lookahead_backslash = chars.get(prefix_end) == Some(&'\\');
    let lookbehind_ok = if prefix_end > start {
        let prev = chars[prefix_end - 1];
        prev != 'C' && prev != 'D'
    } else if prefix_end > 0 {
        // empty prefix: the character before is the sign
        chars[start - 1] != 'C' && chars[start - 1] != 'D'
    } else {
        false
    };
    if !(lookahead_backslash || lookbehind_ok) {
        return None;
    }
    // (\\\((?P<excluded_prefixes>([A-Za-z\d.]+,)*[A-Za-z\d.]*)\))?
    let mut pos = prefix_end;
    if chars.get(pos) == Some(&'\\') && chars.get(pos + 1) == Some(&'(') {
        if let Some(close) = find_excluded_prefixes_close(chars, pos + 2) {
            pos = close + 1;
        }
    }
    // (?P<balance_character>[DC]?)$
    if chars.get(pos) == Some(&'C') || chars.get(pos) == Some(&'D') {
        pos += 1;
    }
    if pos != chars.len() {
        return None;
    }
    Some(chars[start..prefix_end].iter().collect())
}

/// The position of the closing `\)` of the excluded-prefix group, provided
/// every character in between is in `[A-Za-z\d.]` or a comma.
fn find_excluded_prefixes_close(chars: &[char], from: usize) -> Option<usize> {
    let mut i = from;
    loop {
        match chars.get(i) {
            Some(c) if is_prefix_char(*c) || *c == ',' => i += 1,
            Some('\\') if chars.get(i + 1) == Some(&')') => return Some(i + 1),
            _ => return None,
        }
    }
}

/// `ACCOUNT_CODES_ENGINE_SPLIT_REGEX.split(formula)` (account_report.py:27):
/// a zero-width split `(?=[+-])` — before every `+` / `-`, keeping the sign
/// with the following token (a leading sign yields a first empty token, as in
/// Python).
pub(crate) fn split_account_codes_terms(formula: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for c in formula.chars() {
        if c == '+' || c == '-' {
            tokens.push(std::mem::take(&mut current));
        }
        current.push(c);
    }
    tokens.push(current);
    tokens
}

/// `re.sub(r'\s+', ' ', s)`: the tag-name normalization of `create`/`write`
/// (account_report.py:819, 834).
pub(crate) fn normalize_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_was_space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !last_was_space {
                out.push(' ');
            }
            last_was_space = true;
        } else {
            out.push(c);
            last_was_space = false;
        }
    }
    out
}

/// `re.split('[-+/*]', re.sub(r'[\s()]', '', formula))` (account_report.py:979):
/// the terms of an aggregation formula — the whitespace and parentheses are
/// dropped, the operator characters are the separators (dropped too, so a
/// leading sign yields a first empty piece, as in Python).
pub(crate) fn split_expression_terms(formula: &str) -> Vec<String> {
    let stripped: String = formula
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '(' && *c != ')')
        .collect();
    let mut terms = Vec::new();
    let mut current = String::new();
    for c in stripped.chars() {
        if matches!(c, '-' | '+' | '/' | '*') {
            terms.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    terms.push(current);
    terms
}

/// `re.match(r'^([0-9]*[.])?[0-9]*$', term)` (account_report.py:981): whether
/// an aggregation term is a number (anchored, hence a full match).
pub(crate) fn is_number_term(term: &str) -> bool {
    static NUMBER_TERM_REGEX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([0-9]*[.])?[0-9]*$").unwrap());
    NUMBER_TERM_REGEX.is_match(term)
}

/// `re.sub(f"(?<=\\W){old_code}(?=\\W)", new_code, s)` (account_report.py:365,
/// 371): replace the occurrences of ``old`` that are neither preceded nor
/// followed by a word character. Python interpolates the code into the
/// pattern; the port scans for the plain code with the same boundaries,
/// left to right, non-overlapping.
pub(crate) fn replace_unworded(text: &str, old: &str, new: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let old_chars: Vec<char> = old.chars().collect();
    if old_chars.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i..].starts_with(&old_chars[..])
            && (i == 0 || !is_word_char(chars[i - 1]))
            && (i + old_chars.len() == chars.len() || !is_word_char(chars[i + old_chars.len()]))
        {
            out.push_str(new);
            i += old_chars.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// `re.sub(r'''\bref\((?P<quote>['"])(?P<xmlid>.+?)(?P=quote)\)''', ...)` of
/// `_create_report_expression` (account_report.py:600): every `ref('xml_id')`
/// of the formula is replaced by the id of the referenced record. The pattern
/// has a backreference (`(?P=quote)`), which the `regex` crate does not
/// support, so the calls are matched by hand — the non-greedy `.+?` reads as
/// up to the first occurrence of the same quote character.
pub(crate) async fn subst_ref_calls(recs: &Records, formula: &str) -> OdooResult<String> {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len());
    let mut i = 0usize;
    while i < chars.len() {
        // `\bref\(`: 'r' at a word boundary, then "ef("
        if chars[i] == 'r'
            && (i == 0 || !is_word_char(chars[i - 1]))
            && chars.get(i + 1) == Some(&'e')
            && chars.get(i + 2) == Some(&'f')
            && chars.get(i + 3) == Some(&'(')
        {
            if let Some((_quote, xmlid, end)) = scan_ref_call(&chars, i + 4) {
                // str(self.env.ref(m['xmlid']).id)
                let record = recs
                    .env()
                    .ref_(&xmlid, true)
                    .await?
                    .ok_or_else(|| {
                        OdooError::internal(format!("No matching record found for given xml_id: {xmlid:?}"))
                    })?;
                let id = record
                    .ids()
                    .first()
                    .ok_or_else(|| OdooError::internal("ref() resolved to an empty recordset"))?;
                out.push_str(&id.to_value().to_string());
                i = end;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    Ok(out)
}

/// The `'xmlid')` part of a `ref(...)` call starting at ``from``: the quote
/// character, the xml_id and the index just past the closing `)`.
fn scan_ref_call(chars: &[char], from: usize) -> Option<(char, String, usize)> {
    let quote = *chars.get(from)?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let mut xmlid = String::new();
    let mut i = from + 1;
    loop {
        match chars.get(i) {
            Some(c) if *c == quote => {
                // (?P=quote)\)
                if chars.get(i + 1) == Some(&')') {
                    return Some((quote, xmlid, i + 2));
                }
                return None;
            }
            Some(c) => {
                xmlid.push(*c);
                i += 1;
            }
            None => return None,
        }
    }
}

// ---------------------------------------------------------------------------
// Shared helpers (the conventions of the dynamic calls between models).
// ---------------------------------------------------------------------------

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(id.as_i64().ok_or_else(|| {
            OdooError::internal("cannot pass a not-yet-saved recordset through a dynamic call")
        })?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    Ok(match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    })
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset of a dynamic-call result that carries one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The `SelectionSpec` of a static list of pairs.
pub(crate) fn selection_pairs(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(
        pairs.iter().map(|(value, label)| (value.to_string(), label.to_string())).collect(),
    )
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`: the five classes of account_report.py, then
/// account_root.py's `AccountRoot`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(report::AccountReport),
        Arc::new(line::AccountReportLine),
        Arc::new(expression::AccountReportExpression),
        Arc::new(column::AccountReportColumn),
        Arc::new(column::AccountReportExternalValue),
        Arc::new(root::AccountRoot),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("account.report".to_string()),
                Some("account.report.line".to_string()),
                Some("account.report.expression".to_string()),
                Some("account.report.column".to_string()),
                Some("account.report.external.value".to_string()),
                Some("account.root".to_string()),
            ]
        );
        for def in defs {
            assert_eq!(def.module(), "account");
        }
    }

    #[test]
    fn test_domain_regex_matches_the_python_re_match() {
        // Python `re.match` anchors at the start, `.*` is greedy: the formula
        // group is the whole domain literal (brackets included)
        let captures = DOMAIN_REGEX.captures("sum([('x', '=', 'y')])").unwrap();
        assert_eq!(&captures[1], "sum");
        assert_eq!(&captures[2], "[('x', '=', 'y')]");
        let captures = DOMAIN_REGEX.captures("-sum([('x', '=', 1)])").unwrap();
        assert_eq!(&captures[1], "-sum");
        assert_eq!(&captures[2], "[('x', '=', 1)]");
        // no match when the formula is not a (-?)sum(...) call
        assert!(DOMAIN_REGEX.captures("garbage").is_none());
    }

    #[test]
    fn test_cross_report_regex_groups() {
        let captures = CROSS_REPORT_REGEX.captures("cross_report(l10n_be.pnl_report)").unwrap();
        assert_eq!(&captures["report"], "l10n_be.pnl_report");
        assert!(captures.name("force_date_scope").is_none());
        let captures = CROSS_REPORT_REGEX.captures("cross_report(123, force_date_scope)").unwrap();
        assert_eq!(&captures["report"], "123");
        assert_eq!(captures.name("force_date_scope").unwrap().as_str(), "force_date_scope");
        // a second argument that is not `force_date_scope` does not match
        assert!(CROSS_REPORT_REGEX.captures("cross_report(1,2)").is_none());
        assert!(CROSS_REPORT_REGEX.captures("cross_report(1").is_none());
    }

    #[test]
    fn test_account_codes_term_prefix_follows_the_python_regex() {
        // a plain prefix, optionally with the balance character
        assert_eq!(account_codes_term_prefix("441100").as_deref(), Some("441100"));
        assert_eq!(account_codes_term_prefix("441100D").as_deref(), Some("441100"));
        assert_eq!(account_codes_term_prefix("441100C").as_deref(), Some("441100"));
        assert_eq!(account_codes_term_prefix("-441100").as_deref(), Some("441100"));
        assert_eq!(account_codes_term_prefix("+L100001").as_deref(), Some("L100001"));
        // a prefix cannot end on C or D unless followed by the excluded group
        assert_eq!(account_codes_term_prefix("441100CD"), None);
        assert_eq!(account_codes_term_prefix("CD"), None);
        assert_eq!(account_codes_term_prefix("+CD"), None);
        // the tag(...) form
        assert_eq!(account_codes_term_prefix("tag(tax_1)").as_deref(), Some("tag(tax_1)"));
        assert_eq!(account_codes_term_prefix("tag(tax.a)D").as_deref(), Some("tag(tax.a)"));
        // the excluded-prefix group \(...\)
        assert_eq!(account_codes_term_prefix("441100\\(120000\\)").as_deref(), Some("441100"));
        assert_eq!(
            account_codes_term_prefix("441100\\(120000,130000\\)D").as_deref(),
            Some("441100")
        );
        // `test(12)` — the formula of test_account_report.py:60 — has no prefix
        assert_eq!(account_codes_term_prefix("test(12)"), None);
        // an empty prefix only matches after a sign (the lookbehind then reads
        // the sign); Python: `if not prefix` — an invalid formula either way
        assert_eq!(account_codes_term_prefix("").is_some_and(|p| p.is_empty()), false);
        assert_eq!(account_codes_term_prefix("-").as_deref(), Some(""));
        assert_eq!(account_codes_term_prefix("D"), None);
    }

    #[test]
    fn test_split_account_codes_terms_keeps_the_sign() {
        // the `(?=[+-])` zero-width split: before every sign, the sign kept
        assert_eq!(
            split_account_codes_terms("441100+L100"),
            vec!["441100".to_string(), "+L100".to_string()]
        );
        assert_eq!(
            split_account_codes_terms("-A-B"),
            vec![String::new(), "-A".to_string(), "-B".to_string()]
        );
    }

    #[test]
    fn test_aggregation_formula_regex_is_a_fullmatch() {
        assert!(AGGREGATION_ENGINE_FORMULA_REGEX.is_match("sum_children"));
        assert!(AGGREGATION_ENGINE_FORMULA_REGEX.is_match("test_line_1.balance"));
        assert!(AGGREGATION_ENGINE_FORMULA_REGEX.is_match("test_line_1.balance + test_line_2.balance"));
        assert!(AGGREGATION_ENGINE_FORMULA_REGEX.is_match("test_line_1.balance * 2 + 3"));
        assert!(AGGREGATION_ENGINE_FORMULA_REGEX.is_match("(test_line_1.balance)"));
        assert!(AGGREGATION_ENGINE_FORMULA_REGEX.is_match(" - 1.5 - test_line_1.balance "));
        // no dot in the term, or a character no operator may follow
        assert!(!AGGREGATION_ENGINE_FORMULA_REGEX.is_match("test(12)"));
        assert!(!AGGREGATION_ENGINE_FORMULA_REGEX.is_match("bad formula!"));
        assert!(!AGGREGATION_ENGINE_FORMULA_REGEX.is_match("test_line_1.balance; DROP"));
    }

    #[test]
    fn test_split_expression_terms_and_number_terms() {
        // _get_aggregation_terms_details (account_report.py:979-981): the
        // operators are separators, the signs among them
        assert_eq!(
            split_expression_terms("A.balance + B.balance + A.other"),
            vec!["A.balance".to_string(), "B.balance".to_string(), "A.other".to_string()]
        );
        assert_eq!(split_expression_terms(" ( A.balance ) "), vec!["A.balance".to_string()]);
        assert_eq!(
            split_expression_terms("-5+2"),
            vec![String::new(), "5".to_string(), "2".to_string()]
        );
        // `re.match(r'^([0-9]*[.])?[0-9]*$', term)`
        assert!(is_number_term("5"));
        assert!(is_number_term("5."));
        assert!(is_number_term(".5"));
        assert!(is_number_term(""));
        assert!(!is_number_term("A.balance"));
    }

    #[test]
    fn test_normalize_spaces() {
        // `re.sub(r'\s+', ' ', s)`
        assert_eq!(normalize_spaces("a  b\tc\nd"), "a b c d");
        assert_eq!(normalize_spaces("  "), " ");
        assert_eq!(normalize_spaces("abc"), "abc");
    }

    #[test]
    fn test_replace_unworded() {
        // the `(?<=\W)code(?=\W)` substitutions of `copy` (account_report.py:365)
        assert_eq!(
            replace_unworded(" test_line_1.balance ", "test_line_1", "test_line_1_COPY"),
            " test_line_1_COPY.balance "
        );
        // an occurrence inside a word is kept
        assert_eq!(replace_unworded("xtest_line_1y", "test_line_1", "NEW"), "xtest_line_1y");
        // at the string boundaries the lookaround passes
        assert_eq!(replace_unworded("test_line_1.balance", "test_line_1", "N"), "N.balance");
        assert_eq!(replace_unworded("a test_line_1", "test_line_1", "N"), "a N");
    }

    #[test]
    fn test_engine_label() {
        // `dict(..._description_selection(env))[engine]` of _validate_engine
        assert_eq!(engine_label("external"), "External Value");
        assert_eq!(engine_label("domain"), "Odoo Domain");
        assert_eq!(engine_label("unknown"), "");
    }

    #[test]
    fn test_subst_ref_calls_matches_only_ref_literals() {
        let recs = test_fixture::recs_of("account.report");
        let formula = "sum(ref('some.xmlid')) + ref(\"other.xmlid\") + xref('no')";
        let result = test_fixture::block_on(subst_ref_calls(&recs, formula));
        // the fixture's ir.model.data finds no record: `env.ref` raises, which
        // is the Python behaviour for an unknown xml_id (ValueError)
        assert!(result.is_err());
    }
}
