//! PO-file engine for `odoo/tools/translate.py` (the Python module reads and
//! writes `.po` files through the third-party `polib` library — `polib.pofile`,
//! `POFile.__str__` — which has no Rust equivalent in the dependency list).
//!
//! This module implements the subset of PO syntax Odoo actually reads and
//! writes, following polib 1.2.0 exactly (its state-machine parser, its line
//! wrapping through `textwrap`, and its escaping): `msgctxt`/`msgid`/
//! `msgid_plural`/`msgstr`/`msgstr[n]`, continuation lines,
//! `#`/`#.`/`#:`/`#,`/`#|` comment lines, `#~` obsolete entries, the metadata
//! header entry and the wrapped output format. Anything the parser cannot make
//! sense of is an error, like polib's `IOError: Syntax error in po file`.
//!
//! It sits in `odoo-tools` (below the ORM) so every consumer can use it: the
//! PO reader/writer of `translate.py` itself (the `po` submodule of
//! `odoo-modules::translate_io`, which re-exports it), the web client
//! translations (`web/controllers/utils.py::_local_web_translations`, Python
//! reads those with `babel.messages.pofile.read_po`) and the translation
//! importers of the addons.
//!
//! Exports the data model ([`PoEntry`], [`PoFile`]), the parser
//! ([`PoFile::parse`]), the printer ([`PoFile::to_po_string`]) and polib's
//! `escape`/`unescape`.

use std::collections::BTreeSet;

use indexmap::IndexMap;

use odoo::prelude::*;

// ---------------------------------------------------------------------------
// escaping (polib.escape / polib.unescape)
// ---------------------------------------------------------------------------

/// `polib.escape`: escape the characters `\\`, `\t`, `\n`, `\r`, `\v`, `\b`,
/// `\f` and `"` of the given string.
pub fn escape(st: &str) -> String {
    let mut out = String::with_capacity(st.len());
    for c in st.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\x0b' => out.push_str("\\v"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out
}

/// `polib.unescape`: unescape the characters `\\\\`, `\\t`, `\\n`, `\\r`,
/// `\\v`, `\\b`, `\\f` and `\\"`; any other escaped character is left as is
/// (the backslash is kept), like polib's `unescape` regex.
pub fn unescape(st: &str) -> String {
    let mut out = String::with_capacity(st.len());
    let mut chars = st.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('v') => out.push('\x0b'),
            Some('b') => out.push('\x08'),
            Some('f') => out.push('\x0c'),
            Some('"') => out.push('"'),
            // not matched by polib's regex: keep both characters
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// `token[1:-1]`: drop the surrounding quotes, whatever their width.
fn strip_outer_quotes(token: &str) -> &str {
    let count = token.chars().count();
    if count < 2 {
        return "";
    }
    let end = token.char_indices().nth(count - 1).map(|(i, _)| i).unwrap_or(token.len());
    &token[1..end]
}

// ---------------------------------------------------------------------------
// textwrap (the parts of the `textwrap` module polib relies on)
// ---------------------------------------------------------------------------

/// A port of `textwrap.TextWrapper` as polib uses it: defaults with
/// configurable `width`, `initial_indent`, `subsequent_indent`,
/// `drop_whitespace` and `break_long_words` (`fix_sentence_endings` and
/// `max_lines` are never set by polib; `expand_tabs`/`replace_whitespace`
/// reduce to replacing whitespace by spaces, which the already-escaped PO
/// strings never contain).
///
/// This mirrors `TextWrapper._split` (with `break_on_hyphens=True`) and
/// `_wrap_chunks` of the Python standard library, so the wrapped output is
/// byte-identical to what polib produces.
fn textwrap_wrap(
    text: &str,
    width: usize,
    initial_indent: &str,
    subsequent_indent: &str,
    drop_whitespace: bool,
    break_long_words: bool,
) -> Vec<String> {
    let chunks = split_chunks(text);
    wrap_chunks(
        chunks,
        width as isize,
        initial_indent,
        subsequent_indent,
        drop_whitespace,
        break_long_words,
    )
}

/// `textwrap.wordsep_re` split (`break_on_hyphens=True`): chunks are
/// whitespace runs, em-dashes between words, and words possibly cut after a
/// hyphen.
fn split_chunks(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut chunks: Vec<String> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < len {
        if chars[i] == ' ' {
            // whitespace run (replace_whitespace reduced every \s to ' ')
            while i < len && chars[i] == ' ' {
                i += 1;
            }
            chunks.push(chars[start..i].iter().collect());
            start = i;
            continue;
        }
        // a non-whitespace chunk: scan forward, testing the three end
        // conditions at each position (the lazy `[^ ]+?` of wordsep_re)
        i += 1;
        loop {
            if i >= len {
                // end of word: `(?=\s|\Z)` with \Z at the end of the text
                chunks.push(chars[start..i].iter().collect());
                break;
            }
            let c = chars[i];
            // hyphenated word: `-(?:(?<=lt{2}-)|(?<=lt-lt-))(?=lt -? lt)`
            if c == '-' && hyphenated_break(&chars, i) {
                i += 1; // the hyphen belongs to the chunk
                chunks.push(chars[start..i].iter().collect());
                break;
            }
            // em-dash: `(?<=%(wp)s)(?=-{2,}\w)` — the chunk ends before the
            // dashes, which form their own chunk
            if c == '-'
                && i >= 1
                && i + 1 < len
                && chars[i + 1] == '-'
                && is_word_punct(chars[i - 1])
                && i + 2 < len
                && is_python_word(chars[i + 2])
            {
                chunks.push(chars[start..i].iter().collect());
                break;
            }
            // end of word: `(?=\s|\Z)`
            if c == ' ' {
                chunks.push(chars[start..i].iter().collect());
                break;
            }
            i += 1;
        }
        start = i;
    }
    chunks
}

/// The hyphenated-word break of `wordsep_re`, evaluated with the hyphen at
/// `chars[i]`: lookbehind `(?<=%(lt)s{2}-)` or `(?<=%(lt)s-%(lt)s-)`, then
/// lookahead `(?= %(lt)s -? %(lt)s)`.
fn hyphenated_break(chars: &[char], i: usize) -> bool {
    // lookbehind at i+1: `letter letter -` (the `-` being chars[i]) ...
    let two_letters_then_hyphen = i >= 2 && is_letter(chars[i - 1]) && is_letter(chars[i - 2]);
    // ... or `letter - letter -` before the hyphen
    let letter_hyphen_letter_hyphen = i >= 4
        && chars[i - 1] == '-'
        && is_letter(chars[i - 2])
        && chars[i - 3] == '-'
        && is_letter(chars[i - 4]);
    if !(two_letters_then_hyphen || letter_hyphen_letter_hyphen) {
        return false;
    }
    // lookahead at i+1: letter, optional hyphen, letter
    if i + 1 >= chars.len() || !is_letter(chars[i + 1]) {
        return false;
    }
    if i + 2 < chars.len() {
        if is_letter(chars[i + 2]) {
            return true;
        }
        return chars[i + 2] == '-' && i + 3 < chars.len() && is_letter(chars[i + 3]);
    }
    // only the first letter is there: `-? letter` cannot match
    false
}

/// Python `[^\d\W]` ("letter" of wordsep_re): a word character that is not a
/// digit.
fn is_letter(c: char) -> bool {
    is_python_word(c) && !c.is_numeric()
}

/// Python `\w` (unicode word characters).
fn is_python_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Python `[\w!"\'&.,?]` ("word_punct" of wordsep_re).
fn is_word_punct(c: char) -> bool {
    is_python_word(c) || matches!(c, '!' | '"' | '\'' | '&' | '.' | ',' | '?')
}

/// `TextWrapper._wrap_chunks` (with `max_lines=None`).
fn wrap_chunks(
    chunks: Vec<String>,
    width: isize,
    initial_indent: &str,
    subsequent_indent: &str,
    drop_whitespace: bool,
    break_long_words: bool,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    // chunks reversed, so items can be popped from the end of a Vec
    let mut chunks: Vec<String> = chunks.into_iter().rev().collect();
    let all_spaces = |s: &str| s.chars().all(|c| c == ' ');

    while !chunks.is_empty() {
        let mut cur_line: Vec<String> = Vec::new();
        let indent = if lines.is_empty() { initial_indent } else { subsequent_indent };
        let width = width - indent.chars().count() as isize;

        // first chunk on the line is whitespace: drop it (unless this is the
        // very beginning of the text)
        if drop_whitespace && !lines.is_empty() && chunks.last().is_some_and(|c| all_spaces(c)) {
            chunks.pop();
        }

        while let Some(chunk) = chunks.last() {
            let l = chunk.chars().count() as isize;
            if cur_len(&cur_line) + l <= width {
                cur_line.push(chunks.pop().unwrap());
            } else {
                break;
            }
        }

        // the line is full and the next chunk does not fit on any line
        if chunks.last().is_some_and(|c| c.chars().count() as isize > width) {
            if break_long_words {
                // polib never sets break_long_words=True; kept for
                // completeness: put as much of the chunk as fits
                let space_left = if width < 1 { 1 } else { width - cur_len(&cur_line) };
                if space_left > 0 {
                    let chunk = chunks.pop().unwrap();
                    let end = space_left as usize;
                    let head: String = chunk.chars().take(end).collect();
                    let tail: String = chunk.chars().skip(end).collect();
                    cur_line.push(head);
                    chunks.push(tail);
                }
            } else if cur_line.is_empty() {
                // preserve the long word intact when the line is empty
                cur_line.push(chunks.pop().unwrap());
            }
        }

        // the last chunk of the line is all whitespace: drop it
        if drop_whitespace && cur_line.last().is_some_and(|c| all_spaces(c)) {
            cur_line.pop();
        }

        if !cur_line.is_empty() {
            lines.push(format!("{indent}{}", cur_line.concat()));
        }
    }
    lines
}

/// `cur_len is just the length of all the chunks in cur_line`.
fn cur_len(cur_line: &[String]) -> isize {
    cur_line.iter().map(|chunk| chunk.chars().count() as isize).sum()
}

// ---------------------------------------------------------------------------
// PoEntry / PoFile (the polib data model)
// ---------------------------------------------------------------------------

/// `polib.POEntry`: one entry of a PO file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PoEntry {
    pub msgid: String,
    pub msgstr: String,
    pub msgid_plural: String,
    /// `msgstr_plural`, keyed by plural index.
    pub msgstr_plural: IndexMap<i64, String>,
    pub msgctxt: Option<String>,
    pub obsolete: bool,
    /// `POEntry.tcomment`: the translator comments (lines starting with `#`).
    pub tcomment: String,
    /// `POEntry.comment`: the generated comments (lines starting with `#.`,
    /// what babel calls the `auto_comments`).
    pub comment: String,
    /// `POEntry.occurrences`: `(file path, line number)` pairs; the line is
    /// the empty string when the reference carries none.
    pub occurrences: Vec<(String, String)>,
    pub flags: Vec<String>,
    pub previous_msgctxt: Option<String>,
    pub previous_msgid: Option<String>,
    pub previous_msgid_plural: Option<String>,
}

