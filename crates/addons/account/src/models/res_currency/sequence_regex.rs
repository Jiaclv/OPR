//! The sequence regex machinery of `odoo/addons/account/models/sequence_mixin.py`
//! (unit account-mdl-res_currency): the five class-level patterns
//! (`_sequence_year_range_monthly_regex`, `_sequence_year_range_regex`,
//! `_sequence_monthly_regex`, `_sequence_yearly_regex`,
//! `_sequence_fixed_regex`) and the pure helpers built on them
//! (`_make_regex_non_capturing`, `_truncate_year_to_length`, `_year_match`,
//! `_validate_fiscalyear_difference`, `_deduce_sequence_number_reset`,
//! `_get_sequence_format_param` and the Python `str.format` subset the format
//! strings use).
//!
//! The Python patterns use lookarounds — `((?<=\D)|(?<=^))` before the year
//! and `(?=\D)` after its two-digit branch — which the `regex` crate does not
//! support. The port implements the five fixed patterns with a small
//! backtracking matcher replicating the Python semantics (leftmost match,
//! lazy quantifiers expanding first, greedy ones shrinking, the optional
//! block of `_sequence_year_range_regex` tried first). The expected group
//! dicts of the tests were produced by running the Python regexes themselves —
//! see the status file, Deviations.

use odoo::prelude::*;

/// One piece of a sequence pattern.
#[derive(Clone, Debug)]
enum Tok {
    /// `.*?` — `prefix1`.
    LazyAny,
    /// `\D+?` / `\D*?` — the lazy non-digit runs (`prefix2`, `prefix3`,
    /// `prefix4`, `suffix`).
    LazyNonDigits { min: usize },
    /// `\D` — exactly one non-digit.
    OneNonDigit,
    /// `\d*` / `\d{0,9}` — the greedy digit run of `seq`.
    GreedyDigits { max: usize },
    /// `(0[1-9]|1[0-2])` — `month`.
    Month,
    /// The `year` / `year_end` group: preceded by a non-digit or the string
    /// start (`((?<=\D)|(?<=^))`), then `(19|20|21)\d{2}` or two digits
    /// followed by a non-digit (`(?=\D)`); the `_sequence_yearly_regex`
    /// variant makes the century optional and drops the lookahead.
    Year { century_optional: bool },
}

/// A span of the subject: `[start, end)` in chars.
type Span = (usize, usize);

/// The five class-level patterns of `sequence_mixin.py`, in deduce order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequencePattern {
    /// `_sequence_year_range_monthly_regex`.
    YearRangeMonthly,
    /// `_sequence_year_range_regex`.
    YearRange,
    /// `_sequence_monthly_regex`.
    Monthly,
    /// `_sequence_yearly_regex`.
    Yearly,
    /// `_sequence_fixed_regex`.
    Fixed,
}

const DEDUCE_ORDER: [(SequencePattern, &str, &[&str]); 5] = [
    (SequencePattern::YearRangeMonthly, "year_range_month", &["seq", "year", "year_end", "month"]),
    (SequencePattern::Monthly, "month", &["seq", "month", "year"]),
    (SequencePattern::YearRange, "year_range", &["seq", "year", "year_end"]),
    (SequencePattern::Yearly, "year", &["seq", "year"]),
    (SequencePattern::Fixed, "never", &["seq"]),
];

/// Python `\d` is any Unicode decimal digit; the port treats the ASCII digits
/// only (sequence formats are ASCII — see the status file, Deviations).
fn is_digit(c: char) -> bool {
    c.is_ascii_digit()
}

/// The regex texts of the five class-level patterns, as the Python source
/// builds them from its constants (sequence_mixin.py:32-46). The port's
/// matcher matches these exact strings; a model overriding one of the
/// `_sequence_*_regex` attributes (like `account.move` does with
/// `journal_id.sequence_override_regex`, account_move.py:93-111) needs a full
/// regex engine with lookarounds — those paths stay `todo!()`.
pub fn builtin_regex(pattern: SequencePattern) -> &'static str {
    match pattern {
        SequencePattern::YearRangeMonthly => {
            concat!(
                "^", "(?P<prefix1>.*?)",
                "(?P<year>((?<=\\D)|(?<=^))((19|20|21)\\d{2}|(\\d{2}(?=\\D))))",
                "(?P<prefix2>\\D)",
                "(?P<year_end>((?<=\\D)|(?<=^))((19|20|21)\\d{2}|(\\d{2}(?=\\D))))",
                "(?P<prefix3>\\D)",
                "(?P<month>(0[1-9]|1[0-2]))",
                "(?P<prefix4>\\D+?)",
                "(?P<seq>\\d*)",
                "(?P<suffix>\\D*?)",
                "$",
            )
        }
        SequencePattern::YearRange => {
            concat!(
                "^", "(?:",
                "(?P<prefix1>.*?)",
                "(?P<year>((?<=\\D)|(?<=^))((19|20|21)\\d{2}|(\\d{2}(?=\\D))))",
                "(?P<prefix2>\\D)",
                "(?P<year_end>((?<=\\D)|(?<=^))((19|20|21)\\d{2}|(\\d{2}(?=\\D))))",
                "(?P<prefix3>\\D+?)",
                ")?",
                "(?P<seq>\\d*)",
                "(?P<suffix>\\D*?)",
                "$",
            )
        }
        SequencePattern::Monthly => {
            concat!(
                "^", "(?P<prefix1>.*?)",
                "(?P<year>((?<=\\D)|(?<=^))((19|20|21)\\d{2}|(\\d{2}(?=\\D))))",
                "(?P<prefix2>\\D*?)",
                "(?P<month>(0[1-9]|1[0-2]))",
                "(?P<prefix3>\\D+?)",
                "(?P<seq>\\d*)",
                "(?P<suffix>\\D*?)",
                "$",
            )
        }
        SequencePattern::Yearly => {
            concat!(
                "^", "(?P<prefix1>.*?)",
                "(?P<year>((?<=\\D)|(?<=^))((19|20|21)?\\d{2}))",
                "(?P<prefix2>\\D+?)",
                "(?P<seq>\\d*)",
                "(?P<suffix>\\D*?)",
                "$",
            )
        }
        SequencePattern::Fixed => {
            concat!("^", "(?P<prefix1>.*?)", "(?P<seq>\\d{0,9})", "(?P<suffix>\\D*?)", "$")
        }
    }
}

