//! Port of the pieces of Python's `difflib` stdlib module that
//! `html_editor/models/diff_utils.py` relies on: `SequenceMatcher` (used as
//! `SequenceMatcher(None, a, b, autojunk=False)`), `get_grouped_opcodes` and
//! `unified_diff` (Python 3.13 `Lib/difflib.py`).
//!
//! The file never passes `isjunk` and passes `autojunk=False`, so the junk and
//! popular-element heuristics of `SequenceMatcher.__chain_b` are dead code
//! here and are not ported: `b2j` maps every element to its positions and the
//! junk-tightening loops of `find_longest_match` never fire. The sequence
//! elements are the HTML lines the patch generator compares (`&str`s).

use std::collections::HashMap;

/// One `get_opcodes()` entry: `(tag, i1, i2, j1, j2)` — the `tag` is one of
/// `"replace"`, `"delete"`, `"insert"`, `"equal"` (difflib's strings).
pub type Opcode = (&'static str, usize, usize, usize, usize);

/// `difflib.SequenceMatcher(None, a, b, autojunk=False)`.
pub struct SequenceMatcher<'a> {
    /// The first sequence (`a`).
    a: &'a [&'a str],
    /// The second sequence (`b`).
    b: &'a [&'a str],
    /// `b2j`: `b` element -> the positions where it occurs (`__chain_b`
    /// without junk/popular filtering).
    b2j: HashMap<&'a str, Vec<usize>>,
}