impl PoEntry {
    /// `POEntry.msgid_with_context`: the msgid, prefixed with the msgctxt and
    /// the `\x04` separator when there is a context.
    pub fn msgid_with_context(&self) -> String {
        match &self.msgctxt {
            Some(msgctxt) => format!("{msgctxt}\x04{}", self.msgid),
            None => self.msgid.clone(),
        }
    }

    /// `POEntry.fuzzy`.
    pub fn fuzzy(&self) -> bool {
        self.flags.iter().any(|f| f == "fuzzy")
    }

    /// `POEntry.merge(other)`: merge this entry with the given pot entry.
    fn merge(&mut self, other: &PoEntry) {
        self.msgid = other.msgid.clone();
        self.msgctxt = other.msgctxt.clone();
        self.occurrences = other.occurrences.clone();
        self.comment = other.comment.clone();
        let fuzzy = self.fuzzy();
        self.flags = other.flags.clone();
        if fuzzy {
            self.flags.push("fuzzy".to_string());
        }
        self.msgid_plural = other.msgid_plural.clone();
        self.obsolete = other.obsolete;
        self.previous_msgctxt = other.previous_msgctxt.clone();
        self.previous_msgid = other.previous_msgid.clone();
        self.previous_msgid_plural = other.previous_msgid_plural.clone();
        for (pos, value) in &other.msgstr_plural {
            // keep existing translation at pos if any
            self.msgstr_plural.entry(*pos).or_insert_with(|| value.clone());
        }
    }

    /// `POEntry.__unicode__(wrapwidth)`: the serialization of one entry
    /// (comments, occurrences, flags, fields); the entry text ends with a
    /// newline (polib appends an empty line to the entry's lines).
    pub fn unicode(&self, wrapwidth: usize) -> String {
        let delflag = if self.obsolete { "#~ " } else { "" };
        let mut ret: Vec<String> = Vec::new();
        // comments first, if any (with text wrapping as xgettext does)
        if !self.tcomment.is_empty() {
            for comment in self.tcomment.split('\n') {
                push_comment_line(&mut ret, comment, "# ", wrapwidth);
            }
        }
        if !self.obsolete && !self.comment.is_empty() {
            for comment in self.comment.split('\n') {
                push_comment_line(&mut ret, comment, "#. ", wrapwidth);
            }
        }

        // occurrences (with text wrapping as xgettext does)
        if !self.obsolete && !self.occurrences.is_empty() {
            let filelist: Vec<String> = self
                .occurrences
                .iter()
                .map(|(fpath, lineno)| {
                    if lineno.is_empty() {
                        fpath.clone()
                    } else {
                        format!("{fpath}:{lineno}")
                    }
                })
                .collect();
            let filestr = filelist.join(" ");
            if wrapwidth > 0 && filestr.chars().count() + 3 > wrapwidth {
                // textwrap splits words that contain hyphens, which is not
                // wanted for filenames: replace them with '*' for the wrap
                ret.extend(
                    textwrap_wrap(&filestr.replace('-', "*"), wrapwidth, "#: ", "#: ", true, false)
                        .into_iter()
                        .map(|line| line.replace('*', "-")),
                );
            } else {
                ret.push(format!("#: {filestr}"));
            }
        }

        // flags
        if !self.flags.is_empty() {
            ret.push(format!("#, {}", self.flags.join(", ")));
        }

        // previous context and previous msgid/msgid_plural
        let prefix = if self.obsolete { "#~| " } else { "#| " };
        for (fieldname, value) in [
            ("previous_msgctxt", &self.previous_msgctxt),
            ("previous_msgid", &self.previous_msgid),
            ("previous_msgid_plural", &self.previous_msgid_plural),
        ] {
            if let Some(value) = value {
                ret.extend(str_field(fieldname, prefix, "", value, wrapwidth));
            }
        }

        ret.push(self.fields_unicode(delflag, wrapwidth));
        ret.join("\n")
    }