/// Whether the regex string a model carries is the built-in one the port's
/// matcher implements.
pub fn is_builtin(pattern: SequencePattern, regex: &str) -> bool {
    regex == builtin_regex(pattern)
}

impl SequencePattern {
    /// The declared group names, in the order the regex declares them
    /// (the `groupdict()` keys, the placeholder order included).
    pub fn group_names(&self) -> &'static [&'static str] {
        match self {
            SequencePattern::YearRangeMonthly => {
                &["prefix1", "year", "prefix2", "year_end", "prefix3", "month", "prefix4", "seq", "suffix"]
            }
            SequencePattern::YearRange => &["prefix1", "year", "prefix2", "year_end", "prefix3", "seq", "suffix"],
            SequencePattern::Monthly => &["prefix1", "year", "prefix2", "month", "prefix3", "seq", "suffix"],
            SequencePattern::Yearly => &["prefix1", "year", "prefix2", "seq", "suffix"],
            SequencePattern::Fixed => &["prefix1", "seq", "suffix"],
        }
    }

    /// The tokens of the pattern, each with the group name it captures.
    fn tokens(&self) -> Vec<(Option<&'static str>, Tok)> {
        let year = |optional: bool| Tok::Year { century_optional: optional };
        match self {
            SequencePattern::YearRangeMonthly => vec![
                (Some("prefix1"), Tok::LazyAny),
                (Some("year"), year(false)),
                (Some("prefix2"), Tok::OneNonDigit),
                (Some("year_end"), year(false)),
                (Some("prefix3"), Tok::OneNonDigit),
                (Some("month"), Tok::Month),
                (Some("prefix4"), Tok::LazyNonDigits { min: 1 }),
                (Some("seq"), Tok::GreedyDigits { max: usize::MAX }),
                (Some("suffix"), Tok::LazyNonDigits { min: 0 }),
            ],
            SequencePattern::YearRange => vec![
                (Some("seq"), Tok::GreedyDigits { max: usize::MAX }),
                (Some("suffix"), Tok::LazyNonDigits { min: 0 }),
            ],
            SequencePattern::Monthly => vec![
                (Some("prefix1"), Tok::LazyAny),
                (Some("year"), year(false)),
                (Some("prefix2"), Tok::LazyNonDigits { min: 0 }),
                (Some("month"), Tok::Month),
                (Some("prefix3"), Tok::LazyNonDigits { min: 1 }),
                (Some("seq"), Tok::GreedyDigits { max: usize::MAX }),
                (Some("suffix"), Tok::LazyNonDigits { min: 0 }),
            ],
            SequencePattern::Yearly => vec![
                (Some("prefix1"), Tok::LazyAny),
                (Some("year"), year(true)),
                (Some("prefix2"), Tok::LazyNonDigits { min: 1 }),
                (Some("seq"), Tok::GreedyDigits { max: usize::MAX }),
                (Some("suffix"), Tok::LazyNonDigits { min: 0 }),
            ],
            SequencePattern::Fixed => vec![
                (Some("prefix1"), Tok::LazyAny),
                (Some("seq"), Tok::GreedyDigits { max: 9 }),
                (Some("suffix"), Tok::LazyNonDigits { min: 0 }),
            ],
        }
    }

    /// The token list of the `_sequence_year_range_regex` optional block
    /// (`(?:{prefix}{year}{prefix2}{year_end}{prefix3})?`).
    fn year_range_block() -> Vec<(Option<&'static str>, Tok)> {
        vec![
            (Some("prefix1"), Tok::LazyAny),
            (Some("year"), Tok::Year { century_optional: false }),
            (Some("prefix2"), Tok::OneNonDigit),
            (Some("year_end"), Tok::Year { century_optional: false }),
            (Some("prefix3"), Tok::LazyNonDigits { min: 1 }),
        ]
    }
}