impl<'a> SequenceMatcher<'a> {
    /// `SequenceMatcher(None, a, b, False)`.
    pub fn new(a: &'a [&'a str], b: &'a [&'a str]) -> SequenceMatcher<'a> {
        let mut b2j: HashMap<&'a str, Vec<usize>> = HashMap::new();
        for (j, elt) in b.iter().enumerate() {
            b2j.entry(*elt).or_default().push(j);
        }
        SequenceMatcher { a, b, b2j }
    }

    /// `find_longest_match(alo, ahi, blo, bhi)`: the longest matching block in
    /// `a[alo:ahi]` and `b[blo:bhi]` — first maximal, then earliest in `a`,
    /// then earliest in `b` (the tie-breaking of difflib); returned as
    /// `(i, j, k)`. The junk-extension / junk-tightening loops of the Python
    /// version are dead code with `isjunk=None` and are reduced to the plain
    /// extension.
    fn find_longest_match(&self, alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
        let nothing: Vec<usize> = Vec::new();
        let mut besti = alo;
        let mut bestj = blo;
        let mut bestsize = 0usize;
        // j2len: j -> the length of the match ending at a[i]/b[j]
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut newj2len: HashMap<usize, usize> = HashMap::new();
            for &j in self.b2j.get(self.a[i]).unwrap_or(&nothing) {
                // a[i] matches b[j]
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                // j2lenget(j-1, 0) — with j == 0 the key j-1 is -1, which is
                // never in the map (the Python dict lookup misses)
                let k = j
                    .checked_sub(1)
                    .and_then(|previous| j2len.get(&previous))
                    .copied()
                    .unwrap_or(0)
                    + 1;
                newj2len.insert(j, k);
                if k > bestsize {
                    besti = i + 1 - k;
                    bestj = j + 1 - k;
                    bestsize = k;
                }
            }
            j2len = newj2len;
        }
        // Extend the best by non-junk elements on each end (`isbjunk` is
        // always False here).
        while besti > alo && bestj > blo && self.a[besti - 1] == self.b[bestj - 1] {
            besti -= 1;
            bestj -= 1;
            bestsize += 1;
        }
        while besti + bestsize < ahi
            && bestj + bestsize < bhi
            && self.a[besti + bestsize] == self.b[bestj + bestsize]
        {
            bestsize += 1;
        }
        // The junk-tightening loops of the Python version never fire (no
        // junk elements).
        (besti, bestj, bestsize)
    }

    /// `get_matching_blocks()`: the maximal matching blocks, sorted and with
    /// adjacent equal blocks collapsed, terminated by the dummy
    /// `(len(a), len(b), 0)`.
    pub fn get_matching_blocks(&self) -> Vec<(usize, usize, usize)> {
        let la = self.a.len();
        let lb = self.b.len();
        let mut queue: Vec<(usize, usize, usize, usize)> = vec![(0, la, 0, lb)];
        let mut matched_blocks: Vec<(usize, usize, usize)> = Vec::new();
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let (i, j, k) = self.find_longest_match(alo, ahi, blo, bhi);
            if k > 0 {
                matched_blocks.push((i, j, k));
                if alo < i && blo < j {
                    queue.push((alo, i, blo, j));
                }
                if i + k < ahi && j + k < bhi {
                    queue.push((i + k, ahi, j + k, bhi));
                }
            }
        }
        matched_blocks.sort_unstable();
        // collapse adjacent equal blocks (difflib's final loop)
        let mut i = 0usize;
        let mut j = 0usize;
        let mut k = 0usize;
        let mut non_adjacent: Vec<(usize, usize, usize)> = Vec::new();
        for (i1, j1, k1) in matched_blocks {
            if i1 + k1 == i && j1 + k1 == j {
                k += k1;
            } else {
                if i != 0 || j != 0 || k != 0 {
                    non_adjacent.push((i, j, k));
                }
                i = i1;
                j = j1;
                k = k1;
            }
        }
        non_adjacent.push((i, j, k));
        non_adjacent.push((la, lb, 0));
        non_adjacent
    }

    /// `get_opcodes()`: how to turn `a` into `b` — a list of
    /// `(tag, i1, i2, j1, j2)` blocks.
    pub fn get_opcodes(&self) -> Vec<Opcode> {
        let mut i = 0usize;
        let mut j = 0usize;
        let mut answer: Vec<Opcode> = Vec::new();
        for (ai, bj, size) in self.get_matching_blocks() {
            let tag = if i < ai && j < bj {
                "replace"
            } else if i < ai {
                "delete"
            } else if j < bj {
                "insert"
            } else {
                ""
            };
            if !tag.is_empty() {
                answer.push((tag, i, ai, j, bj));
            }
            i = ai + size;
            j = bj + size;
            if size > 0 {
                answer.push(("equal", ai, i, bj, j));
            }
        }
        answer
    }

    /// `get_grouped_opcodes(n)`: the opcodes grouped into context groups of at
    /// most `n` lines of equal blocks around each change (diff_utils.py calls
    /// it with `n=0`, which trims every equal block to nothing).
    pub fn get_grouped_opcodes(&self, n: usize) -> Vec<Vec<Opcode>> {
        let mut codes = self.get_opcodes();
        if codes.is_empty() {
            // difflib: an empty sequence pair is one "equal" block of 1
            codes.push(("equal", 0, 1, 0, 1));
        }
        if codes[0].0 == "equal" {
            let (tag, i1, i2, j1, j2) = codes[0];
            codes[0] = (
                tag,
                i1.max(i2.saturating_sub(n)),
                i2,
                j1.max(j2.saturating_sub(n)),
                j2,
            );
        }
        let last = codes.len() - 1;
        if codes[last].0 == "equal" {
            let (tag, i1, i2, j1, j2) = codes[last];
            codes[last] = (tag, i1, i2.min(i1 + n), j1, j2.min(j1 + n));
        }
        let nn = n + n;
        let mut groups: Vec<Vec<Opcode>> = Vec::new();
        let mut group: Vec<Opcode> = Vec::new();
        for (tag, i1, i2, j1, j2) in codes {
            if tag == "equal" && i2 - i1 > nn {
                group.push((tag, i1, i2.min(i1 + n), j1, j2.min(j1 + n)));
                groups.push(std::mem::take(&mut group));
                group.push((tag, i1.max(i2.saturating_sub(n)), i2, j1.max(j2.saturating_sub(n)), j2));
                continue;
            }
            group.push((tag, i1, i2, j1, j2));
        }
        if !group.is_empty() && !(group.len() == 1 && group[0].0 == "equal") {
            groups.push(group);
        }
        groups
    }
}

/// `_format_range_unified(start, stop)` (difflib.py): the `@@ -l,s @@` range
/// of one file.
fn format_range_unified(start: usize, stop: usize) -> String {
    let mut beginning = start + 1;
    let length = stop - start;
    if length == 1 {
        return format!("{beginning}");
    }
    if length == 0 {
        beginning -= 1;
    }
    format!("{beginning},{length}")
}

