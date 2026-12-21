//! Port of the CPython `difflib` pieces `odoo/tools/translate.py` uses:
//! `SequenceMatcher` (chars, `isjunk=None`, `autojunk=True`) and
//! `get_close_matches`. `StoredTranslations.written` calls
//! `difflib.get_close_matches` to migrate old term translations to new close
//! terms (translate.py:735, translate.py:739); no crate in the dependency set
//! provides difflib, so the stdlib algorithm is ported here verbatim (compare
//! CPython 3.13 `Lib/difflib.py`).

use std::collections::HashMap;

/// `difflib.SequenceMatcher` over `char` sequences, with `isjunk=None`.
pub struct SequenceMatcher {
    a: Vec<char>,
    b: Vec<char>,
    /// `b2j`: for x in b, the indices into b at which x appears (popular
    /// elements removed by the autojunk heuristic).
    b2j: HashMap<char, Vec<usize>>,
    /// `bpopular`: non-junk items of b treated as junk by the heuristic.
    bpopular: std::collections::HashSet<char>,
    autojunk: bool,
    /// cached `get_matching_blocks` result (without the dummy sentinel)
    matching_blocks: Option<Vec<(usize, usize, usize)>>,
}

impl Default for SequenceMatcher {
    fn default() -> SequenceMatcher {
        SequenceMatcher::new()
    }
}

/// `Match(a, b, size)`.
pub type Match = (usize, usize, usize);

/// `_calculate_ratio(matches, length)`.
fn calculate_ratio(matches: usize, length: usize) -> f64 {
    if length != 0 {
        2.0 * matches as f64 / length as f64
    } else {
        1.0
    }
}

impl SequenceMatcher {
    /// `SequenceMatcher(None, '', '', autojunk=True)`.
    pub fn new() -> SequenceMatcher {
        SequenceMatcher {
            a: Vec::new(),
            b: Vec::new(),
            b2j: HashMap::new(),
            bpopular: std::collections::HashSet::new(),
            autojunk: true,
            matching_blocks: None,
        }
    }

    /// `set_seqs(a, b)`.
    pub fn set_seqs(&mut self, a: &str, b: &str) {
        self.set_seq1(a);
        self.set_seq2(b);
    }

    /// `set_seq1(a)`: cheap when only `a` changes.
    pub fn set_seq1(&mut self, a: &str) {
        let a: Vec<char> = a.chars().collect();
        if self.a == a {
            return;
        }
        self.a = a;
        self.matching_blocks = None;
    }

    /// `set_seq2(b)`: rebuilds `b2j` (the expensive side is cached).
    pub fn set_seq2(&mut self, b: &str) {
        let b: Vec<char> = b.chars().collect();
        if self.b == b {
            return;
        }
        self.b = b;
        self.matching_blocks = None;
        self.chain_b();
    }

    /// `SequenceMatcher._Sync::_chain_b` (the `__chain_b` method): build
    /// `b2j`, then purge junk (none — `isjunk` is None here) and popular
    /// elements.
    fn chain_b(&mut self) {
        self.b2j = HashMap::new();
        for (i, elt) in self.b.iter().enumerate() {
            self.b2j.entry(*elt).or_default().push(i);
        }
        // no user junk function (isjunk is None in every call site)
        self.bpopular = std::collections::HashSet::new();
        let n = self.b.len();
        if self.autojunk && n >= 200 {
            let ntest = n / 100 + 1;
            let popular: Vec<char> = self
                .b2j
                .iter()
                .filter(|(_, idxs)| idxs.len() > ntest)
                .map(|(elt, _)| *elt)
                .collect();
            self.bpopular.extend(popular.iter().copied());
            for elt in &popular {
                self.b2j.remove(elt);
            }
        }
    }