    /// `_BaseEntry.__unicode__`: the msgctxt/msgid/msgstr fields.
    fn fields_unicode(&self, delflag: &str, wrapwidth: usize) -> String {
        let mut ret: Vec<String> = Vec::new();
        if let Some(msgctxt) = &self.msgctxt {
            ret.extend(str_field("msgctxt", delflag, "", msgctxt, wrapwidth));
        }
        ret.extend(str_field("msgid", delflag, "", &self.msgid, wrapwidth));
        if !self.msgid_plural.is_empty() {
            ret.extend(str_field("msgid_plural", delflag, "", &self.msgid_plural, wrapwidth));
        }
        if !self.msgstr_plural.is_empty() {
            let mut keys: Vec<i64> = self.msgstr_plural.keys().copied().collect();
            keys.sort();
            for index in keys {
                let msgstr = &self.msgstr_plural[&index];
                ret.extend(str_field("msgstr", delflag, &format!("[{index}]"), msgstr, wrapwidth));
            }
        } else {
            ret.extend(str_field("msgstr", delflag, "", &self.msgstr, wrapwidth));
        }
        // the entry ends with an empty line (polib appends '')
        ret.push(String::new());
        ret.join("\n")
    }
}

/// One `# `/`#.` comment line of `POEntry.__unicode__`, wrapped when longer
/// than the wrap width (xgettext style).
fn push_comment_line(ret: &mut Vec<String>, comment: &str, indent: &str, wrapwidth: usize) {
    if wrapwidth > 0 && comment.chars().count() + indent.chars().count() > wrapwidth {
        ret.extend(textwrap_wrap(comment, wrapwidth, indent, indent, true, false));
    } else {
        ret.push(format!("{indent}{comment}"));
    }
}

/// `POEntry._str_field(fieldname, delflag, plural_index, field, wrapwidth)`:
/// the quoted lines of one field.
fn str_field(
    fieldname: &str,
    delflag: &str,
    plural_index: &str,
    field: &str,
    wrapwidth: usize,
) -> Vec<String> {
    // Python: field.splitlines(True) — keep the line ends; the terms Odoo
    // writes only ever contain '\n' as a line boundary (a bare '\r' would be
    // a second boundary in Python; deviation listed in the status file)
    let mut lines: Vec<String> = field.split('\n').map(|line| format!("{line}\n")).collect();
    if let Some(last) = lines.last_mut() {
        // drop the synthetic newline after the final '\n'
        last.truncate(last.len() - 1);
        if last.is_empty() {
            lines.pop();
        }
    }
    if field.is_empty() {
        lines = vec![String::new()];
    }
    if lines.len() > 1 {
        // multiline: start with an initial empty line
        lines.insert(0, String::new());
    } else {
        let escaped_field = escape(field);
        let mut specialchars_count = 0usize;
        for c in ['\\', '\n', '\r', '\t', '\x0b', '\x08', '\x0c', '"'] {
            specialchars_count += field.matches(c).count();
        }
        // comparison takes into account the fieldname length + one space +
        // 2 quotes (eg. `msgid "<string>"`)
        let mut flength = fieldname.chars().count() + 3;
        flength += plural_index.chars().count();
        let real_wrapwidth = wrapwidth as isize - flength as isize + specialchars_count as isize;
        if wrapwidth > 0 && field.chars().count() as isize > real_wrapwidth {
            // wrap the line, taking the field name into account
            let wrapped = textwrap_wrap(&escaped_field, wrapwidth - 2, "", "", false, false);
            lines = vec![String::new()];
            lines.extend(wrapped.into_iter().map(|s| unescape(&s)));
        } else {
            lines = vec![field.to_string()];
        }
    }

    let mut ret = vec![format!(
        "{delflag}{fieldname}{plural_index} \"{}\"",
        escape(&lines[0])
    )];
    for line in &lines[1..] {
        ret.push(format!("{delflag}\"{}\"", escape(line)));
    }
    ret
}

/// `polib.POFile`: a PO file with its header, metadata and entries.
#[derive(Debug, Clone, Default)]
pub struct PoFile {
    pub entries: Vec<PoEntry>,
    /// `POFile.header`: the comments above the metadata entry.
    pub header: String,
    /// `POFile.metadata`: the header metadata (`"key": "value"`).
    pub metadata: IndexMap<String, String>,
    /// `POFile.metadata_is_fuzzy` (the flags of the metadata entry).
    pub metadata_is_fuzzy: Vec<String>,
}

/// `Syntax error in po file ... (line N)` — the `IOError` polib raises.
fn po_syntax_error(line: usize) -> OdooError {
    OdooError::internal(format!("Syntax error in po file (line {line})"))
}

impl PoFile {
    /// `polib.pofile(content)`: parse the PO file content.
    pub fn parse(content: &str) -> OdooResult<PoFile> {
        PoFileParser::new(content).parse()
    }

    /// `POFile.__str__` / `__unicode__`: the PO file serialization (header,
    /// metadata entry, entries, obsolete entries last).
    pub fn to_po_string(&self) -> String {
        let mut out = String::new();
        // POFile.__unicode__: the header lines
        for header in self.header.split('\n') {
            if header.is_empty() {
                out.push_str("#\n");
            } else if header.starts_with(',') || header.starts_with(':') {
                out.push_str(&format!("#{header}\n"));
            } else {
                out.push_str(&format!("# {header}\n"));
            }
        }
        // _BaseFile.__unicode__: metadata entry + entries, '\n'-joined
        let mut entries: Vec<String> = Vec::new();
        entries.push(self.metadata_as_entry().unicode(78));
        entries.extend(self.entries.iter().filter(|e| !e.obsolete).map(|e| e.unicode(78)));
        for entry in self.entries.iter().filter(|e| e.obsolete) {
            entries.push(entry.unicode(78));
        }
        out.push_str(&entries.join("\n"));
        out
    }

    /// `POFile.metadata_as_entry()`: the metadata as a `msgid ""` entry.
    pub fn metadata_as_entry(&self) -> PoEntry {
        let mut entry = PoEntry { msgid: String::new(), ..Default::default() };
        let ordered = self.ordered_metadata();
        if !ordered.is_empty() {
            let strs: Vec<String> = ordered
                .into_iter()
                .map(|(name, value)| format!("{name}: {value}"))
                .collect();
            entry.msgstr = strs.join("\n") + "\n";
        }
        if !self.metadata_is_fuzzy.is_empty() {
            entry.flags.push("fuzzy".to_string());
        }
        entry
    }

