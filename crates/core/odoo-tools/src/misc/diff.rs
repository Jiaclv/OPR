//! Port of the diff helpers of `odoo/tools/misc.py`: `get_diff` and
//! `diff_zip`.
//!
//! `get_diff` uses Python's `difflib.HtmlDiff(tabsize=2).make_table(...,
//! context=True, numlines=3)`. There is no difflib in Rust, so the line-level
//! diff is computed here with an LCS-based sequence matcher and the HTML table
//! is rendered with the same DOM structure and CSS classes as `difflib`
//! (`table.diff`, `th.diff_header`, `td.diff_next`, `span.diff_sub` /
//! `span.diff_add`, `a`/`id` anchors `difflib_chg_to0__N`). Differences:
//! - the opcodes come from a plain LCS instead of `SequenceMatcher`'s
//!   junk/autojunk heuristics, so a few edge cases may group changes
//!   differently;
//! - `difflib`'s intra-line character highlighting (`span.diff_chg` inside a
//!   changed line) is not reproduced: whole changed lines are wrapped in
//!   `diff_sub` (from-side) / `diff_add` (to-side) spans;
//! - the output is not byte-identical to `difflib` (whitespace between
//!   attributes, `id` numbering), only structurally equivalent. The
//!   `handle_style` post-processing (Bootstrap classes, style block) is
//!   ported exactly.

/// Return, in an HTML table, the diff between two texts.
///
/// * `data_from` / `data_to`: `(text, name)` pairs, the name is used as table
///   header.
/// * `custom_style`: a CSS style block (including `<style>` tag) replacing
///   the default one.
/// * `dark_color_scheme`: true if dark color scheme is used.
///
/// Returns a string containing the diff in an HTML table format.
pub fn get_diff(
    data_from: (&str, &str),
    data_to: (&str, &str),
    custom_style: Option<&str>,
    dark_color_scheme: bool,
) -> String {
    let diff = make_table(
        &split_lines(data_from.0),
        &split_lines(data_to.0),
        data_from.1,
        data_to.1,
        true, // context: show only diff lines, not all the code
        3,
        2, // tabsize
    );
    handle_style(diff, custom_style, dark_color_scheme)
}

/// `str.splitlines()` equivalent: splits on `\n`, `\r\n` and the odd Unicode
/// line separators; a final line separator does not produce a trailing empty
/// line, and `""` produces no line at all.
fn split_lines(text: &str) -> Vec<&str> {
    const SEPS: [char; 10] =
        ['\n', '\r', '\u{0b}', '\u{0c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}'];
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find(SEPS) {
        let sep = rest[pos..].chars().next().expect("found");
        let mut sep_len = sep.len_utf8();
        if sep == '\r' && rest[pos + sep_len..].starts_with('\n') {
            sep_len += 1;
        }
        lines.push(&rest[..pos]);
        rest = &rest[pos + sep_len..];
    }
    // a text ending with a separator has no trailing piece
    if !text.ends_with(SEPS) {
        lines.push(rest);
    }
    lines
}

/// Escape a line for HTML like `difflib` does (`&`, `<`, `>` only).
fn escape_line(line: &str) -> String {
    let line = line.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    // an empty cell shows `&nbsp;` (difflib: `line or '&nbsp;'`)
    if line.is_empty() {
        "&nbsp;".to_string()
    } else {
        // expand tabs like difflib's `expandtabs(tabsize)`
        let tabsize = 2usize;
        let mut out = String::new();
        let mut column = 0usize;
        for c in line.chars() {
            if c == '\t' {
                let spaces = tabsize - (column % tabsize);
                for _ in 0..spaces {
                    out.push(' ');
                }
                column += spaces;
            } else {
                out.push(c);
                column += 1;
            }
        }
        out
    }
}