    /// `find_longest_match(alo, ahi, blo, bhi)`: the longest matching block,
    /// earliest in `a`, then earliest in `b`, extended over matching junk.
    pub fn find_longest_match(&self, alo: usize, ahi: usize, blo: usize, bhi: usize) -> Match {
        let (a, b) = (&self.a, &self.b);
        let isbjunk = |c: char| self.bpopular.contains(&c);
        let mut besti = alo;
        let mut bestj = blo;
        let mut bestsize = 0usize;
        // find longest junk-free match: during an iteration of the loop,
        // j2len[j] = length of longest junk-free match ending with a[i-1], b[j]
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut newj2len: HashMap<usize, usize> = HashMap::new();
            if let Some(indices) = self.b2j.get(&a[i]) {
                for &j in indices {
                    // a[i] matches b[j]
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    // Python keys the map with j-1, which is missing for j == 0
                    let k = j
                        .checked_sub(1)
                        .and_then(|prev| j2len.get(&prev))
                        .copied()
                        .unwrap_or(0)
                        + 1;
                    newj2len.insert(j, k);
                    if k > bestsize {
                        // (i + 1 - k avoids the usize underflow of i - k + 1
                        // when the match starts at the beginning)
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                }
            }
            j2len = newj2len;
        }

        // Extend the best by non-junk elements on each end. In particular,
        // "popular" non-junk elements aren't in b2j, which greatly speeds the
        // inner loop above, but also means "the best" match so far doesn't
        // contain any junk *or* popular non-junk elements.
        while besti > alo && bestj > blo && !isbjunk(b[bestj - 1]) && a[besti - 1] == b[bestj - 1] {
            besti -= 1;
            bestj -= 1;
            bestsize += 1;
        }
        while besti + bestsize < ahi
            && bestj + bestsize < bhi
            && !isbjunk(b[bestj + bestsize])
            && a[besti + bestsize] == b[bestj + bestsize]
        {
            bestsize += 1;
        }

        // Now that we have a wholly interesting match (albeit possibly
        // empty!), we may as well suck up the matching junk on each side of
        // it too.
        while besti > alo && bestj > blo && isbjunk(b[bestj - 1]) && a[besti - 1] == b[bestj - 1] {
            besti -= 1;
            bestj -= 1;
            bestsize += 1;
        }
        while besti + bestsize < ahi
            && bestj + bestsize < bhi
            && isbjunk(b[bestj + bestsize])
            && a[besti + bestsize] == b[bestj + bestsize]
        {
            bestsize += 1;
        }

        (besti, bestj, bestsize)
    }

    /// `get_matching_blocks()`: ascending, non-overlapping triples, followed
    /// by the `(len(a), len(b), 0)` sentinel (the sentinel is included, like
    /// the Python return value).
    pub fn get_matching_blocks(&mut self) -> Vec<Match> {
        if let Some(blocks) = &self.matching_blocks {
            let mut blocks = blocks.clone();
            blocks.push((self.a.len(), self.b.len(), 0));
            return blocks;
        }
        let la = self.a.len();
        let lb = self.b.len();

        // iterative form of the recursive algorithm (CPython keeps a queue)
        let mut queue: Vec<(usize, usize, usize, usize)> = vec![(0, la, 0, lb)];
        let mut matching_blocks: Vec<Match> = Vec::new();
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let x = self.find_longest_match(alo, ahi, blo, bhi);
            let (i, j, k) = x;
            if k != 0 {
                matching_blocks.push(x);
                if alo < i && blo < j {
                    queue.push((alo, i, blo, j));
                }
                if i + k < ahi && j + k < bhi {
                    queue.push((i + k, ahi, j + k, bhi));
                }
            }
        }
        matching_blocks.sort_unstable();

        // collapse adjacent equal blocks
        let mut i1 = 0;
        let mut j1 = 0;
        let mut k1 = 0;
        let mut non_adjacent: Vec<Match> = Vec::new();
        for &(i2, j2, k2) in &matching_blocks {
            if i1 + k1 == i2 && j1 + k1 == j2 {
                k1 += k2;
            } else {
                if k1 != 0 {
                    non_adjacent.push((i1, j1, k1));
                }
                i1 = i2;
                j1 = j2;
                k1 = k2;
            }
        }
        if k1 != 0 {
            non_adjacent.push((i1, j1, k1));
        }
        non_adjacent.push((la, lb, 0));

        let cached: Vec<Match> = non_adjacent[..non_adjacent.len() - 1].to_vec();
        self.matching_blocks = Some(cached.clone());
        non_adjacent
    }

    /// `ratio()`: 2.0 * matches / (len(a) + len(b)).
    pub fn ratio(&mut self) -> f64 {
        let matches: usize = self.get_matching_blocks().iter().map(|m| m.2).sum();
        calculate_ratio(matches, self.a.len() + self.b.len())
    }

    /// `quick_ratio()`: upper bound on ratio(), counting the cardinality of
    /// the multiset intersection of a and b.
    pub fn quick_ratio(&mut self) -> f64 {
        let mut fullbcount: HashMap<char, i64> = HashMap::new();
        for elt in &self.b {
            *fullbcount.entry(*elt).or_insert(0) += 1;
        }
        // avail[x] is the number of times x appears in 'b' less the number of
        // times we've seen it in 'a' so far
        let mut avail: HashMap<char, i64> = HashMap::new();
        let mut matches = 0usize;
        for elt in &self.a {
            let numb = match avail.get(elt) {
                Some(n) => *n,
                None => fullbcount.get(elt).copied().unwrap_or(0),
            };
            avail.insert(*elt, numb - 1);
            if numb > 0 {
                matches += 1;
            }
        }
        calculate_ratio(matches, self.a.len() + self.b.len())
    }

    /// `real_quick_ratio()`: upper bound on ratio() from the lengths only.
    pub fn real_quick_ratio(&self) -> f64 {
        let la = self.a.len();
        let lb = self.b.len();
        // can't have more matches than the number of elements in the shorter
        // sequence
        calculate_ratio(la.min(lb), la + lb)
    }
}