    /// `POFile.ordered_metadata()`: the metadata in gettext's preferred
    /// order, the remaining keys naturally sorted.
    pub fn ordered_metadata(&self) -> Vec<(String, String)> {
        const DATA_ORDER: [&str; 11] = [
            "Project-Id-Version",
            "Report-Msgid-Bugs-To",
            "POT-Creation-Date",
            "PO-Revision-Date",
            "Last-Translator",
            "Language-Team",
            "Language",
            "MIME-Version",
            "Content-Type",
            "Content-Transfer-Encoding",
            "Plural-Forms",
        ];
        let mut metadata = self.metadata.clone();
        let mut ordered = Vec::new();
        for key in DATA_ORDER {
            if let Some(value) = metadata.shift_remove(key) {
                ordered.push((key.to_string(), value));
            }
        }
        // natural_sort of the remaining keys: lowercase text, digit runs
        // compared as numbers
        let mut keys: Vec<String> = metadata.keys().cloned().collect();
        keys.sort_by(|a, b| natural_sort_key(a).cmp(&natural_sort_key(b)));
        for key in keys {
            if let Some(value) = metadata.get(&key) {
                ordered.push((key, value.clone()));
            }
        }
        ordered
    }

    /// `POFile.merge(refpot)`: merge the current file with the given pot
    /// file, keeping the translations, updating the references and comments
    /// from the reference, and obsoleting the entries that are not in it any
    /// more.
    pub fn merge(&mut self, refpot: &PoFile) {
        let refpot_msgids: BTreeSet<String> =
            refpot.entries.iter().map(PoEntry::msgid_with_context).collect();
        // msgid_with_context -> index of the entry (Python: last wins)
        let mut self_entries: IndexMap<String, usize> = IndexMap::new();
        for (index, entry) in self.entries.iter().enumerate() {
            self_entries.insert(entry.msgid_with_context(), index);
        }
        for ref_entry in &refpot.entries {
            let key = ref_entry.msgid_with_context();
            let index = match self_entries.get(&key) {
                Some(index) => *index,
                None => {
                    self.entries.push(PoEntry::default());
                    let index = self.entries.len() - 1;
                    self_entries.insert(key.clone(), index);
                    index
                }
            };
            self.entries[index].merge(ref_entry);
        }
        // obsolete the entries that are not in the refpot any more
        for entry in &mut self.entries {
            if !refpot_msgids.contains(&entry.msgid_with_context()) {
                entry.obsolete = true;
            }
        }
    }

    /// `POFile.append(entry)` (without the duplicate check).
    pub fn append(&mut self, entry: PoEntry) {
        self.entries.push(entry);
    }
}

/// `polib.natural_sort` key: lowercase text, digit runs compared as numbers.
fn natural_sort_key(text: &str) -> Vec<(u64, String)> {
    let mut key = Vec::new();
    let mut digits = String::new();
    let mut plain = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            if !plain.is_empty() {
                key.push((u64::MAX, std::mem::take(&mut plain)));
            }
            digits.push(c);
        } else {
            if !digits.is_empty() {
                key.push((digits.parse::<u64>().unwrap_or(u64::MAX), String::new()));
                digits.clear();
            }
            plain.push(c.to_ascii_lowercase());
        }
    }
    if !digits.is_empty() {
        key.push((digits.parse::<u64>().unwrap_or(u64::MAX), String::new()));
    }
    if !plain.is_empty() {
        key.push((u64::MAX, plain));
    }
    key
}

// ---------------------------------------------------------------------------
// PoFileParser (polib._POFileParser)
// ---------------------------------------------------------------------------

/// `polib._POFileParser`: the finite state machine parsing PO files.
struct PoFileParser<'a> {
    instance: PoFile,
    current_entry: PoEntry,
    current_state: &'static str,
    current_token: String,
    msgstr_index: i64,
    entry_obsolete: bool,
    current_line: usize,
    content: &'a str,
}

/// `line.split(None, 2)`: at most three whitespace-separated tokens.
fn split_tokens(line: &str) -> Vec<&str> {
    let mut tokens = Vec::with_capacity(3);
    let mut rest = line;
    while tokens.len() < 3 {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        match rest.find(char::is_whitespace) {
            Some(end) => {
                tokens.push(&rest[..end]);
                rest = &rest[end..];
            }
            None => {
                tokens.push(rest);
                break;
            }
        }
    }
    tokens
}

/// `re.search(r'([^\\]|^)"', line[1:-1])`: an unescaped double quote inside
/// the quoted token.
fn has_unescaped_quote(line: &str) -> bool {
    let inner = strip_outer_quotes(line);
    let mut prev = '\0';
    for (index, c) in inner.char_indices() {
        if c == '"' && (index == 0 || prev != '\\') {
            return true;
        }
        prev = c;
    }
    false
}