/// The `difflib.SequenceMatcher.get_opcodes()` equivalent on lines, computed
/// with a plain longest-common-subsequence table.
fn diff_opcodes<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(&'static str, usize, usize, usize, usize)> {
    let mut opcodes = Vec::new();
    let (n, m) = (a.len(), b.len());
    // lcs[i][j] = length of the LCS of a[i..] and b[j..]
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            // extend or start an 'equal' block
            match opcodes.last_mut() {
                Some(("equal", _, end_i, _, end_j)) if *end_i == i && *end_j == j => {
                    *end_i += 1;
                    *end_j += 1;
                    i += 1;
                    j += 1;
                    continue;
                }
                _ => {}
            }
            opcodes.push(("equal", i, i + 1, j, j + 1));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            match opcodes.last_mut() {
                Some(("delete", _, end_i, _, _)) if *end_i == i => {
                    *end_i += 1;
                    i += 1;
                    continue;
                }
                _ => {}
            }
            opcodes.push(("delete", i, i + 1, j, j));
            i += 1;
        } else {
            match opcodes.last_mut() {
                Some(("insert", _, _, _, end_j)) if *end_j == j => {
                    *end_j += 1;
                    j += 1;
                    continue;
                }
                _ => {}
            }
            opcodes.push(("insert", i, i, j, j + 1));
            j += 1;
        }
    }
    if i < n {
        opcodes.push(("delete", i, n, j, j));
    }
    if j < m {
        opcodes.push(("insert", n, n, j, m));
    }
    // difflib merges adjacent delete+insert into 'replace'
    let mut merged: Vec<(&'static str, usize, usize, usize, usize)> = Vec::new();
    for (tag, i1, i2, j1, j2) in opcodes {
        match merged.last_mut() {
            Some(("delete", _, pei, _, pj)) if tag == "insert" && *pei == i1 && *pj == j1 => {
                *pei = i2;
                *pj = j2;
                let last = merged.last_mut().unwrap();
                last.0 = "replace";
            }
            _ => merged.push((tag, i1, i2, j1, j2)),
        }
    }
    merged
}