/// `difflib.get_close_matches(word, possibilities, n, cutoff)`: the best (no
/// more than n) matches among the possibilities, most similar first.
pub fn get_close_matches(
    word: &str,
    possibilities: impl IntoIterator<Item = String>,
    n: usize,
    cutoff: f64,
) -> Vec<String> {
    let mut result: Vec<(f64, String)> = Vec::new();
    let mut s = SequenceMatcher::new();
    s.set_seq2(word);
    for x in possibilities {
        s.set_seq1(&x);
        if s.real_quick_ratio() >= cutoff
            && s.quick_ratio() >= cutoff
            && s.ratio() >= cutoff
        {
            result.push((s.ratio(), x));
        }
    }

    // Move the best scorers to head of list (heapq._nlargest is equivalent to
    // sorted(..., reverse=True)[:n] on the (ratio, x) tuples).
    result.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.1.cmp(&a.1))
    });
    // Strip scores
    result.into_iter().take(n).map(|(_, x)| x).collect()
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values generated with CPython 3.13 difflib.
    #[test]
    fn test_get_close_matches_doctest() {
        assert_eq!(
            get_close_matches("appel", vec!["ape", "apple", "peach", "puppy"].into_iter().map(String::from), 3, 0.6),
            vec!["apple", "ape"]
        );
        assert_eq!(
            get_close_matches("wheel", vec!["while"].into_iter().map(String::from), 3, 0.6),
            vec!["while"]
        );
        assert_eq!(
            get_close_matches("Apple", vec!["while"].into_iter().map(String::from), 3, 0.6),
            Vec::<String>::new()
        );
        assert_eq!(
            get_close_matches("accept", vec!["except"].into_iter().map(String::from), 3, 0.6),
            vec!["except"]
        );
    }

    #[test]
    fn test_ratio_doctest() {
        let mut s = SequenceMatcher::new();
        s.set_seqs("abcd", "bcde");
        assert_eq!(s.ratio(), 0.75);
        assert_eq!(s.quick_ratio(), 0.75);
        assert_eq!(s.real_quick_ratio(), 1.0);
    }

    #[test]
    fn test_find_longest_match_doctest() {
        let mut s = SequenceMatcher::new();
        s.set_seqs(" abcd", "abcd abcd");
        assert_eq!(s.find_longest_match(0, 5, 0, 9), (0, 4, 5));

        let mut s = SequenceMatcher::new();
        s.set_seqs("ab", "c");
        assert_eq!(s.find_longest_match(0, 2, 0, 1), (0, 0, 0));
    }

    #[test]
    fn test_matching_blocks_doctest() {
        let mut s = SequenceMatcher::new();
        s.set_seqs("abxcd", "abcd");
        assert_eq!(s.get_matching_blocks(), vec![(0, 0, 2), (3, 2, 2), (5, 4, 0)]);
    }

    /// The exact values StoredTranslations.written matches against
    /// (translate.py:735 uses cutoff=0.9, translate.py:739 uses cutoff=0).
    #[test]
    fn test_close_matches_for_term_migration() {
        // 'Hella World' vs 'Hello World' (typo fix): 2*10 matches over
        // 11+11 chars -> 0.909 >= 0.9, the migration cutoff passes
        let mut s = SequenceMatcher::new();
        s.set_seqs("Hella World", "Hello World");
        assert!(s.ratio() >= 0.9);
        // get_close_matches with cutoff 0 always returns the best match
        let best = get_close_matches(
            "<div>Hella World</div>",
            vec!["<div>Hello World</div>".to_string()],
            1,
            0.0,
        );
        assert_eq!(best, vec!["<div>Hello World</div>"]);
    }
}
