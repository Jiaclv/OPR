//! A port of the CPython `textwrap.shorten` (Lib/textwrap.py, the Odoo uses
//! are mail_thread.py:3234 and :3956 — `textwrap.shorten(..., width=100,
//! placeholder='...')`). The Rust `regex` crate has no lookbehind/lookahead,
//! so the word-separator regex is implemented as the scanner of
//! [`split_chunks`] below, with the same chunk rules as Python's
//! `wordsep_re`: whitespace runs, em-dash runs between word-punct characters,
//! and word chunks ended by (a) a hyphen split point, (b) the end of the
//! word, (c) an em-dash run. All the length arithmetic counts *characters*,
//! like Python's `len`.

use odoo::prelude::*;

/// Python `\w`: alphanumeric or underscore (the port's approximation of the
/// unicode word characters).
fn is_word_punct(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Python `[^\d\W]`: a letter (or underscore).
fn is_letter(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_whitespace(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}'
            | '\u{2028}' | '\u{2029}'
    )
}

/// `TextWrapper._split` with `break_on_hyphens=True`: the chunks the wrapping
/// works on, in order.
fn split_chunks(text: &str) -> Vec<Vec<char>> {
    let chars: Vec<char> = text.chars().collect();
    let mut chunks: Vec<Vec<char>> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        // top-level alternative 1: a whitespace run
        if is_whitespace(chars[i]) {
            let start = i;
            while i < chars.len() && is_whitespace(chars[i]) {
                i += 1;
            }
            chunks.push(chars[start..i].to_vec());
            continue;
        }
        // top-level alternative 2: an em-dash run (`(?<=%(wp)s)-{2,}(?=\w)`)
        if chars[i] == '-'
            && i > 0
            && is_word_punct(chars[i - 1])
            && chars[i..].iter().take_while(|ch| **ch == '-').count() >= 2
            && chars[i..]
                .iter()
                .find(|ch| **ch != '-')
                .is_some_and(|ch| is_word_punct(*ch))
        {
            let start = i;
            while i < chars.len() && chars[i] == '-' {
                i += 1;
            }
            chunks.push(chars[start..i].to_vec());
            continue;
        }
        // top-level alternative 3: a word chunk, the lazy `nws+?` grown until
        // one of the three terminator alternatives holds
        let start = i;
        loop {
            if i >= chars.len() || is_whitespace(chars[i]) {
                // `(?=%(ws)s|\Z)`: end of word
                break;
            }
            // `(?<=%(wp)s)(?=-{2,}\w)`: the chunk ends before an em-dash run
            if i > start
                && chars[i] == '-'
                && is_word_punct(chars[i - 1])
                && chars[i..].iter().take_while(|ch| **ch == '-').count() >= 2
                && chars[i..]
                    .iter()
                    .find(|ch| **ch != '-')
                    .is_some_and(|ch| is_word_punct(*ch))
            {
                break;
            }
            // the hyphenated-word split: the chunk ends after this hyphen
            if chars[i] == '-' && hyphen_ends_chunk(&chars, i) {
                i += 1;
                break;
            }
            i += 1;
        }
        chunks.push(chars[start..i].to_vec());
    }
    chunks
}

/// The hyphenated-word rule: the chunk ends after the hyphen at `pos` when the
/// two characters before it are letters (or the shape is letter-hyphen-letter-
/// hyphen) and a letter, optional hyphen, letter follows.
fn hyphen_ends_chunk(chars: &[char], pos: usize) -> bool {
    // `(?<=%(lt)s{2}-)` — two letters directly before the hyphen
    let two_letters = pos >= 2 && is_letter(chars[pos - 1]) && is_letter(chars[pos - 2]);
    // `(?<=%(lt)s-%(lt)s-)` — letter, hyphen, letter directly before
    let letter_hyphen_letter = pos >= 4
        && chars[pos - 1] == '-'
        && is_letter(chars[pos - 2])
        && chars[pos - 3] == '-'
        && is_letter(chars[pos - 4]);
    if !(two_letters || letter_hyphen_letter) {
        return false;
    }
    // `(?={lt}s-?{lt}s)` — a letter, an optional hyphen, then a letter follow
    let Some(next) = chars.get(pos + 1) else {
        return false;
    };
    if !is_letter(*next) {
        return false;
    }
    match chars.get(pos + 2) {
        Some('-') => chars.get(pos + 3).is_some_and(|ch| is_letter(*ch)),
        Some(ch) => is_letter(*ch),
        None => false,
    }
}