/// The `difflib.HtmlDiff(tabsize=2).make_table(fromlines, tolines, fromdesc,
/// todesc, context, numlines)` equivalent, with the same DOM shape.
fn make_table(
    fromlines: &[&str],
    tolines: &[&str],
    fromdesc: &str,
    todesc: &str,
    context: bool,
    numlines: usize,
    _tabsize: usize,
) -> String {
    let mut table = String::new();
    table.push_str("<table class=\"diff\" id=\"difflib_chg_to0__top\" cellspacing=\"0\" cellpadding=\"0\" rules=\"groups\" >\n");
    table.push_str("<colgroup></colgroup> <colgroup></colgroup> <colgroup></colgroup>\n");
    table.push_str("<colgroup></colgroup> <colgroup></colgroup> <colgroup></colgroup>\n");
    table.push_str(&format!(
        "<thead><tr><th class=\"diff_next\"><br /></th><th colspan=\"2\" class=\"diff_header\">{}</th><th class=\"diff_next\"><br /></th><th colspan=\"2\" class=\"diff_header\">{}</th></tr></thead>\n",
        fromdesc, todesc
    ));
    table.push_str("<tbody>\n");

    let opcodes = diff_opcodes(fromlines, tolines);
    // index of the next anchor `difflib_chg_to0__N`
    let mut next_anchor = 0usize;
    let mut line_id = 0usize; // difflib numbers the _rows_

    let one_side = |side: &str, row: usize, lineno: Option<usize>, line: &str, changed: &str| -> String {
        let lineno_html = match lineno {
            Some(n) => n.to_string(),
            None => "&nbsp;".to_string(),
        };
        let id = match lineno {
            Some(_) => format!(" id=\"{}{}_{}\"", side, 0, row),
            None => String::new(),
        };
        let text = if changed.is_empty() { escape_line(line) } else { format!("<span class=\"{}\">{}</span>", changed, escape_line(line)) };
        format!("<td class=\"diff_header\"{id}>{lineno_html}</td><td nowrap=\"nowrap\">{text}</td>")
    };

    for (tag, i1, i2, j1, j2) in opcodes.iter() {
        let from_lines = &fromlines[*i1..*i2];
        let to_lines = &tolines[*j1..*j2];
        match *tag {
            "equal" => {
                // context: hide the middle of long equal blocks
                if context && from_lines.len() > numlines * 2 {
                    let skip_row = format!(
                        "<tr><td class=\"diff_next\" id=\"difflib_chg_to0__{n}\"></td><td class=\"diff_header\">&nbsp;</td><td nowrap=\"nowrap\">&nbsp;</td><td class=\"diff_next\">&nbsp;</td><td class=\"diff_header\">&nbsp;</td><td nowrap=\"nowrap\">&nbsp;</td></tr>\n",
                        n = next_anchor
                    );
                    next_anchor += 1;
                    // rows before the skip
                    for offset in 0..numlines {
                        line_id += 1;
                        let from_no = i1 + offset + 1;
                        let to_no = j1 + offset + 1;
                        table.push_str(&format!(
                            "<tr><td class=\"diff_next\"></td>{}<td class=\"diff_next\"></td>{}</tr>\n",
                            one_side("from", line_id, Some(from_no), fromlines[*i1 + offset], ""),
                            one_side("to", line_id, Some(to_no), tolines[*j1 + offset], ""),
                        ));
                    }
                    table.push_str(&skip_row);
                    // rows after the skip
                    let keep = from_lines.len() - numlines;
                    for offset in keep..from_lines.len() {
                        line_id += 1;
                        let from_no = i1 + offset + 1;
                        let to_no = j1 + offset + 1;
                        table.push_str(&format!(
                            "<tr><td class=\"diff_next\"></td>{}<td class=\"diff_next\"></td>{}</tr>\n",
                            one_side("from", line_id, Some(from_no), fromlines[*i1 + offset], ""),
                            one_side("to", line_id, Some(to_no), tolines[*j1 + offset], ""),
                        ));
                    }
                    continue;
                }
                for offset in 0..from_lines.len() {
                    line_id += 1;
                    let from_no = *i1 + offset + 1;
                    let to_no = *j1 + offset + 1;
                    table.push_str(&format!(
                        "<tr><td class=\"diff_next\"></td>{}<td class=\"diff_next\"></td>{}</tr>\n",
                        one_side("from", line_id, Some(from_no), fromlines[*i1 + offset], ""),
                        one_side("to", line_id, Some(to_no), tolines[*j1 + offset], ""),
                    ));
                }
            }
            _ => {
                // replace / delete / insert: flag changed lines with spans and
                // put a "jump to next change" anchor on the first row
                let anchor = format!(
                    "<a href=\"#difflib_chg_to0__{k}\">n</a>",
                    k = next_anchor
                );
                let next_id = format!(" id=\"difflib_chg_to0__{}\"", next_anchor);
                next_anchor += 1;
                let pairs = from_lines.len().max(to_lines.len());
                for offset in 0..pairs {
                    line_id += 1;
                    let first = offset == 0;
                    let from_cell = match from_lines.get(offset) {
                        Some(line) => one_side("from", line_id, Some(*i1 + offset + 1), line, if *tag != "insert" { "diff_sub" } else { "" }),
                        None => one_side("from", line_id, None, "&nbsp;", ""),
                    };
                    let to_cell = match to_lines.get(offset) {
                        Some(line) => one_side("to", line_id, Some(*j1 + offset + 1), line, if *tag != "delete" { "diff_add" } else { "" }),
                        None => one_side("to", line_id, None, "&nbsp;", ""),
                    };
                    let left_next = if first { format!("<td class=\"diff_next\"{id}>{a}</td>", id = next_id, a = anchor) } else { "<td class=\"diff_next\">&nbsp;</td>".to_string() };
                    table.push_str(&format!(
                        "<tr>{left_next}{}<td class=\"diff_next\">&nbsp;</td>{}</tr>\n",
                        from_cell, to_cell
                    ));
                }
            }
        }
    }

    table.push_str("</tbody>\n");
    table.push_str("</table>\n");
    table
}