/// `difflib.unified_diff(a, b, fromfile='old', tofile='new')` with the
/// defaults diff_utils.py uses (`n=3`, no file dates): the lines of the diff,
/// without a trailing `lineterm` on the content lines (the caller joins them).
pub fn unified_diff(
    a: &[&str],
    b: &[&str],
    fromfile: &str,
    tofile: &str,
    n: usize,
    lineterm: &str,
) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    let mut started = false;
    for group in SequenceMatcher::new(a, b).get_grouped_opcodes(n) {
        if !started {
            started = true;
            // fromfiledate / tofiledate are always empty here
            result.push(format!("--- {fromfile}{lineterm}"));
            result.push(format!("+++ {tofile}{lineterm}"));
        }
        let first = group[0];
        let last = *group.last().expect("a group is never empty");
        let file1_range = format_range_unified(first.1, last.2);
        let file2_range = format_range_unified(first.3, last.4);
        result.push(format!("@@ -{file1_range} +{file2_range} @@{lineterm}"));
        for &(tag, i1, i2, j1, j2) in &group {
            match tag {
                "equal" => {
                    for line in &a[i1..i2] {
                        result.push(format!(" {line}"));
                    }
                    continue;
                }
                "replace" | "delete" => {
                    for line in &a[i1..i2] {
                        result.push(format!("-{line}"));
                    }
                }
                _ => {}
            }
            if matches!(tag, "replace" | "insert") {
                for line in &b[j1..j2] {
                    result.push(format!("+{line}"));
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `get_opcodes` on lines with duplicates (the tie-breaking of
    /// `find_longest_match`; values from the Python difflib).
    #[test]
    fn test_get_opcodes() {
        let a = ["a", "a", "a"];
        let b = ["a"];
        assert_eq!(
            SequenceMatcher::new(&a, &b).get_opcodes(),
            vec![("equal", 0, 1, 0, 1), ("delete", 1, 3, 1, 1)]
        );

        let a = ["x", "y", "z"];
        let b = ["x", "q", "z"];
        assert_eq!(
            SequenceMatcher::new(&a, &b).get_opcodes(),
            vec![
                ("equal", 0, 1, 0, 1),
                ("replace", 1, 2, 1, 2),
                ("equal", 2, 3, 2, 3),
            ]
        );
    }

    /// `get_grouped_opcodes(0)` as called by `_patch_generator` (values from
    /// the Python difflib).
    #[test]
    fn test_get_grouped_opcodes_zero() {
        let a = ["a", "a", "a"];
        let b = ["a"];
        assert_eq!(
            SequenceMatcher::new(&a, &b).get_grouped_opcodes(0),
            vec![vec![("equal", 1, 1, 1, 1), ("delete", 1, 3, 1, 1)]]
        );

        let a = ["x", "y", "z"];
        let b = ["x", "q", "z"];
        assert_eq!(
            SequenceMatcher::new(&a, &b).get_grouped_opcodes(0),
            vec![vec![
                ("equal", 1, 1, 1, 1),
                ("replace", 1, 2, 1, 2),
                ("equal", 2, 2, 2, 2),
            ]]
        );

        let a = ["h", "e", "l", "l", "o"];
        let b = ["h", "e", "y"];
        assert_eq!(
            SequenceMatcher::new(&a, &b).get_grouped_opcodes(0),
            vec![vec![("equal", 2, 2, 2, 2), ("replace", 2, 5, 2, 3)]]
        );
    }

    /// Two separated change groups with a long equal block between them
    /// (`n=0` splits every equal block, yielding one group per change).
    #[test]
    fn test_get_grouped_opcodes_two_changes() {
        // a: x O x, b: x N x — with padding lines so the equal blocks exceed 0
        let a = ["p", "q", "r", "s", "O", "t", "u", "v", "w", "x", "O", "y"];
        let b = ["p", "q", "r", "s", "N", "t", "u", "v", "w", "x", "N", "y"];
        let groups = SequenceMatcher::new(&a, &b).get_grouped_opcodes(0);
        // one group per change (the equal blocks are all > 0 and split)
        assert_eq!(groups.len(), 2, "{groups:?}");
        for group in &groups {
            assert!(group.iter().any(|(tag, ..)| *tag != "equal"));
        }
    }

    /// An empty sequence pair yields no group (difflib's lone equal block is
    /// not yielded, whatever its shape).
    #[test]
    fn test_get_grouped_opcodes_empty() {
        let a: [&str; 0] = [];
        let b: [&str; 0] = [];
        let expected: Vec<Vec<Opcode>> = Vec::new();
        assert_eq!(SequenceMatcher::new(&a, &b).get_grouped_opcodes(0), expected);
        assert!(SequenceMatcher::new(&a, &b).get_grouped_opcodes(3).is_empty());
    }

    /// `unified_diff` header and hunk shapes (the difflib defaults: `n=3`,
    /// the `lineterm` on the headers and hunks only).
    #[test]
    fn test_unified_diff() {
        let a = ["one", "two", "three"];
        let b = ["one", "TOO", "three"];
        let lines = unified_diff(&a, &b, "old", "new", 3, "\n");
        assert_eq!(
            lines,
            vec![
                "--- old\n".to_string(),
                "+++ new\n".to_string(),
                "@@ -1,3 +1,3 @@\n".to_string(),
                " one".to_string(),
                "-two".to_string(),
                "+TOO".to_string(),
                " three".to_string(),
            ]
        );
    }

    /// `_format_range_unified` shapes (difflib.py:2621).
    #[test]
    fn test_format_range_unified() {
        assert_eq!(format_range_unified(0, 1), "1");
        assert_eq!(format_range_unified(0, 0), "0,0");
        assert_eq!(format_range_unified(4, 8), "5,4");
    }
}