/// The candidates of one token at `pos`, in the order Python's backtracking
/// tries them: lazy tokens yield the shortest first, greedy ones the longest.
fn candidates(token: &Tok, subject: &[char], pos: usize) -> Vec<Span> {
    match token {
        Tok::LazyAny => (pos..=subject.len()).map(|end| (pos, end)).collect(),
        Tok::LazyNonDigits { min } => {
            let mut spans = Vec::new();
            let mut end = pos + min;
            while end <= subject.len() && subject[pos..end].iter().all(|c| !is_digit(*c)) {
                spans.push((pos, end));
                end += 1;
            }
            spans
        }
        Tok::OneNonDigit => {
            if pos < subject.len() && !is_digit(subject[pos]) {
                vec![(pos, pos + 1)]
            } else {
                Vec::new()
            }
        }
        Tok::GreedyDigits { max } => {
            let mut end = pos;
            while end < subject.len() && end - pos < *max && is_digit(subject[end]) {
                end += 1;
            }
            (pos..=end).rev().map(|e| (pos, e)).collect()
        }
        Tok::Month => {
            // `(0[1-9]|1[0-2])`
            let ok = if pos + 2 <= subject.len() {
                (subject[pos] == '0' && ('1'..='9').contains(&subject[pos + 1]))
                    || (subject[pos] == '1' && ('0'..='2').contains(&subject[pos + 1]))
            } else {
                false
            };
            if ok {
                vec![(pos, pos + 2)]
            } else {
                Vec::new()
            }
        }
        Tok::Year { century_optional } => {
            // `((?<=\D)|(?<=^))`: the position must follow a non-digit or be
            // the start of the string
            let preceded_ok = pos == 0 || !is_digit(subject[pos - 1]);
            let mut spans = Vec::new();
            if !preceded_ok {
                return spans;
            }
            let century = |start: usize, end: usize| -> bool {
                let text: String = subject[start..end].iter().collect();
                text == "19" || text == "20" || text == "21"
            };
            if *century_optional {
                // `((19|20|21)?\d{2})`: the century present first, then bare
                if pos + 4 <= subject.len()
                    && is_digit(subject[pos])
                    && is_digit(subject[pos + 1])
                    && is_digit(subject[pos + 2])
                    && is_digit(subject[pos + 3])
                    && century(pos, pos + 2)
                {
                    spans.push((pos, pos + 4));
                }
                if pos + 2 <= subject.len() && is_digit(subject[pos]) && is_digit(subject[pos + 1]) {
                    spans.push((pos, pos + 2));
                }
            } else {
                // `((19|20|21)\d{2}|(\d{2}(?=\D)))`: four digits with the
                // century first, then two digits followed by a non-digit
                if pos + 4 <= subject.len()
                    && is_digit(subject[pos])
                    && is_digit(subject[pos + 1])
                    && is_digit(subject[pos + 2])
                    && is_digit(subject[pos + 3])
                    && century(pos, pos + 2)
                {
                    spans.push((pos, pos + 4));
                }
                if pos + 2 <= subject.len()
                    && is_digit(subject[pos])
                    && is_digit(subject[pos + 1])
                    && (pos + 2 == subject.len() || !is_digit(subject[pos + 2]))
                {
                    spans.push((pos, pos + 2));
                }
            }
            spans
        }
    }
}

/// The slot of a group name inside the flat `groups` vector (the position of
/// the name in the pattern's group list).
fn group_slot(names: &'static [&'static str], name: &str) -> usize {
    names.iter().position(|candidate| *candidate == name).expect("every group name is declared")
}

/// The backtracking matcher: assign each token a span in order; the first
/// full assignment reaching the end of the subject wins (Python `re.match`,
/// anchored at the start, `$` at the end).
fn match_tokens(
    subject: &[char],
    toks: &[(Option<&'static str>, Tok)],
    names: &'static [&'static str],
    ti: usize,
    pos: usize,
    groups: &mut Vec<Option<Span>>,
) -> bool {
    if ti == toks.len() {
        return pos == subject.len();
    }
    let (name, token) = &toks[ti];
    for (start, end) in candidates(token, subject, pos) {
        let index = name.map(|name| group_slot(names, name));
        let previous = index.and_then(|index| groups[index]);
        if let Some(index) = index {
            groups[index] = Some((start, end));
        }
        if match_tokens(subject, toks, names, ti + 1, end, groups) {
            return true;
        }
        if let Some(index) = index {
            groups[index] = previous;
        }
    }
    false
}

/// The group dict of a match: every declared name mapped to its text, `None`
/// when the group did not participate (the absent optional `year_range`
/// block).
#[derive(Clone, Debug)]
pub struct GroupDict {
    names: &'static [&'static str],
    values: Vec<Option<String>>,
}

impl GroupDict {
    /// `groupdict()[name]`: the matched text or `None` (a group that did not
    /// participate).
    pub fn get(&self, name: &str) -> Option<&str> {
        let index = self.names.iter().position(|candidate| *candidate == name)?;
        self.values.get(index).and_then(|value| value.as_deref())
    }
}

/// `re.match(regex, name)` for one of the five patterns: the group dict of
/// the leftmost match, or `None`.
pub fn match_pattern(pattern: SequencePattern, subject: &str) -> Option<GroupDict> {
    let chars: Vec<char> = subject.chars().collect();
    let names = pattern.group_names();
    let fill = |groups: Vec<Option<Span>>| -> GroupDict {
        let values = groups
            .into_iter()
            .map(|span| span.map(|(start, end)| chars[start..end].iter().collect::<String>()))
            .collect();
        GroupDict { names, values }
    };
    match pattern {
        SequencePattern::YearRange => {
            // `^(?:block)?{seq}{suffix}$` — the greedy `?` tries the block first
            let mut with_block = SequencePattern::year_range_block();
            with_block.extend(pattern.tokens());
            let without_block = pattern.tokens();
            for tokens in [&with_block, &without_block] {
                let mut groups: Vec<Option<Span>> = vec![None; names.len()];
                if match_tokens(&chars, tokens, names, 0, 0, &mut groups) {
                    return Some(fill(groups));
                }
            }
            None
        }
        pattern => {
            let tokens = pattern.tokens();
            let mut groups: Vec<Option<Span>> = vec![None; names.len()];
            if match_tokens(&chars, &tokens, names, 0, 0, &mut groups) {
                Some(fill(groups))
            } else {
                None
            }
        }
    }
}