/// `TextWrapper._wrap_chunks` with `max_lines=1`, `drop_whitespace=True` and
/// `break_long_words=True`: one line of at most ``width`` columns, the
/// placeholder appended when text was dropped. `Err(())` is Python's
/// `ValueError("placeholder too large for max width")`.
fn wrap_chunks(chunks: Vec<Vec<char>>, width: usize, placeholder: &str) -> Result<String, ()> {
    let placeholder_len = placeholder.chars().count();
    // `len(indent) + len(self.placeholder.lstrip()) > self.width` raises
    if placeholder.trim_start().chars().count() > width {
        return Err(());
    }
    let mut lines: Vec<String> = Vec::new();
    // Arrange in reverse order so items can be efficiently popped from a
    // stack of chunks (the Python code reverses them)
    let mut remaining = chunks;
    remaining.reverse();
    while !remaining.is_empty() {
        let mut cur_line: Vec<Vec<char>> = Vec::new();
        let mut cur_len = 0usize;
        // drop a leading whitespace chunk unless this is the very first line
        if !lines.is_empty() && remaining.last().is_some_and(|chunk| chunk.iter().all(|ch| ch.is_whitespace())) {
            remaining.pop();
            if remaining.is_empty() {
                break;
            }
        }
        // fill the line with the chunks that fit
        while let Some(chunk) = remaining.last() {
            if cur_len + chunk.len() <= width {
                cur_len += chunk.len();
                cur_line.push(remaining.pop().expect("chunk checked above"));
            } else {
                break;
            }
        }
        // the next chunk is too big for any line: break it, or keep it whole
        // when the line is empty (the placeholder then replaces it)
        if remaining.last().is_some_and(|chunk| chunk.len() > width) {
            let space_left = width.saturating_sub(cur_len).max(1);
            if space_left > 0 {
                // break_long_words, with break_on_hyphens: cut after the last
                // hyphen that still fits (when non-hyphens precede it)
                let chunk = remaining.last().expect("chunk checked above");
                let mut end = space_left.min(chunk.len());
                if chunk.len() > space_left {
                    let before = &chunk[..end];
                    if let Some(hyphen) = before.iter().rposition(|ch| *ch == '-') {
                        if hyphen > 0 && before[..hyphen].iter().any(|ch| *ch != '-') {
                            end = hyphen + 1;
                        }
                    }
                }
                let mut tail = remaining.pop().expect("chunk checked above");
                let head = tail.split_off(end);
                cur_line.push(tail);
                remaining.push(head);
            } else if cur_line.is_empty() {
                cur_line.push(remaining.pop().expect("chunk checked above"));
            }
            cur_len = cur_line.iter().map(|chunk| chunk.len()).sum();
        }
        // drop a trailing whitespace chunk
        if cur_line.last().is_some_and(|chunk| chunk.iter().all(|ch| ch.is_whitespace())) {
            let last = cur_line.pop().expect("chunk checked above");
            cur_len -= last.len();
        }
        if !cur_line.is_empty() {
            // the max_lines=1 append condition: either no chunk remains, or
            // only a whitespace one, and the line fits
            let last_is_blank =
                remaining.last().is_some_and(|chunk| chunk.iter().all(|ch| ch.is_whitespace()));
            if remaining.is_empty() || (last_is_blank && remaining.len() == 1 && cur_len <= width)
            {
                lines.push(cur_line.into_iter().flatten().collect());
            } else {
                // make room for the placeholder from the end of the line
                let mut placed = false;
                while let Some(chunk) = cur_line.last() {
                    if chunk.iter().any(|ch| !ch.is_whitespace())
                        && cur_len + placeholder_len <= width
                    {
                        lines.push(
                            cur_line
                                .into_iter()
                                .flatten()
                                .chain(placeholder.chars())
                                .collect(),
                        );
                        placed = true;
                        break;
                    }
                    cur_len -= chunk.len();
                    cur_line.pop();
                }
                if !placed {
                    lines.push(placeholder.trim_start().to_string());
                }
                break;
            }
        }
    }
    Ok(lines.join("\n"))
}