impl<'a> PoFileParser<'a> {
    fn new(content: &'a str) -> PoFileParser<'a> {
        PoFileParser {
            instance: PoFile::default(),
            current_entry: PoEntry::default(),
            current_state: "st",
            current_token: String::new(),
            msgstr_index: 0,
            entry_obsolete: false,
            current_line: 0,
            content,
        }
    }

    fn parse(mut self) -> OdooResult<PoFile> {
        let mut last_tokens: Vec<&str> = Vec::new();
        let mut first_line = true;
        let mut lines = self.content.lines();

        while let Some(raw_line) = lines.next() {
            self.current_line += 1;
            let mut line = raw_line;
            if first_line {
                first_line = false;
                // codecs.BOM_UTF8
                if let Some(stripped) = line.strip_prefix('\u{feff}') {
                    line = stripped;
                }
            }
            let mut line = line.trim();
            if line.is_empty() {
                continue;
            }

            let mut tokens = split_tokens(line);
            if tokens.is_empty() {
                continue;
            }
            if tokens[0] == "#~|" {
                continue;
            }

            if tokens[0] == "#~" && tokens.len() > 1 {
                // obsolete entry: strip the marker, reprocess the rest
                line = line[3..].trim();
                tokens.remove(0);
                self.entry_obsolete = true;
            } else {
                self.entry_obsolete = false;
            }
            last_tokens = tokens.clone();

            let keywords = [("msgctxt", "ct"), ("msgid", "mi"), ("msgstr", "ms"), ("msgid_plural", "mp")];
            let prev_keywords = [("msgid_plural", "pp"), ("msgid", "pm"), ("msgctxt", "pc")];

            if tokens.len() > 1 {
                if let Some((_, symbol)) = keywords.iter().find(|(kw, _)| *kw == tokens[0]) {
                    let line_rest = line[tokens[0].len()..].trim_start();
                    if has_unescaped_quote(line_rest) {
                        return Err(po_syntax_error(self.current_line));
                    }
                    self.current_token = line_rest.to_string();
                    self.process(symbol)?;
                    continue;
                }
            }

            self.current_token = line.to_string();

            if tokens[0] == "#:" {
                if tokens.len() <= 1 {
                    continue;
                }
                // we are on an occurrences line
                self.process("oc")?;
            } else if line.starts_with('"') {
                // we are on a continuation line
                if has_unescaped_quote(line) {
                    return Err(po_syntax_error(self.current_line));
                }
                self.process("mc")?;
            } else if line.starts_with("msgstr[") {
                // we are on a msgstr plural
                self.process("mx")?;
            } else if tokens[0] == "#," {
                if tokens.len() <= 1 {
                    continue;
                }
                // we are on a flags line
                self.process("fl")?;
            } else if tokens[0] == "#" || tokens[0].starts_with("##") {
                // we are on a translator comment line
                let line = if line == "#" { "# " } else { line };
                self.current_token = line.to_string();
                self.process("tc")?;
            } else if tokens[0] == "#." {
                if tokens.len() <= 1 {
                    continue;
                }
                // we are on a generated comment line
                self.process("gc")?;
            } else if tokens[0] == "#|" {
                if tokens.len() <= 1 {
                    return Err(po_syntax_error(self.current_line));
                }
                // remove the marker and any whitespace right after it
                let mut line_rest = line[2..].trim_start().to_string();
                self.current_token = line_rest.clone();
                if tokens[1].starts_with('"') {
                    // continuation of previous metadata
                    self.process("mc")?;
                    continue;
                }
                if tokens.len() == 2 {
                    // invalid continuation line
                    return Err(po_syntax_error(self.current_line));
                }
                // we are on a "previous translation" comment line
                let Some((_, symbol)) = prev_keywords.iter().find(|(kw, _)| *kw == tokens[1]) else {
                    return Err(OdooError::internal(format!(
                        "Syntax error in po file (line {}): unknown keyword {}",
                        self.current_line, tokens[1]
                    )));
                };
                // remove the keyword and any whitespace between it and the
                // starting quote
                line_rest = line_rest[tokens[1].len()..].trim_start().to_string();
                self.current_token = line_rest;
                self.process(symbol)?;
            } else {
                return Err(po_syntax_error(self.current_line));
            }
        }

        // the last entry is appended here (only if there are lines); trailing
        // comments are ignored
        if !last_tokens.is_empty() && !last_tokens[0].starts_with('#') {
            let entry = std::mem::take(&mut self.current_entry);
            self.instance.append(entry);
        }

        // extract the metadata
        if let Some(index) = self.instance.entries.iter().position(|e| e.msgid.is_empty()) {
            let metadataentry = self.instance.entries.remove(index);
            self.instance.metadata_is_fuzzy = metadataentry.flags.clone();
            let mut key: Option<String> = None;
            for msg in metadataentry.msgstr.lines() {
                match msg.split_once(':') {
                    Some((name, value)) => {
                        key = Some(name.to_string());
                        self.instance.metadata.insert(name.to_string(), value.trim().to_string());
                    }
                    None => {
                        if let Some(key) = &key {
                            let value = self.instance.metadata.entry(key.clone()).or_default();
                            *value = format!("{value}\n{}", msg.trim());
                        }
                    }
                }
            }
        }
        Ok(self.instance)
    }

    /// `PoFileParser.process(symbol)`: run the transition for `(symbol,
    /// current_state)`; any failure is a syntax error like polib's.
    fn process(&mut self, symbol: &str) -> OdooResult<()> {
        match self.dispatch(symbol) {
            Ok(Some(next_state)) => {
                self.current_state = next_state;
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(err) => Err(OdooError::internal(format!(
                "Syntax error in po file (line {}): {}",
                self.current_line, err
            ))),
        }
    }

    /// The transition table; `Ok(None)` keeps the current state (polib's `mc`
    /// handler returning False).
    fn dispatch(&mut self, symbol: &str) -> OdooResult<Option<&'static str>> {
        let state = self.current_state;
        match (symbol, state) {
            ("tc", "st" | "he") => {
                self.handle_he();
                Ok(Some("he"))
            }
            ("tc", "gc" | "oc" | "fl" | "tc" | "pc" | "pm" | "pp" | "ms" | "mp" | "mx" | "mi") => {
                self.handle_tc();
                Ok(Some("tc"))
            }
            ("gc", "st" | "he" | "gc" | "oc" | "fl" | "ct" | "pc" | "pm" | "pp" | "tc" | "ms"
            | "mp" | "mx" | "mi") => {
                self.handle_gc();
                Ok(Some("gc"))
            }
            ("oc", "st" | "he" | "gc" | "oc" | "fl" | "ct" | "pc" | "pm" | "pp" | "tc" | "ms"
            | "mp" | "mx" | "mi") => {
                self.handle_oc();
                Ok(Some("oc"))
            }
            ("fl", "st" | "he" | "gc" | "oc" | "fl" | "ct" | "pc" | "pm" | "pp" | "tc" | "ms"
            | "mp" | "mx" | "mi") => {
                self.handle_fl();
                Ok(Some("fl"))
            }
            ("pc", "st" | "he" | "gc" | "oc" | "fl" | "ct" | "pc" | "pm" | "pp" | "tc" | "ms"
            | "mp" | "mx" | "mi") => {
                self.handle_pc();
                Ok(Some("pc"))
            }
            ("pm", "st" | "he" | "gc" | "oc" | "fl" | "ct" | "pc" | "pm" | "pp" | "tc" | "ms"
            | "mp" | "mx" | "mi") => {
                self.handle_pm();
                Ok(Some("pm"))
            }
            ("pp", "st" | "he" | "gc" | "oc" | "fl" | "ct" | "pc" | "pm" | "pp" | "tc" | "ms"
            | "mp" | "mx" | "mi") => {
                self.handle_pp();
                Ok(Some("pp"))
            }
            ("ct", "st" | "he" | "gc" | "oc" | "fl" | "tc" | "pc" | "pm" | "pp" | "ms" | "mx") => {
                self.handle_ct();
                Ok(Some("ct"))
            }
            ("mi", "st" | "he" | "gc" | "oc" | "fl" | "ct" | "tc" | "pc" | "pm" | "pp" | "ms"
            | "mx") => {
                self.handle_mi();
                Ok(Some("mi"))
            }
            ("mp", "tc" | "gc" | "pc" | "pm" | "pp" | "mi") => {
                self.handle_mp();
                Ok(Some("mp"))
            }
            ("ms", "mi" | "mp" | "tc") => {
                self.handle_ms();
                Ok(Some("ms"))
            }
            ("mx", "mi" | "mx" | "mp" | "tc") => {
                self.handle_mx()?;
                Ok(Some("mx"))
            }
            ("mc", "ct" | "mi" | "mp" | "ms" | "mx" | "pm" | "pp" | "pc") => {
                self.handle_mc();
                Ok(None) // don't change the current state
            }
            _ => Err(po_syntax_error(self.current_line)),
        }
    }

    /// The entry ends when a new comment or keyword follows a message: the
    /// handlers below call this first.
    fn end_entry_if_message(&mut self) {
        if matches!(self.current_state, "mc" | "ms" | "mx") {
            let entry = std::mem::take(&mut self.current_entry);
            self.instance.append(entry);
        }
    }

    fn handle_he(&mut self) {
        if !self.instance.header.is_empty() {
            self.instance.header.push('\n');
        }
        self.instance.header.push_str(&self.current_token[2..]);
    }

    fn handle_tc(&mut self) {
        self.end_entry_if_message();
        if !self.current_entry.tcomment.is_empty() {
            self.current_entry.tcomment.push('\n');
        }
        let mut tcomment = self.current_token.trim_start_matches('#').to_string();
        if tcomment.starts_with(' ') {
            tcomment = tcomment[1..].to_string();
        }
        self.current_entry.tcomment.push_str(&tcomment);
    }

    fn handle_gc(&mut self) {
        self.end_entry_if_message();
        if !self.current_entry.comment.is_empty() {
            self.current_entry.comment.push('\n');
        }
        self.current_entry.comment.push_str(&self.current_token[3..]);
    }

    fn handle_oc(&mut self) {
        self.end_entry_if_message();
        for occurrence in self.current_token[3..].split_whitespace() {
            if occurrence.is_empty() {
                continue;
            }
            match occurrence.rsplit_once(':') {
                Some((fil, line)) if !line.is_empty() && line.chars().all(|c| c.is_ascii_digit()) => {
                    self.current_entry.occurrences.push((fil.to_string(), line.to_string()));
                }
                // Python: the ValueError of `fil, line = occurrence.rsplit(':', 1)`
                // is caught: the entry keeps `(occurrence, '')`
                _ => {
                    self.current_entry.occurrences.push((occurrence.to_string(), String::new()));
                }
            }
        }
    }

    fn handle_fl(&mut self) {
        self.end_entry_if_message();
        for flag in self.current_token[3..].split(',') {
            self.current_entry.flags.push(flag.trim().to_string());
        }
    }

    fn handle_pp(&mut self) {
        self.end_entry_if_message();
        self.current_entry.previous_msgid_plural =
            Some(unescape(strip_outer_quotes(&self.current_token)));
    }

    fn handle_pm(&mut self) {
        self.end_entry_if_message();
        self.current_entry.previous_msgid = Some(unescape(strip_outer_quotes(&self.current_token)));
    }

    fn handle_pc(&mut self) {
        self.end_entry_if_message();
        self.current_entry.previous_msgctxt =
            Some(unescape(strip_outer_quotes(&self.current_token)));
    }

    fn handle_ct(&mut self) {
        self.end_entry_if_message();
        self.current_entry.msgctxt = Some(unescape(strip_outer_quotes(&self.current_token)));
    }

    fn handle_mi(&mut self) {
        self.end_entry_if_message();
        self.current_entry.obsolete = self.entry_obsolete;
        self.current_entry.msgid = unescape(strip_outer_quotes(&self.current_token));
    }

    fn handle_mp(&mut self) {
        self.current_entry.msgid_plural = unescape(strip_outer_quotes(&self.current_token));
    }

    fn handle_ms(&mut self) {
        self.current_entry.msgstr = unescape(strip_outer_quotes(&self.current_token));
    }

    fn handle_mx(&mut self) -> OdooResult<()> {
        // `msgstr[n] "..."`: polib reads the plural index at position 7
        let token = self.current_token.clone();
        let Some(index) = token.as_bytes().get(7).and_then(|b| (*b as char).to_digit(10)) else {
            // Python: `int(self.current_token[7])` raises ValueError
            return Err(po_syntax_error(self.current_line));
        };
        let value = match token.find('"') {
            Some(start) => unescape(&token[start + 1..token.len() - 1]),
            None => String::new(),
        };
        let index = index as i64;
        self.msgstr_index = index;
        self.current_entry.msgstr_plural.insert(index, value);
        Ok(())
    }

    fn handle_mc(&mut self) {
        let token = self.current_token.clone();
        let token = unescape(strip_outer_quotes(&token));
        match self.current_state {
            "ct" => {
                let value = self.current_entry.msgctxt.get_or_insert_with(String::new);
                value.push_str(&token);
            }
            "mi" => self.current_entry.msgid.push_str(&token),
            "mp" => self.current_entry.msgid_plural.push_str(&token),
            "ms" => self.current_entry.msgstr.push_str(&token),
            "mx" => {
                let value = self.current_entry.msgstr_plural.entry(self.msgstr_index).or_default();
                value.push_str(&token);
            }
            "pp" => {
                let value = self.current_entry.previous_msgid_plural.get_or_insert_with(String::new);
                value.push_str(&token);
            }
            "pm" => {
                let value = self.current_entry.previous_msgid.get_or_insert_with(String::new);
                value.push_str(&token);
            }
            "pc" => {
                let value = self.current_entry.previous_msgctxt.get_or_insert_with(String::new);
                value.push_str(&token);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The raw Python source tree, found by walking up from the crate (the
    /// relative depth differs between the unit crate and the real crate).
    fn raw_po_path(addon: &str, name: &str) -> Option<std::path::PathBuf> {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("placeholder");
        loop {
            if !dir.pop() {
                return None;
            }
            let candidate = dir
                .join("ODOO20_RAW")
                .join("odoo-20.0+e.20261219")
                .join("odoo")
                .join("addons")
                .join(addon)
                .join("i18n")
                .join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    /// A `.po` file produced by `babel.messages.pofile.write_po` (Python) for
    /// a catalog with the entry shapes Odoo meets: translated, untranslated,
    /// plural, msgctxt, multiline, code occurrence without a line number,
    /// flags, and an obsolete entry (generated once with Babel 2.19; the
    /// timestamps are frozen to keep the test stable).
    const BABEL_SAMPLE: &str = concat!(
        "# French (France) translations for Odoo Server 20.0.\n",
        "# Copyright (C) 2026 ORGANIZATION\n",
        "# This file is distributed under the same license as the Odoo Server 20.0\n",
        "# project.\n",
        "# FIRST AUTHOR <EMAIL@ADDRESS>, 2026.\n",
        "#\n",
        "#, fuzzy\n",
        "msgid \"\"\n",
        "msgstr \"\"\n",
        "\"Project-Id-Version: Odoo Server 20.0 20.0\\n\"\n",
        "\"Report-Msgid-Bugs-To: EMAIL@ADDRESS\\n\"\n",
        "\"POT-Creation-Date: 2026-12-23 02:02+0000\\n\"\n",
        "\"PO-Revision-Date: YEAR-MO-DA HO:MI+ZONE\\n\"\n",
        "\"Last-Translator: FULL NAME <EMAIL@ADDRESS>\\n\"\n",
        "\"Language: fr_FR\\n\"\n",
        "\"Language-Team: fr_FR <LL@li.org>\\n\"\n",
        "\"Plural-Forms: nplurals=3; plural=(n == 0 || n == 1) ? 0 : n != 0 && n % \\n\"\n",
        "\"1000000 == 0 ? 1 : 2;\\n\"\n",
        "\"MIME-Version: 1.0\\n\"\n",
        "\"Content-Type: text/plain; charset=utf-8\\n\"\n",
        "\"Content-Transfer-Encoding: 8bit\\n\"\n",
        "\"Generated-By: Babel 2.19.0\\n\"\n",
        "\n",
        "#. module: base\n",
        "#: model:res.partner,name:base.main_partner\n",
        "msgid \"Partner\"\n",
        "msgstr \"Partenaire\"\n",
        "\n",
        "#. module: base\n",
        "#. odoo-python\n",
        "#: code:addons/base/models/res_users.py\n",
        "msgid \"User\"\n",
        "msgstr \"Utilisateur\"\n",
        "\n",
        "#. module: base\n",
        "#: model:x,y:base.a\n",
        "#, python-format\n",
        "msgid \"%(name)s apple\"\n",
        "msgstr \"%(name)s pomme\"\n",
        "\n",
        "#. module: base\n",
        "#: model:x,y:base.plural\n",
        "#, python-format\n",
        "msgid \"One %(count)s apple\"\n",
        "msgid_plural \"%(count)s apples\"\n",
        "msgstr[0] \"\"\n",
        "msgstr[1] \"\"\n",
        "msgstr[2] \"\"\n",
        "\n",
        "#. module: base\n",
        "#: model:x,y:base.b\n",
        "msgid \"Untranslated\"\n",
        "msgstr \"\"\n",
        "\n",
        "#. module: base\n",
        "#: model:x,y:base.ctx\n",
        "msgctxt \"menuitem\"\n",
        "msgid \"With context\"\n",
        "msgstr \"Avec contexte\"\n",
        "\n",
        "#. module: base\n",
        "#: model:x,y:base.multi\n",
        "msgid \"\"\n",
        "\"Multi\\n\"\n",
        "\"line\"\n",
        "msgstr \"\"\n",
        "\"Multi\\n\"\n",
        "\"ligne\"\n",
        "\n",
        "#~ msgid \"old key\"\n",
        "#~ msgstr \"\"\n",
    );

    #[test]
    fn test_escape_unescape() {
        assert_eq!(escape("a\"b\\c\nd\te"), "a\\\"b\\\\c\\nd\\te");
        assert_eq!(unescape("a\\\"b\\\\c\\nd\\te"), "a\"b\\c\nd\te");
        // unknown escapes are kept
        assert_eq!(unescape("\\d"), "\\d");
    }

    #[test]
    fn test_parse_header_and_metadata() {
        let pot = PoFile::parse(
            "# Translation of Odoo Server.\n# This file contains the translation of the following modules:\n#\nmsgid \"\"\nmsgstr \"\"\n\"Project-Id-Version: Odoo Server 20.0\\n\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n",
        )
        .unwrap();
        assert_eq!(
            pot.header,
            // the `#` line of the header block ends the header with an empty
            // line, like polib's handle_he
            "Translation of Odoo Server.\nThis file contains the translation of the following modules:\n"
        );
        assert_eq!(pot.metadata.get("Project-Id-Version").map(String::as_str), Some("Odoo Server 20.0"));
        assert_eq!(pot.entries.len(), 0);
    }

    #[test]
    fn test_parse_entries() {
        let content = "#. module: base\n#: model:ir.model.fields,field_description:base.field_res_users__name code:addons/base/models/res_users.py:0\n#, fuzzy\nmsgid \"Name\"\nmsgstr \"Nom\"\n\n#. module: web\nmsgid \"\"\n\"line one\\n\"\n\"line two\"\nmsgstr \"\"\n\n#~ msgid \"obsolete\"\n#~ msgstr \"\"\n";
        let po = PoFile::parse(content).unwrap();
        assert_eq!(po.entries.len(), 3);
        assert_eq!(po.entries[0].comment, "module: base");
        assert_eq!(
            po.entries[0].occurrences,
            vec![
                (
                    "model:ir.model.fields,field_description:base.field_res_users__name".to_string(),
                    String::new()
                ),
                ("code:addons/base/models/res_users.py".to_string(), "0".to_string()),
            ]
        );
        assert_eq!(po.entries[0].flags, vec!["fuzzy"]);
        assert_eq!(po.entries[0].msgid, "Name");
        assert_eq!(po.entries[0].msgstr, "Nom");
        assert_eq!(po.entries[1].msgid, "line one\nline two");
        assert!(po.entries[2].obsolete);
    }

    #[test]
    fn test_parse_plural_and_context() {
        let content = "msgctxt \"partner\"\nmsgid \"%(name)s\"\nmsgid_plural \"%(name)s and more\"\nmsgstr[0] \"one\"\nmsgstr[1] \"many\"\n";
        let po = PoFile::parse(content).unwrap();
        assert_eq!(po.entries.len(), 1);
        assert_eq!(po.entries[0].msgctxt.as_deref(), Some("partner"));
        assert_eq!(po.entries[0].msgid_plural, "%(name)s and more");
        assert_eq!(po.entries[0].msgstr_plural.get(&0).map(String::as_str), Some("one"));
        assert_eq!(po.entries[0].msgstr_plural.get(&1).map(String::as_str), Some("many"));
    }

    /// Every entry shape of the Python-generated (babel `write_po`) sample
    /// parses as polib would: metadata with its `#, fuzzy` flag, `#.`
    /// auto-comments kept verbatim, occurrences without a line number,
    /// msgctxt, plural forms, multiline fields and obsolete entries.
    #[test]
    fn test_parse_babel_generated_sample() {
        let po = PoFile::parse(BABEL_SAMPLE).unwrap();

        // header and metadata
        assert!(po.header.starts_with("French (France) translations for Odoo Server 20.0."));
        assert_eq!(po.metadata_is_fuzzy, vec!["fuzzy".to_string()]);
        assert_eq!(
            po.metadata.get("Project-Id-Version").map(String::as_str),
            Some("Odoo Server 20.0 20.0")
        );
        assert_eq!(po.metadata.get("Language").map(String::as_str), Some("fr_FR"));
        // the wrapped metadata line rejoins (the continuation carries the
        // leading spaces of the wrap seam, polib keeps them)
        assert!(po
            .metadata
            .get("Plural-Forms")
            .map(String::as_str)
            .unwrap_or_default()
            .starts_with("nplurals=3;"));

        // entries: the header entry became the metadata, the obsolete one is
        // kept last
        assert_eq!(po.entries.len(), 8);
        assert_eq!(po.entries[0].msgid, "Partner");
        assert_eq!(po.entries[0].msgstr, "Partenaire");
        assert_eq!(po.entries[0].comment, "module: base");
        assert_eq!(
            po.entries[0].occurrences,
            vec![("model:res.partner,name:base.main_partner".to_string(), String::new())]
        );

        // babel writes the code occurrence without a line number
        assert_eq!(po.entries[1].msgid, "User");
        assert_eq!(po.entries[1].comment, "module: base\nodoo-python");
        assert_eq!(
            po.entries[1].occurrences,
            vec![("code:addons/base/models/res_users.py".to_string(), String::new())]
        );

        // flags
        assert_eq!(po.entries[2].flags, vec!["python-format".to_string()]);

        // a plural entry with three (empty) msgstr[n]
        let plural = &po.entries[3];
        assert_eq!(plural.msgid, "One %(count)s apple");
        assert_eq!(plural.msgid_plural, "%(count)s apples");
        assert_eq!(plural.msgstr_plural.len(), 3);
        assert_eq!(plural.msgstr, "");

        // msgctxt
        let contextual = &po.entries[5];
        assert_eq!(contextual.msgctxt.as_deref(), Some("menuitem"));
        assert_eq!(contextual.msgid_with_context(), "menuitem\x04With context");
        assert_eq!(contextual.msgstr, "Avec contexte");

        // multiline fields
        let multiline = &po.entries[6];
        assert_eq!(multiline.msgid, "Multi\nline");
        assert_eq!(multiline.msgstr, "Multi\nligne");

        // the obsolete entry is last and flagged
        let obsolete = po.entries.last().unwrap();
        assert!(obsolete.obsolete);
        assert_eq!(obsolete.msgid, "old key");
        assert!(!po.entries[..po.entries.len() - 1].iter().any(|e| e.obsolete));
    }

    /// Round-trip of the Python-generated sample: write the parsed entries
    /// back with `to_po_string`, re-parse, and require the same data (babel
    /// writes the obsolete entry last, which is also where the writer puts
    /// it, so the data model must survive byte-for-byte on every entry).
    #[test]
    fn test_babel_sample_round_trip() {
        let po = PoFile::parse(BABEL_SAMPLE).unwrap();
        let written = po.to_po_string();
        let reparsed = PoFile::parse(&written).unwrap();
        assert_eq!(reparsed.metadata, po.metadata);
        assert_eq!(reparsed.metadata_is_fuzzy, po.metadata_is_fuzzy);
        assert_eq!(reparsed.entries.len(), po.entries.len());
        for (original, round) in po.entries.iter().zip(&reparsed.entries) {
            assert_eq!(original, round, "entry {:?} must survive the round trip", original.msgid);
        }
        // writing again is stable (the serialization is a fixpoint)
        assert_eq!(reparsed.to_po_string(), written);
    }

    #[test]
    fn test_parse_syntax_error() {
        let err = PoFile::parse("msgid \"a\"\nmsgstr \"b\"\nwhat is this\n");
        assert!(err.is_err());
        assert!(err.unwrap_err().to_string().contains("Syntax error in po file"));
    }

    #[test]
    fn test_parse_multiline_wrapped_msgid() {
        // a long single-line msgid wrapped by polib must rejoin with the
        // space kept at the end of the first line
        let content = "msgid \"\"\n\"%(integral_amount)s %(currency_unit)s and %(fractional_amount)s \"\n\"%(currency_subunit)s\"\nmsgstr \"\"\n";
        let po = PoFile::parse(content).unwrap();
        assert_eq!(
            po.entries[0].msgid,
            "%(integral_amount)s %(currency_unit)s and %(fractional_amount)s %(currency_subunit)s"
        );
    }

    #[test]
    fn test_write_minimal_file() {
        let mut po = PoFile::default();
        po.header = "Translation of Odoo Server.".to_string();
        po.metadata = IndexMap::from([
            ("Project-Id-Version".to_string(), "Odoo Server 20.0".to_string()),
            ("MIME-Version".to_string(), "1.0".to_string()),
        ]);
        let mut entry =
            PoEntry { msgid: "Name".to_string(), msgstr: "Nom".to_string(), ..Default::default() };
        entry.comment = "module: base".to_string();
        entry.occurrences = vec![(
            "model:ir.model.fields,field_description:base.field_res_users__name".to_string(),
            String::new(),
        )];
        po.append(entry);
        let text = po.to_po_string();
        let expected = "# Translation of Odoo Server.\n\
            msgid \"\"\n\
            msgstr \"\"\n\
            \"Project-Id-Version: Odoo Server 20.0\\n\"\n\
            \"MIME-Version: 1.0\\n\"\n\
            \n\
            #. module: base\n\
            #: model:ir.model.fields,field_description:base.field_res_users__name\n\
            msgid \"Name\"\n\
            msgstr \"Nom\"\n";
        assert_eq!(text, expected);
        // and the output parses back to the same data
        let reparsed = PoFile::parse(&text).unwrap();
        assert_eq!(reparsed.entries.len(), 1);
        assert_eq!(&reparsed.entries[0], &po.entries[0]);
    }

    #[test]
    fn test_write_wrapping_matches_polib() {
        // polib wraps long single-line msgids at 76 characters, keeping the
        // trailing space of the break (drop_whitespace=False) — same shape as
        // in the real base.pot
        let mut po = PoFile::default();
        po.append(PoEntry {
            msgid: "%(integral_amount)s %(currency_unit)s and %(fractional_amount)s %(currency_subunit)s"
                .to_string(),
            msgstr: String::new(),
            ..Default::default()
        });
        let text = po.to_po_string();
        assert!(text.contains(
            "msgid \"\"\n\"%(integral_amount)s %(currency_unit)s and %(fractional_amount)s \"\n\"%(currency_subunit)s\""
        ));
    }

    #[test]
    fn test_textwrap_hyphen_split() {
        // 'goof-ball -- use' splits as in the textwrap documentation
        let chunks = split_chunks("goof-ball -- use the -b option!");
        assert_eq!(
            chunks,
            vec![
                "goof-".to_string(),
                "ball".to_string(),
                " ".to_string(),
                "--".to_string(),
                " ".to_string(),
                "use".to_string(),
                " ".to_string(),
                "the".to_string(),
                " ".to_string(),
                "-b".to_string(),
                " ".to_string(),
                "option!".to_string(),
            ]
        );
    }

    #[test]
    fn test_textwrap_wrap_no_drop() {
        // the _str_field wrap keeps the trailing whitespace of the break
        let lines = textwrap_wrap(
            "%(integral_amount)s %(currency_unit)s and %(fractional_amount)s %(currency_subunit)s",
            76,
            "",
            "",
            false,
            false,
        );
        assert_eq!(lines[0], "%(integral_amount)s %(currency_unit)s and %(fractional_amount)s ");
        assert_eq!(lines[1], "%(currency_subunit)s");
    }

    #[test]
    fn test_real_base_pot_round_trip() {
        // Reading the real base.pot (produced by polib through Odoo's
        // PoFileWriter) and writing the entries back must be identical.
        let Some(path) = raw_po_path("base", "base.pot") else {
            // the raw source tree is not next to this crate on this machine
            return;
        };
        let content = std::fs::read_to_string(&path).unwrap();
        let po = PoFile::parse(&content).unwrap();
        assert!(po.entries.len() > 1000, "base.pot has many entries: {}", po.entries.len());
        // the entries part of the file: everything from the first
        // `#. module:` line on
        let entries_start = content.find("#. module:").expect("base.pot has entries");
        let original_entries = &content[entries_start..];
        let written: Vec<String> = po.entries.iter().map(|e| e.unicode(78)).collect();
        let written = written.join("\n");
        assert_eq!(written.trim_end(), original_entries.trim_end());
    }

    #[test]
    fn test_real_fr_po_translations_round_trip() {
        // fr.po carries real translations (msgstr filled). Unlike the .pot
        // files (written by Odoo's PoFileWriter through polib), the shipped
        // .po files went through the gettext tooling, which re-wraps even the
        // lines of multiline fields — so the round trip here is semantic:
        // write the parsed entries, re-parse, and require the same data.
        let Some(path) = raw_po_path("base", "fr.po") else { return };
        let content = std::fs::read_to_string(&path).unwrap();
        let po = PoFile::parse(&content).unwrap();
        let translated = po.entries.iter().filter(|e| !e.msgstr.is_empty()).count();
        assert!(translated > 1000, "fr.po has translations: {translated}");
        let written: Vec<String> = po.entries.iter().map(|e| e.unicode(78)).collect();
        let written = written.join("\n");
        let reparsed = PoFile::parse(&written).unwrap();
        assert_eq!(reparsed.entries.len(), po.entries.len());
        for (original, round) in po.entries.iter().zip(&reparsed.entries) {
            assert_eq!(original, round, "entry data must survive the round trip");
        }
    }
}