/// The `(prefix, seq)` split of `_compute_split_sequence` (sequence_mixin.py:184):
/// the fixed pattern with `?P<seq>` stripped makes the seq group the only
/// capturing one; `sequence_prefix = sequence[:matching.start(1)]` and
/// `sequence_number = int(matching.group(1) or 0)`.
pub fn split_sequence(subject: &str) -> Option<(String, String)> {
    let chars: Vec<char> = subject.chars().collect();
    let pattern = SequencePattern::Fixed;
    let tokens = pattern.tokens();
    let names = pattern.group_names();
    let mut groups: Vec<Option<Span>> = vec![None; names.len()];
    if !match_tokens(&chars, &tokens, names, 0, 0, &mut groups) {
        // the fixed pattern matches every string (the seq run may be empty)
        return None;
    }
    let seq_slot = group_slot(names, "seq");
    let (seq_start, _seq_end) = groups[seq_slot].unwrap_or((chars.len(), chars.len()));
    let seq = groups[seq_slot]
        .map(|(start, end)| chars[start..end].iter().collect::<String>())
        .unwrap_or_default();
    let prefix = chars[..seq_start].iter().collect::<String>();
    Some((prefix, seq))
}

/// `_make_regex_non_capturing(regex)` (sequence_mixin.py:230): replace the
/// named capturing groups by non-capturing ones
/// (`re.sub(r"\?P<\w+>", "?:", regex)`).
pub fn make_regex_non_capturing(regex: &str) -> String {
    let mut out = String::with_capacity(regex.len());
    let bytes = regex.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'?' && i + 2 < bytes.len() && bytes[i + 1] == b'P' && bytes[i + 2] == b'<' {
            if let Some(close) = regex[i + 3..].find('>') {
                out.push_str("?:");
                i += 3 + close + 1;
                continue;
            }
        }
        let ch = regex[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `_truncate_year_to_length(year, length)` (sequence_mixin.py:136):
/// `year % (10 ** length)`.
pub fn truncate_year_to_length(year: i64, length: usize) -> i64 {
    year % 10_i64.pow(length as u32)
}

/// `_year_match(format_value, year)` (sequence_mixin.py:133): the truncated
/// year equals the format value (`format_value` is the int of the format
/// values, `year` the year of the date range).
pub fn year_match(format_value: i64, year: i64) -> bool {
    format_value == truncate_year_to_length(year, format_value.abs().to_string().len())
}

/// `_validate_fiscalyear_difference(start_year, end_year)`
/// (sequence_mixin.py:227): `int(start_year) + 1` truncated to the length of
/// `end_year` equals `int(end_year)`.
pub fn validate_fiscalyear_difference(start_year: &str, end_year: &str) -> Option<bool> {
    let start = start_year.trim().parse::<i64>().ok()?;
    let end = end_year.trim().parse::<i64>().ok()?;
    Some(truncate_year_to_length(start + 1, end_year.len()) == end)
}

/// `_deduce_sequence_number_reset(name)` (sequence_mixin.py:194): detect if
/// the used sequence resets yearly (`year`), over a fiscal year range
/// (`year_range`), monthly (`month`), over a fiscal year range by month
/// (`year_range_month`) or never (`never`). Returns the reset value, the
/// pattern that matched and its group dict.
pub fn deduce_sequence_number_reset(name: &str) -> OdooResult<(&'static str, SequencePattern, GroupDict)> {
    for (pattern, ret_val, requirements) in DEDUCE_ORDER {
        let Some(groupdict) = match_pattern(pattern, name) else {
            continue;
        };
        let year = groupdict.get("year");
        let year_end = groupdict.get("year_end");
        if year.map(|y| !y.is_empty()).unwrap_or(false)
            && year_end.map(|y| !y.is_empty()).unwrap_or(false)
            && (year.unwrap().len() < year_end.unwrap().len()
                || validate_fiscalyear_difference(year.unwrap(), year_end.unwrap()) != Some(true))
        {
            // year and year_end are not compatible for a range (the
            // difference does not correspond to the fiscal year)
            continue;
        }
        if requirements.iter().all(|req| groupdict.get(req).is_some()) {
            return Ok((ret_val, pattern, groupdict));
        }
    }
    Err(OdooError::validation(
        "The sequence regex should at least contain the seq grouping keys. For instance:\n\
         ^(?P<prefix1>.*?)(?P<seq>\\d*)(?P<suffix>\\D*?)$",
    ))
}

/// `(format_string, format_values)` — the return shape of
/// `_get_sequence_format_param` and `_get_next_sequence_format`: the values
/// are the Python `format_values` dict (the seq/year/month/year_end entries
/// are ints, the prefix/suffix entries strings).
pub type FormatParam = (String, Object);

/// `_get_sequence_format_param(previous)` (sequence_mixin.py:314): the Python
/// format string and the values formatting it back to `previous`
/// (`format.format(**format_values) == previous`).
pub fn get_sequence_format_param(previous: &str) -> OdooResult<FormatParam> {
    let (reset, _pattern, _groupdict) = deduce_sequence_number_reset(previous)?;
    let pattern = match reset {
        "year" => SequencePattern::Yearly,
        "year_range" => SequencePattern::YearRange,
        "month" => SequencePattern::Monthly,
        "year_range_month" => SequencePattern::YearRangeMonthly,
        _ => SequencePattern::Fixed,
    };
    let groupdict = match_pattern(pattern, previous)
        .ok_or_else(|| OdooError::internal(format!("sequence {previous:?} does not match its {reset:?} pattern")))?;

    let mut format_values = Object::new();
    for name in pattern.group_names() {
        let value = groupdict.get(name).map(Value::from).unwrap_or(Value::Null);
        format_values.insert((*name).to_string(), value);
    }
    let seq = groupdict.get("seq").unwrap_or_default();
    format_values.insert("seq_length".to_string(), Value::Int(seq.len() as i64));
    format_values.insert("year_length".to_string(), Value::Int(groupdict.get("year").map_or(0, str::len) as i64));
    format_values
        .insert("year_end_length".to_string(), Value::Int(groupdict.get("year_end").map_or(0, str::len) as i64));
    if seq.is_empty() {
        // if we don't have a seq, consider we only have a prefix and not a
        // suffix (`'prefix1' in format_values and 'suffix' in format_values`
        // always holds: the groupdict carries every name of the pattern)
        let suffix = groupdict.get("suffix").unwrap_or_default().to_string();
        format_values.insert("prefix1".to_string(), Value::from(suffix));
        format_values.insert("suffix".to_string(), v!(""));
    }
    for field in ["seq", "year", "month", "year_end"] {
        let value = format_values.get(field).cloned().unwrap_or(Value::Null);
        format_values.insert(field.to_string(), Value::Int(value.to_i64().unwrap_or(0)));
    }

    // `placeholders = re.findall(r'\b(prefix\d|seq|suffix\d?|year|year_end|month)\b', regex)`
    let placeholders = placeholders_of(pattern);
    let format = placeholders
        .iter()
        .map(|s| match *s {
            "seq" => "{seq:0{seq_length}d}".to_string(),
            "month" => "{month:02d}".to_string(),
            "year" => "{year:0{year_length}d}".to_string(),
            "year_end" => "{year_end:0{year_end_length}d}".to_string(),
            other => format!("{{{other}}}"),
        })
        .collect::<String>();
    Ok((format, format_values))
}

/// The placeholders `re.findall` finds in each pattern's regex text, in order.
fn placeholders_of(pattern: SequencePattern) -> &'static [&'static str] {
    match pattern {
        SequencePattern::YearRangeMonthly => {
            &["prefix1", "year", "prefix2", "year_end", "prefix3", "month", "prefix4", "seq", "suffix"]
        }
        SequencePattern::YearRange => &["prefix1", "year", "prefix2", "year_end", "prefix3", "seq", "suffix"],
        SequencePattern::Monthly => &["prefix1", "year", "prefix2", "month", "prefix3", "seq", "suffix"],
        SequencePattern::Yearly => &["prefix1", "year", "prefix2", "seq", "suffix"],
        SequencePattern::Fixed => &["prefix1", "seq", "suffix"],
    }
}

/// `format_string.format(**format_values, seq=seq)` for the format strings
/// `_get_sequence_format_param` builds: plain `{name}` placeholders and the
/// zero-padded integer specs `{seq:0{seq_length}d}`, `{month:02d}`,
/// `{year:0{year_length}d}`, `{year_end:0{year_end_length}d}`.
pub fn format_sequence(format_string: &str, format_values: &Object, seq: Value) -> OdooResult<String> {
    let mut values = format_values.clone();
    values.insert("seq".to_string(), seq);
    let mut out = String::with_capacity(format_string.len());
    let mut chars = format_string.chars().peekable();
    while let Some(current) = chars.next() {
        if current != '{' {
            out.push(current);
            continue;
        }
        // the placeholder up to its closing `}`, counting the nested braces
        // of specs like `{seq:0{seq_length}d}`
        let mut placeholder = String::new();
        let mut depth = 1usize;
        for c in chars.by_ref() {
            if c == '{' {
                depth += 1;
            } else if c == '}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            placeholder.push(c);
        }
        let (name, spec) = match placeholder.split_once(':') {
            Some((name, spec)) => (name.to_string(), Some(spec.to_string())),
            None => (placeholder, None),
        };
        let value = values.get(&name).cloned().unwrap_or(Value::Null);
        let Some(spec) = spec else {
            out.push_str(&value.to_string());
            continue;
        };
        // resolve the nested `{length}` of specs like `0{seq_length}d`
        let mut spec_resolved = String::new();
        let mut spec_chars = spec.chars().peekable();
        while let Some(c) = spec_chars.next() {
            if c == '{' {
                let mut nested = String::new();
                for c in spec_chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                    nested.push(c);
                }
                let nested_value = values.get(&nested).cloned().unwrap_or(Value::Null);
                spec_resolved.push_str(&nested_value.to_string());
            } else {
                spec_resolved.push(c);
            }
        }
        // the specs generated by `_get_sequence_format_param` are zero-padded
        // integers: `0<len>d`
        let digits = spec_resolved.trim_end_matches('d');
        let Some(length) = digits.strip_prefix('0').and_then(|rest| rest.parse::<usize>().ok()) else {
            return Err(OdooError::internal(format!(
                "unsupported format spec {spec:?} in a sequence format string"
            )));
        };
        let as_int = value.to_i64().unwrap_or(0);
        out.push_str(&format!("{:0width$}", as_int, width = length));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Tests — the expectations were produced by running the Python regexes of
// sequence_mixin.py itself (see the status file).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn groupdict_str(pattern: SequencePattern, subject: &str) -> Vec<(&'static str, Option<String>)> {
        let dict = match_pattern(pattern, subject).unwrap();
        pattern.group_names().iter().map(|name| (*name, dict.get(name).map(str::to_string))).collect()
    }

    #[test]
    fn test_make_regex_non_capturing_is_the_python_sub() {
        // the docstring example (sequence_mixin.py:236)
        let converted = make_regex_non_capturing(r"^(?P<prefix1>.*?)(?P<seq>\d{0,9})(?P<suffix>\D*?)$");
        assert_eq!(converted, r"^(?:.*?)(?:\d{0,9})(?:\D*?)$");
        // the split expression: `?P<seq>` stripped first keeps the group
        let split = make_regex_non_capturing(r"^(?P<prefix1>.*?)(\d{0,9})(?P<suffix>\D*?)$");
        assert_eq!(split, r"^(?:.*?)(\d{0,9})(?:\D*?)$");
    }

    #[test]
    fn test_truncate_year_and_year_match() {
        // _truncate_year_to_length: `year % 10 ** length`
        assert_eq!(truncate_year_to_length(2025, 4), 2025);
        assert_eq!(truncate_year_to_length(2025, 2), 25);
        assert_eq!(truncate_year_to_length(2025, 1), 5);
        assert_eq!(truncate_year_to_length(2016, 2), 16);
        // _year_match: `format_value == truncate(year, len(str(format_value)))`
        assert!(year_match(2025, 2025));
        assert!(year_match(25, 2025));
        assert!(!year_match(24, 2025));
        assert!(year_match(16, 2016));
    }

    #[test]
    fn test_validate_fiscalyear_difference() {
        assert_eq!(validate_fiscalyear_difference("2015", "2016"), Some(true));
        assert_eq!(validate_fiscalyear_difference("15", "16"), Some(true));
        assert_eq!(validate_fiscalyear_difference("99", "00"), Some(true)); // 100 -> 00
        assert_eq!(validate_fiscalyear_difference("2015", "2018"), Some(false));
        assert_eq!(validate_fiscalyear_difference("20", "21"), Some(true));
    }

    #[test]
    fn test_split_sequence_is_the_fixed_regex_with_only_seq_capturing() {
        // re.match of `^(?:.*?)(\d{0,9})(?:\D*?)$`, expectations from Python
        assert_eq!(split_sequence("INV/2025/00001"), Some(("INV/2025/".to_string(), "00001".to_string())));
        assert_eq!(
            split_sequence("MISC/15-16/02/0001"),
            Some(("MISC/15-16/02/".to_string(), "0001".to_string())),
        );
        assert_eq!(split_sequence("12ab34"), Some(("12ab".to_string(), "34".to_string())));
        assert_eq!(split_sequence("abc"), Some(("".to_string(), "".to_string())));
        assert_eq!(split_sequence("/"), Some(("".to_string(), "".to_string())));
        assert_eq!(
            split_sequence("JRNL/2016/00001suffix"),
            Some(("JRNL/2016/".to_string(), "00001".to_string())),
        );
        // `int(matching.group(1) or 0)` of the compute
        let (_prefix, seq) = split_sequence("/").unwrap();
        assert_eq!(seq.parse::<i64>().unwrap_or(0), 0);
    }

    #[test]
    fn test_fixed_pattern_groupdict() {
        // pinned against Python's re
        let dict = groupdict_str(SequencePattern::Fixed, "JRNL/2016/00001suffix");
        assert_eq!(
            dict,
            vec![
                ("prefix1", Some("JRNL/2016/".to_string())),
                ("seq", Some("00001".to_string())),
                ("suffix", Some("suffix".to_string())),
            ]
        );
        let dict = groupdict_str(SequencePattern::Fixed, "/");
        assert_eq!(dict[0].1.as_deref(), Some(""));
        assert_eq!(dict[1].1.as_deref(), Some(""));
        assert_eq!(dict[2].1.as_deref(), Some("/"));
        let dict = groupdict_str(SequencePattern::Fixed, "INV/2025/");
        assert_eq!(dict[0].1.as_deref(), Some("INV/"));
        assert_eq!(dict[1].1.as_deref(), Some("2025"));
        assert_eq!(dict[2].1.as_deref(), Some("/"));
    }

    #[test]
    fn test_yearly_pattern_groupdict() {
        let dict = groupdict_str(SequencePattern::Yearly, "INV/2025/00001");
        assert_eq!(dict[0].1.as_deref(), Some("INV/"));
        assert_eq!(dict[1].1.as_deref(), Some("2025"));
        assert_eq!(dict[2].1.as_deref(), Some("/"));
        assert_eq!(dict[3].1.as_deref(), Some("00001"));
        assert_eq!(dict[4].1.as_deref(), Some(""));
        // a four-digit year after an empty prefix
        let dict = groupdict_str(SequencePattern::Yearly, "2016-0910");
        assert_eq!(dict[0].1.as_deref(), Some(""));
        assert_eq!(dict[1].1.as_deref(), Some("2016"));
        assert_eq!(dict[2].1.as_deref(), Some("-"));
        assert_eq!(dict[3].1.as_deref(), Some("0910"));
        // the year the range check rejected, taken by its second half
        let dict = groupdict_str(SequencePattern::Yearly, "JRNL/2015-2099/00001");
        assert_eq!(dict[0].1.as_deref(), Some("JRNL/2015-"));
        assert_eq!(dict[1].1.as_deref(), Some("2099"));
    }

    #[test]
    fn test_monthly_pattern_groupdict() {
        // from test_journal_sequence_format
        let dict = groupdict_str(SequencePattern::Monthly, "201603-10");
        assert_eq!(dict[0].1.as_deref(), Some(""));
        assert_eq!(dict[1].1.as_deref(), Some("2016"));
        assert_eq!(dict[2].1.as_deref(), Some(""));
        assert_eq!(dict[3].1.as_deref(), Some("03"));
        assert_eq!(dict[4].1.as_deref(), Some("-"));
        assert_eq!(dict[5].1.as_deref(), Some("10"));
        let dict = groupdict_str(SequencePattern::Monthly, "16-03-10");
        assert_eq!(dict[0].1.as_deref(), Some(""));
        assert_eq!(dict[1].1.as_deref(), Some("16"));
        assert_eq!(dict[2].1.as_deref(), Some("-"));
        assert_eq!(dict[3].1.as_deref(), Some("03"));
        assert_eq!(dict[4].1.as_deref(), Some("-"));
        assert_eq!(dict[5].1.as_deref(), Some("10"));
        let dict = groupdict_str(SequencePattern::Monthly, "TOTO/2021/01/0001");
        assert_eq!(dict[0].1.as_deref(), Some("TOTO/"));
        assert_eq!(dict[1].1.as_deref(), Some("2021"));
        assert_eq!(dict[2].1.as_deref(), Some("/"));
        assert_eq!(dict[3].1.as_deref(), Some("01"));
        assert_eq!(dict[4].1.as_deref(), Some("/"));
        assert_eq!(dict[5].1.as_deref(), Some("0001"));
    }

    #[test]
    fn test_year_range_pattern_groupdict() {
        let dict = groupdict_str(SequencePattern::YearRange, "JRNL/2015-2016/00001");
        assert_eq!(dict[0].1.as_deref(), Some("JRNL/"));
        assert_eq!(dict[1].1.as_deref(), Some("2015"));
        assert_eq!(dict[2].1.as_deref(), Some("-"));
        assert_eq!(dict[3].1.as_deref(), Some("2016"));
        assert_eq!(dict[4].1.as_deref(), Some("/"));
        assert_eq!(dict[5].1.as_deref(), Some("00001"));
        assert_eq!(dict[6].1.as_deref(), Some(""));
        // the optional block may be absent (the groups read None)
        let dict = match_pattern(SequencePattern::YearRange, "1234567").unwrap();
        assert_eq!(dict.get("year"), None);
        assert_eq!(dict.get("seq"), Some("1234567"));
    }

    #[test]
    fn test_year_range_monthly_pattern_groupdict() {
        let dict = groupdict_str(SequencePattern::YearRangeMonthly, "MISC/15-16/02/0001");
        assert_eq!(dict[0].1.as_deref(), Some("MISC/"));
        assert_eq!(dict[1].1.as_deref(), Some("15"));
        assert_eq!(dict[2].1.as_deref(), Some("-"));
        assert_eq!(dict[3].1.as_deref(), Some("16"));
        assert_eq!(dict[4].1.as_deref(), Some("/"));
        assert_eq!(dict[5].1.as_deref(), Some("02"));
        assert_eq!(dict[6].1.as_deref(), Some("/"));
        assert_eq!(dict[7].1.as_deref(), Some("0001"));
        assert_eq!(dict[8].1.as_deref(), Some(""));
    }

    #[test]
    fn test_deduce_sequence_number_reset_matches_the_python_table() {
        // the cases of test_journal_sequence_format and the fixture names,
        // verified against the Python regexes
        let cases: &[(&str, &str)] = &[
            ("JRNL/2016/00001", "year"),
            ("JRNL/2015-2016/00001", "year_range"),
            ("JRNL/2015-16/00001", "year_range"),
            ("JRNL/15-16/00001", "year_range"),
            ("1234567", "never"),
            ("20190910", "never"),
            ("2016-0910", "year"),
            ("201603-10", "month"),
            ("16-03-10", "month"),
            ("2016-10", "year"),
            ("045-001-000002", "never"),
            ("JRNL/2016/00001suffix", "year"),
            ("INV/2025/00001", "year"),
            ("MISC/15-16/02/0001", "year_range_month"),
            ("INV/2017/02/00001", "month"),
            ("XMISC/2015-2016/00001", "year_range"),
            ("TOTO/2021/01/0001", "month"),
            ("TURLUTUTU/21/02/001", "month"),
            ("NEW/000001", "never"),
            ("NEW/000001A", "never"),
            ("/", "never"),
            ("BILL/15-16/01/0001", "year_range_month"),
            ("MISC/2016-2017/00001", "year_range"),
            ("AJ/15-16/01/0001", "year_range_month"),
            ("abc", "never"),
            ("", "never"),
        ];
        for (name, expected) in cases {
            let (reset, _pattern, _dict) = deduce_sequence_number_reset(name).unwrap();
            assert_eq!(reset, *expected, "{name:?}");
        }
        // an incompatible year range is skipped by the year_range check; the
        // yearly regex then matches the second half of the range
        let (reset, _pattern, dict) = deduce_sequence_number_reset("JRNL/2015-2099/00001").unwrap();
        assert_eq!(reset, "year");
        assert_eq!(dict.get("year"), Some("2099"));
    }

    #[test]
    fn test_get_sequence_format_param_shapes() {
        // (name, reset, format, values) — pinned against the Python run
        let cases: Vec<(&str, &str, &str, Object)> = vec![
            (
                "JRNL/2016/00001",
                "year",
                "{prefix1}{year:0{year_length}d}{prefix2}{seq:0{seq_length}d}{suffix}",
                vals! {"prefix1": "JRNL/", "year": 2016, "prefix2": "/", "seq": 1, "suffix": "", "seq_length": 5, "year_length": 4, "year_end_length": 0, "month": 0, "year_end": 0},
            ),
            (
                "JRNL/2015-2016/00001",
                "year_range",
                "{prefix1}{year:0{year_length}d}{prefix2}{year_end:0{year_end_length}d}{prefix3}{seq:0{seq_length}d}{suffix}",
                vals! {"prefix1": "JRNL/", "year": 2015, "prefix2": "-", "year_end": 2016, "prefix3": "/", "seq": 1, "suffix": "", "seq_length": 5, "year_length": 4, "year_end_length": 4, "month": 0},
            ),
            (
                "JRNL/15-16/00001",
                "year_range",
                "{prefix1}{year:0{year_length}d}{prefix2}{year_end:0{year_end_length}d}{prefix3}{seq:0{seq_length}d}{suffix}",
                vals! {"prefix1": "JRNL/", "year": 15, "prefix2": "-", "year_end": 16, "prefix3": "/", "seq": 1, "suffix": "", "seq_length": 5, "year_length": 2, "year_end_length": 2, "month": 0},
            ),
            (
                "1234567",
                "never",
                "{prefix1}{seq:0{seq_length}d}{suffix}",
                vals! {"prefix1": "", "seq": 1234567, "suffix": "", "seq_length": 7, "year_length": 0, "year_end_length": 0, "year": 0, "month": 0, "year_end": 0},
            ),
            (
                "201603-10",
                "month",
                "{prefix1}{year:0{year_length}d}{prefix2}{month:02d}{prefix3}{seq:0{seq_length}d}{suffix}",
                vals! {"prefix1": "", "year": 2016, "prefix2": "", "month": 3, "prefix3": "-", "seq": 10, "suffix": "", "seq_length": 2, "year_length": 4, "year_end_length": 0, "year_end": 0},
            ),
            (
                "045-001-000002",
                "never",
                "{prefix1}{seq:0{seq_length}d}{suffix}",
                vals! {"prefix1": "045-001-", "seq": 2, "suffix": "", "seq_length": 6, "year_length": 0, "year_end_length": 0, "year": 0, "month": 0, "year_end": 0},
            ),
            (
                "/",
                "never",
                "{prefix1}{seq:0{seq_length}d}{suffix}",
                vals! {"prefix1": "/", "seq": 0, "suffix": "", "seq_length": 0, "year_length": 0, "year_end_length": 0, "year": 0, "month": 0, "year_end": 0},
            ),
        ];
        for (name, reset, format, values) in cases {
            let (got_reset, _pattern, _dict) = deduce_sequence_number_reset(name).unwrap();
            assert_eq!(got_reset, reset, "{name:?}");
            let (got_format, got_values) = get_sequence_format_param(name).unwrap();
            assert_eq!(got_format, format, "{name:?}");
            for (key, value) in &values {
                assert_eq!(got_values.get(key), Some(value), "{name:?} key {key:?}");
            }
            // `format.format(**format_values)` rebuilds the sequence (the
            // prefix1/suffix swap of a zero-length seq breaks it, as in Python)
            if got_values.get("seq_length").and_then(Value::as_i64) != Some(0) {
                let rebuilt =
                    format_sequence(&got_format, &got_values, got_values.get("seq").cloned().unwrap()).unwrap();
                assert_eq!(rebuilt, name, "{name:?}");
            }
        }
    }

    #[test]
    fn test_format_sequence_pads_and_interpolates() {
        // `{seq:0{seq_length}d}` zero-pads to the original length
        let values = vals! {"prefix1": "INV/", "year": 2016, "prefix2": "/", "suffix": "", "seq_length": 5, "year_length": 4};
        let format = "{prefix1}{year:0{year_length}d}{prefix2}{seq:0{seq_length}d}{suffix}";
        assert_eq!(format_sequence(format, &values, v!(1)).unwrap(), "INV/2016/00001");
        assert_eq!(format_sequence(format, &values, v!(123456)).unwrap(), "INV/2016/123456");
        // the month is zero-padded to two digits
        let values = vals! {"prefix1": "", "year": 2016, "prefix2": "", "prefix3": "-", "suffix": "", "seq_length": 2, "year_length": 4};
        let format = "{prefix1}{year:0{year_length}d}{prefix2}{month:02d}{prefix3}{seq:0{seq_length}d}{suffix}";
        assert_eq!(format_sequence(format, &values, v!(0)).unwrap(), "201600-00");
        // an unknown spec is an internal error, like a KeyError in Python
        let err = format_sequence("{seq:05.1f}", &vals! {}, v!(1)).unwrap_err();
        assert!(err.to_string().contains("unsupported format spec"), "{err}");
    }

    #[test]
    fn test_seq_length_zero_uses_the_suffix_as_prefix() {
        // `if not format_values.get('seq') ...: prefix1 = suffix; suffix = ''`
        // — for '/' the fixed regex matches prefix1='', suffix='/'
        let (format, values) = get_sequence_format_param("/").unwrap();
        assert_eq!(format, "{prefix1}{seq:0{seq_length}d}{suffix}");
        assert_eq!(values.get("prefix1").and_then(Value::as_str), Some("/"));
        assert_eq!(values.get("suffix").and_then(Value::as_str), Some(""));
        assert_eq!(values.get("seq"), Some(&v!(0)));
        // formatting seq=1 appends to the prefix: the first sequence of the
        // format ('/' followed by the number, like Python's
        // `'/'.format(...)` shapes on the no-sequence placeholder)
        let next = format_sequence(&format, &values, v!(1)).unwrap();
        assert_eq!(next, "/1");
    }
}