/// `textwrap.shorten(text, width, placeholder=...)` (Lib/textwrap.py:398):
/// the whitespace of the text is collapsed; if the result fits, it is
/// returned as is; otherwise as many words as possible are kept and the
/// placeholder is appended. The Python `ValueError` of a placeholder larger
/// than the width becomes an internal error, like the port maps `ValueError`.
pub(crate) fn shorten(text: &str, width: usize, placeholder: &str) -> OdooResult<String> {
    // `' '.join(text.strip().split())` — the whitespace collapse. It also
    // covers `_munge_whitespace` (no tab or exotic whitespace remains).
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chunks = split_chunks(&collapsed);
    match wrap_chunks(chunks, width, placeholder) {
        Ok(line) => Ok(line),
        Err(()) => Err(OdooError::internal(format!(
            "placeholder too large for max width ({width})"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Tests — the probes of the Python implementation.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn s(chunks: &[&str]) -> Vec<Vec<char>> {
        chunks.iter().map(|chunk| chunk.chars().collect()).collect()
    }

    #[test]
    fn test_shorten_matches_the_python_probes() {
        // python -c "import textwrap; ..." probes of the CPython 3.13 source
        assert_eq!(shorten("Hello  world!", 15, "...").unwrap(), "Hello world!");
        assert_eq!(shorten("Hello  world!", 13, "...").unwrap(), "Hello world!");
        assert_eq!(shorten("Hello  world!", 12, "...").unwrap(), "Hello world!");
        assert_eq!(shorten("Hello  world!", 11, "...").unwrap(), "Hello...");
        assert_eq!(
            shorten("a very long sentence   with\ttab and\nnewline", 20, "...").unwrap(),
            "a very long..."
        );
        assert_eq!(shorten("supercalifragilistic", 10, "...").unwrap(), "...");
        assert_eq!(shorten("aa bb cc", 5, "...").unwrap(), "aa...");
        assert_eq!(shorten("  spaced  out  ", 8, "...").unwrap(), "...");
        assert_eq!(shorten("word", 3, "...").unwrap(), "...");
        assert_eq!(shorten("word", 4, "...").unwrap(), "word");
        assert_eq!(shorten("one two three four five", 15, "...").unwrap(), "one two...");
    }

    #[test]
    fn test_shorten_default_placeholder_shape() {
        // the default placeholder of textwrap is ' [...]'; the probes of
        // CPython 3.13 (the source docstring example 'Hello [...]' for
        // width=10 is stale — the placeholder only fits at width 11)
        assert_eq!(shorten("Hello  world!", 10, " [...]").unwrap(), "[...]");
        assert_eq!(shorten("Hello  world!", 11, " [...]").unwrap(), "Hello [...]");
        assert_eq!(shorten("Hello  world!", 12, " [...]").unwrap(), "Hello world!");
        assert_eq!(shorten("Hello  world!", 13, " [...]").unwrap(), "Hello world!");
        assert_eq!(shorten("aa bb cc", 5, " [...]").unwrap(), "[...]");
        assert_eq!(shorten("one two three four five", 15, " [...]").unwrap(), "one two [...]");
        assert_eq!(shorten("supercalifragilistic", 10, " [...]").unwrap(), "[...]");
    }

    #[test]
    fn test_split_chunks_hyphens_and_em_dashes() {
        // the example of the Python _split docstring
        assert_eq!(
            split_chunks("Look, goof-ball -- use the -b option!"),
            s(&["Look,", " ", "goof-", "ball", " ", "--", " ", "use", " ", "the", " ", "-b", " ", "option!"])
        );
        // a single letter before the hyphen does not split
        assert_eq!(split_chunks("a-b"), s(&["a-b"]));
        // two letters before the hyphen do
        assert_eq!(split_chunks("goof-ball"), s(&["goof-", "ball"]));
        // a second hyphen with a single letter before it does not (Python:
        // w._split('a-b-c') == ['a-b-c'])
        assert_eq!(split_chunks("a-b-c"), s(&["a-b-c"]));
        // but the double-hyphen-letter shape of a word like well-known-word does
        assert_eq!(split_chunks("well-known-word"), s(&["well-", "known-", "word"]));
        // a hyphen before a digit does not split
        assert_eq!(split_chunks("abc-123"), s(&["abc-123"]));
        // an em-dash run between word characters is its own chunk
        assert_eq!(split_chunks("goof--ball"), s(&["goof", "--", "ball"]));
    }

    #[test]
    fn test_shorten_too_large_placeholder_is_an_internal_error() {
        // Python: ValueError("placeholder too large for max width")
        assert!(shorten("word", 2, "...").is_err());
    }
}