/// The Bootstrap/DOM-class post-processing of the Python version, ported
/// exactly: append BS4 classes to the `difflib` ones, drop `nowrap`, append
/// the custom style block (or the default one).
fn handle_style(html_diff: String, custom_style: Option<&str>, dark_color_scheme: bool) -> String {
    let to_append = [
        ("diff_header", "bg-600 text-light text-center align-top px-2"),
        ("diff_next", "d-none"),
    ];
    let mut html_diff = html_diff;
    for (old, new) in to_append {
        html_diff = html_diff.replace(old, &format!("{old} {new}"));
    }
    html_diff = html_diff.replace("nowrap", "");
    let colors = if dark_color_scheme {
        ("#7f2d2f", "#406a2d", "#51232f", "#3f483b")
    } else {
        ("#ffc1c0", "#abf2bc", "#ffebe9", "#e6ffec")
    };
    let default_style = format!(
        r#"
            <style>
                .modal-dialog.modal-lg:has(table.diff) {{
                    max-width: 1600px;
                    padding-left: 1.75rem;
                    padding-right: 1.75rem;
                }}
                table.diff {{ width: 100%; }}
                table.diff th.diff_header {{ width: 50%; }}
                table.diff td.diff_header {{ white-space: nowrap; }}
                table.diff td.diff_header + td {{ width: 50%; }}
                table.diff td {{ word-break: break-all; vertical-align: top; }}
                table.diff .diff_chg, table.diff .diff_sub, table.diff .diff_add {{
                    display: inline-block;
                    color: inherit;
                }}
                table.diff .diff_sub, table.diff td:nth-child(3) > .diff_chg {{ background-color: {} }}
                table.diff .diff_add, table.diff td:nth-child(6) > .diff_chg {{ background-color: {} }}
                table.diff td:nth-child(3):has(>.diff_chg, .diff_sub) {{ background-color: {} }}
                table.diff td:nth-child(6):has(>.diff_chg, .diff_add) {{ background-color: {} }}
            </style>
        "#,
        colors.0, colors.1, colors.2, colors.3
    );
    html_diff.push_str(custom_style.unwrap_or(&default_style));
    html_diff
}

/// Return pairs of matching items in both lists, which represents the diff
/// between the lists. The elements of the pairs `(item1, item2)` are either
/// elements of `items1` (respectively `items2`) or `None`, where the latter
/// represents a non-matching item.
///
/// For instance, `diff_zip(&['a','b','c','d'], &['a','c','d','e'])` returns
/// the pairs `('a','a'), ('b',None), ('c','c'), ('d','d'), (None,'e')`.
pub fn diff_zip<'a, T: PartialEq>(items1: &'a [T], items2: &'a [T]) -> Vec<(Option<&'a T>, Option<&'a T>)> {
    let size1 = items1.len();
    let size2 = items2.len();
    let mut pairs = Vec::new();

    // Iterate on coordinates in range(index1, size1) x range(index2, size2)
    // in increasing distance order, the distance being the sum of both
    // indices: (index1, index2), (index1+1, index2), (index1, index2+1), ...
    let iter_block = |index1: usize, index2: usize| -> Vec<(usize, usize)> {
        let (dist1, dist2) = (size1 - index1, size2 - index2);
        let mut coords = Vec::new();
        for delta in 0..(dist1 + dist2).saturating_sub(1) {
            // delta1 + delta2 == delta
            for delta2 in 0..(delta + 1).min(dist2) {
                let delta1 = delta - delta2;
                if delta1 < dist1 {
                    coords.push((index1 + delta1, index2 + delta2));
                }
            }
        }
        coords
    };

    let (mut index1, mut index2) = (0usize, 0usize); // next indices to match
    while index1 < size1 {
        // find the closest matching pair from (index1, index2)
        let mut matched = false;
        for (current1, current2) in iter_block(index1, index2) {
            if items1[current1] == items2[current2] {
                for it in index1..current1 {
                    pairs.push((Some(&items1[it]), None));
                }
                for it in index2..current2 {
                    pairs.push((None, Some(&items2[it])));
                }
                pairs.push((Some(&items1[current1]), Some(&items2[current2])));
                index1 = current1 + 1;
                index2 = current2 + 1;
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }
    for it in index1..size1 {
        pairs.push((Some(&items1[it]), None));
    }
    for it in index2..size2 {
        pairs.push((None, Some(&items2[it])));
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diff_zip_doctest() {
        // docstring example
        let items1: Vec<char> = "abcd".chars().collect();
        let items2: Vec<char> = "acde".chars().collect();
        let pairs = diff_zip(&items1, &items2);
        let rendered: Vec<(Option<char>, Option<char>)> =
            pairs.iter().map(|(a, b)| (a.copied(), b.copied())).collect();
        assert_eq!(
            rendered,
            vec![
                (Some('a'), Some('a')),
                (Some('b'), None),
                (Some('c'), Some('c')),
                (Some('d'), Some('d')),
                (None, Some('e')),
            ]
        );
    }

    #[test]
    fn test_diff_zip_identical_and_disjoint() {
        let a: Vec<i64> = vec![1, 2, 3];
        assert_eq!(diff_zip(&a, &a).len(), 3);
        for (x, y) in diff_zip(&a, &a) {
            assert_eq!(x, y);
        }
        let b: Vec<i64> = vec![4, 5];
        let pairs = diff_zip(&a, &b);
        assert_eq!(pairs.len(), 5);
        assert!(pairs.iter().all(|(x, y)| x != y && (x.is_none() || y.is_none())));
    }

    #[test]
    fn test_get_diff_table_structure() {
        let html = get_diff(
            ("line1\nline2\nline3", "from.txt"),
            ("line1\nmodified\nline3\nadded", "to.txt"),
            None,
            false,
        );
        // difflib DOM structure: the names are the table headers (handle_style
        // extends the diff_header classes before we look at the output)
        assert!(html.contains("<table class=\"diff\" id=\"difflib_chg_to0__top\""));
        assert!(html.contains(">from.txt</th>"));
        assert!(html.contains(">to.txt</th>"));
        // changed lines marked: from-side in diff_sub, to-side in diff_add
        assert!(html.contains("diff_sub\">line2</span>"));
        assert!(html.contains("diff_add\">modified</span>"));
        assert!(html.contains("diff_add\">added</span>"));
        // handle_style post-processing
        assert!(html.contains("diff_header bg-600 text-light text-center align-top px-2"));
        assert!(html.contains("diff_next d-none"));
        // the nowrap attributes of the table are stripped (the one inside the
        // appended CSS style block survives, like in Python)
        assert!(html.contains("white-space: nowrap"));
        assert!(!html.contains("<td nowrap"));
        assert!(html.contains("<style>"));
        assert!(html.contains("#ffc1c0")); // light color scheme
    }

    #[test]
    fn test_get_diff_custom_style_and_dark_scheme() {
        // a custom style replaces the default style block entirely
        let html = get_diff(("a", "f"), ("a", "t"), Some("<style>/* custom */</style>"), true);
        assert!(html.contains("<style>/* custom */</style>"));
        assert!(!html.contains("#7f2d2f"));
        assert!(!html.contains("#ffc1c0"));
        // the dark scheme colors are used by the default style
        let dark = get_diff(("a", "f"), ("a", "t"), None, true);
        assert!(dark.contains("#7f2d2f"));
        assert!(!dark.contains("#ffc1c0"));
    }

    #[test]
    fn test_get_diff_escaping() {
        let html = get_diff(("a <b> & c", "f"), ("a <b> & c", "t"), None, false);
        assert!(html.contains("a &lt;b&gt; &amp; c"));
        assert!(!html.contains("<b>"));
    }

    #[test]
    fn test_split_lines() {
        // like Python: \r\n is a single line break
        assert_eq!(split_lines("a\nb\r\nc"), vec!["a", "b", "c"]);
        // no trailing empty line after a final separator
        assert_eq!(split_lines("a\n"), vec!["a"]);
        assert_eq!(split_lines("a\n\n"), vec!["a", ""]);
        assert_eq!(split_lines(""), Vec::<&str>::new());
    }
}
