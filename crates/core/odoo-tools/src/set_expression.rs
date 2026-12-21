//! Port of `odoo/tools/set_expression.py` (unit: tools-d).
//!
//! [`SetDefinitions`], [`Union`], [`Inter`] and [`Leaf`] implement set
//! expressions as unions of intersections of named sets (or their complement).
//!
//! Python uses `ast.literal_eval` in `from_key` to parse the expression keys
//! (tuples of tuples of `(id, negative)` pairs, like `((1, False), (2, True))`);
//! the same little literal grammar is parsed by the `literal_eval` helper here.
//!
//! Deviations (details in the status file):
//! * Python's leaves are shared mutable objects (the `inverse` cache, the
//!   `subsets`/`supersets` sets aliased between a leaf and its inverse); here
//!   `Leaf::invert` returns a fresh leaf with copied sets, and the negative
//!   comparisons are resolved directly instead of through the inverse cache;
//! * the `__leaves` dict is keyed by int and str in Python; here leaves are
//!   keyed by id and a separate `refs` index maps names to ids;
//! * `LeafId` ordering is total (`Id < '*' < Unknown`, Unknowns by string) —
//!   Python would raise `TypeError` sorting mixed ids;
//! * `Union.__bool__` (which raises `NotImplementedError` in Python) is not
//!   ported.

use std::collections::{BTreeSet, HashSet};
use std::fmt;

use indexmap::IndexMap;
use odoo::prelude::*;

// ---------------------------------------------------------------------------
// Leaf ids
// ---------------------------------------------------------------------------

/// `LeafIdType` (set_expression.py:618): a set id, the universal-set marker
/// `'*'`, or an `UnknownId` (behaving as strictly greater than any other id).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LeafId {
    Id(i64),
    Star,
    Unknown(String),
}

/// `leaf.key`: `(leaf_id, negative)` — the identity of a leaf.
pub type LeafKey = (LeafId, bool);

/// Python repr of a string (quote choice like Python's `repr`).
fn py_str_repr(s: &str) -> String {
    if !s.contains('\'') {
        return format!("'{s}'");
    }
    if !s.contains('"') {
        return format!("\"{s}\"");
    }
    let mut out = String::from("'");
    for c in s.chars() {
        if c == '\'' {
            out.push_str("\\'");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// The repr of a leaf id, as it appears in the `key` of a Union.
fn leaf_id_repr(id: &LeafId) -> String {
    match id {
        LeafId::Id(value) => value.to_string(),
        LeafId::Star => "'*'".to_string(),
        LeafId::Unknown(value) => py_str_repr(value),
    }
}

// ---------------------------------------------------------------------------
// Leaf
// ---------------------------------------------------------------------------

/// Port of `Leaf` (set_expression.py:536): a named set or its complement.
#[derive(Debug, Clone)]
pub struct Leaf {
    pub id: LeafId,
    pub ref_: String,
    pub negative: bool,
    /// all the leaf ids that are <= self (the leaf itself included)
    pub subsets: BTreeSet<LeafId>,
    /// all the leaf ids that are >= self (the leaf itself included)
    pub supersets: BTreeSet<LeafId>,
    /// all the leaf ids disjoint from self
    pub disjoints: BTreeSet<LeafId>,
}

impl PartialEq for Leaf {
    /// `__eq__` (set_expression.py:579): leaves compare by their key.
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
impl Eq for Leaf {}

impl Leaf {
    pub fn new(id: LeafId, ref_: String) -> Leaf {
        Leaf {
            subsets: BTreeSet::from([id.clone()]),
            supersets: BTreeSet::from([id.clone()]),
            id,
            ref_,
            negative: false,
            disjoints: BTreeSet::new(),
        }
    }

    /// `leaf.key`: `(leaf_id, negative)`.
    pub fn key(&self) -> LeafKey {
        (self.id.clone(), self.negative)
    }

    /// `__invert__` (set_expression.py:553): the complement of the leaf, with
    /// the same relation sets. Python caches and shares the inverse; here a
    /// fresh leaf with copied sets is returned (the sets are never mutated
    /// after the definitions are built, so the behaviour is the same).
    pub fn invert(&self) -> Leaf {
        Leaf {
            id: self.id.clone(),
            ref_: self.ref_.clone(),
            negative: !self.negative,
            subsets: self.subsets.clone(),
            supersets: self.supersets.clone(),
            disjoints: self.disjoints.clone(),
        }
    }

    /// `is_empty` (set_expression.py:562): the complement of the universal set.
    pub fn is_empty(&self) -> bool {
        self.ref_ == "*" && self.negative
    }

    /// `is_universal` (set_expression.py:565): the universal set.
    pub fn is_universal(&self) -> bool {
        self.ref_ == "*" && !self.negative
    }

    /// `isdisjoint` (set_expression.py:568).
    pub fn isdisjoint(&self, other: &Leaf) -> bool {
        if self.negative {
            other.le(&self.invert())
        } else if other.negative {
            self.le(&other.invert())
        } else {
            other.disjoints.contains(&self.id)
        }
    }

    /// `matches` (set_expression.py:576).
    pub fn matches(&self, user_group_ids: &HashSet<i64>) -> bool {
        if self.negative {
            !self.id_in(user_group_ids)
        } else {
            self.id_in(user_group_ids)
        }
    }

    /// Membership of the leaf id in a set of plain integer ids.
    fn id_in(&self, ids: &HashSet<i64>) -> bool {
        match &self.id {
            LeafId::Id(value) => ids.contains(value),
            _ => false,
        }
    }

    /// `__le__` (set_expression.py:582). The negative-vs-negative case is
    /// resolved directly (Python recurses through the cached inverses, which
    /// ends up comparing `other.positive <= self.positive`).
    pub fn le(&self, other: &Leaf) -> bool {
        if self.is_empty() || other.is_universal() {
            return true;
        }
        if self.is_universal() || other.is_empty() {
            return false;
        }
        if self.negative {
            other.negative && other.invert().le(&self.invert())
        } else if other.negative {
            other.disjoints.contains(&self.id)
        } else {
            other.subsets.contains(&self.id)
        }
    }

    /// `__lt__` (set_expression.py:594).
    pub fn lt(&self, other: &Leaf) -> bool {
        self != other && self.le(other)
    }
}

impl fmt::Display for Leaf {
    /// The `leaf_to_str` helper of `Union.__str__`: `~ref` for complements,
    /// with the reference quoted like Python's repr.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            write!(f, "~{}", py_str_repr(&self.ref_))
        } else {
            write!(f, "{}", py_str_repr(&self.ref_))
        }
    }
}

/// The universal leaf `Leaf('*')` (module constant `UNIVERSAL_LEAF`).
pub fn universal_leaf() -> Leaf {
    Leaf::new(LeafId::Star, "*".to_string())
}

/// `EMPTY_LEAF = ~UNIVERSAL_LEAF`.
pub fn empty_leaf() -> Leaf {
    universal_leaf().invert()
}

// ---------------------------------------------------------------------------
// Inter
// ---------------------------------------------------------------------------

/// Port of `Inter` (set_expression.py:443): an intersection of named sets or
/// their complement.
#[derive(Debug, Clone)]
pub struct Inter {
    /// sorted by leaf key
    pub leaves: Vec<Leaf>,
    pub key: Vec<LeafKey>,
}

impl PartialEq for Inter {
    /// `__eq__` (set_expression.py:520): inters compare by their key.
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl Eq for Inter {}

impl Inter {
    /// `Inter(leaves, optimal=False)`.
    pub fn new(leaves: impl IntoIterator<Item = Leaf>, optimal: bool) -> Inter {
        let items: Vec<Leaf> = leaves.into_iter().collect();
        let mut leaves =
            if !items.is_empty() && !optimal { Inter::combine(Vec::new(), items) } else { items };
        leaves.sort_by_key(Leaf::key);
        let key: Vec<LeafKey> = leaves.iter().map(Leaf::key).collect();
        Inter { leaves, key }
    }

    /// `__combine` (set_expression.py:456): combine an existing intersection of
    /// leaves with extra leaves.
    fn combine(result: Vec<Leaf>, leaves_to_add: impl IntoIterator<Item = Leaf>) -> Vec<Leaf> {
        let mut result = result;
        for leaf_to_add in leaves_to_add {
            let mut handled = false;
            let mut disjoint = false;
            for index in 0..result.len() {
                let leaf = &result[index];
                if leaf.isdisjoint(&leaf_to_add) {
                    // leaf & leaf_to_add = empty
                    disjoint = true;
                    break;
                }
                if leaf.le(&leaf_to_add) {
                    // leaf & leaf_to_add = leaf
                    handled = true;
                    break;
                }
                if leaf_to_add.le(leaf) {
                    // leaf & leaf_to_add = leaf_to_add
                    result[index] = leaf_to_add.clone();
                    handled = true;
                    break;
                }
            }
            if disjoint {
                return vec![empty_leaf()];
            }
            if !handled && !leaf_to_add.is_universal() {
                result.push(leaf_to_add);
            }
        }
        result
    }

    /// `is_empty` (set_expression.py:473).
    pub fn is_empty(&self) -> bool {
        self.leaves.iter().any(Leaf::is_empty)
    }

    /// `is_universal` (set_expression.py:476): an empty intersection is the
    /// universal set.
    pub fn is_universal(&self) -> bool {
        self.leaves.is_empty()
    }

    /// `matches` (set_expression.py:480).
    pub fn matches(&self, user_group_ids: &HashSet<i64>) -> bool {
        self.leaves.iter().all(|leaf| leaf.matches(user_group_ids))
    }

    /// `_union_merge` (set_expression.py:483): the union of `self` with
    /// another intersection, if it can be represented as an intersection;
    /// `None` otherwise.
    pub fn union_merge(&self, other: &Inter) -> Option<Inter> {
        // the following covers cases like (A & B) | A -> A
        if self.is_universal() || other.le(self) {
            return Some(self.clone());
        }
        if self.le(other) {
            return Some(other.clone());
        }

        // combine complementary parts: (A & ~B) | (A & B) -> A
        if self.leaves.len() == other.leaves.len() {
            let mut opposite_index: Option<usize> = None;
            // we use the property that the leaves are ordered
            for index in 0..self.leaves.len() {
                let self_leaf = &self.leaves[index];
                let other_leaf = &other.leaves[index];
                if self_leaf.id != other_leaf.id {
                    return None;
                }
                if self_leaf.negative != other_leaf.negative {
                    if opposite_index.is_some() {
                        return None; // we already have two opposite leaves
                    }
                    opposite_index = Some(index);
                }
            }
            if let Some(opposite_index) = opposite_index {
                let mut leaves = self.leaves.clone();
                leaves.remove(opposite_index);
                return Some(Inter::new(leaves, true));
            }
        }
        None
    }

    /// `__and__` (set_expression.py:510).
    pub fn intersection(&self, other: &Inter) -> Inter {
        if self.is_empty() || other.is_empty() {
            return empty_inter();
        }
        if self.is_universal() {
            return other.clone();
        }
        if other.is_universal() {
            return self.clone();
        }
        let leaves = Inter::combine(self.leaves.clone(), other.leaves.clone());
        Inter::new(leaves, true)
    }

    /// `__le__` (set_expression.py:523).
    pub fn le(&self, other: &Inter) -> bool {
        self.key == other.key
            || other.leaves.iter().all(|other_leaf| self.leaves.iter().any(|self_leaf| self_leaf.le(other_leaf)))
    }

    /// `__lt__` (set_expression.py:529).
    pub fn lt(&self, other: &Inter) -> bool {
        self != other && self.le(other)
    }

    /// The `inter_to_str` helper of `Union.__str__`.
    fn to_string_wrapped(&self, wrapped: bool) -> String {
        if self.leaves.is_empty() {
            return "*".to_string();
        }
        let joined = self.leaves.iter().map(ToString::to_string).collect::<Vec<_>>().join(" & ");
        if wrapped && self.leaves.len() > 1 {
            format!("({joined})")
        } else {
            joined
        }
    }
}

impl fmt::Display for Inter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_string_wrapped(false))
    }
}

/// `EMPTY_INTER = Inter([EMPTY_LEAF])`.
pub fn empty_inter() -> Inter {
    Inter::new(vec![empty_leaf()], true)
}

/// `UNIVERSAL_INTER = Inter()`.
pub fn universal_inter() -> Inter {
    Inter::new(Vec::new(), true)
}

/// The key of an inter as a repr string, like Python's tuple repr.
fn inter_key_repr(key: &[LeafKey]) -> String {
    let items: Vec<String> = key
        .iter()
        .map(|(id, negative)| format!("({}, {})", leaf_id_repr(id), if *negative { "True" } else { "False" }))
        .collect();
    tuple_repr(&items)
}

/// Python `repr(tuple(items))`: `(a,)` for one element, `(a, b)` otherwise,
/// `()` when empty.
fn tuple_repr(items: &[String]) -> String {
    match items.len() {
        0 => "()".to_string(),
        1 => format!("({},)", items[0]),
        _ => format!("({})", items.join(", ")),
    }
}

// ---------------------------------------------------------------------------
// Union
// ---------------------------------------------------------------------------

/// Port of `Union` (set_expression.py:271): a union of intersections of named
/// sets or their complement.
#[derive(Debug, Clone)]
pub struct Union {
    inters: Vec<Inter>,
    key: String,
}

impl PartialEq for Union {
    /// `__eq__` (set_expression.py:398): unions compare by their key.
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl Eq for Union {}

impl std::hash::Hash for Union {
    /// `__hash__` (set_expression.py:439): the hash of the key.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}

impl Union {
    /// `Union(inters, optimal=False)`. Python also precomputes `__hash =
    /// hash(__key)`; the `Hash` implementation here hashes the key on demand.
    pub fn new(inters: impl IntoIterator<Item = Inter>, optimal: bool) -> Union {
        let items: Vec<Inter> = inters.into_iter().collect();
        let mut inters =
            if !items.is_empty() && !optimal { Union::combine(Vec::new(), items) } else { items };
        inters.sort_by_key(|inter| inter.key.clone());
        let key_items: Vec<String> = inters.iter().map(|inter| inter_key_repr(&inter.key)).collect();
        let key = tuple_repr(&key_items);
        Union { inters, key }
    }

    /// `__combine` (set_expression.py:287): combine an existing union of
    /// intersections with extra intersections.
    fn combine(inters: Vec<Inter>, inters_to_add: impl IntoIterator<Item = Inter>) -> Vec<Inter> {
        let mut result = inters;
        let mut todo: Vec<Inter> = inters_to_add.into_iter().collect();
        while let Some(inter_to_add) = todo.pop() {
            if inter_to_add.is_universal() {
                return vec![universal_inter()];
            }
            if inter_to_add.is_empty() {
                continue;
            }

            let mut merged_index: Option<usize> = None;
            for (index, inter) in result.iter().enumerate() {
                if let Some(merged) = inter.union_merge(&inter_to_add) {
                    merged_index = Some(index);
                    todo.push(merged);
                    break;
                }
            }
            match merged_index {
                Some(index) => {
                    result.remove(index);
                }
                None => result.push(inter_to_add),
            }
        }
        result
    }

    /// The `key` property (set_expression.py:283): a unique identifier for the
    /// expression.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// `is_empty` (set_expression.py:310).
    pub fn is_empty(&self) -> bool {
        self.inters.is_empty()
    }

    /// `is_universal` (set_expression.py:314).
    pub fn is_universal(&self) -> bool {
        self.inters.iter().any(Inter::is_universal)
    }

    /// `invert_intersect` (set_expression.py:318): the inverse operation of
    /// intersection (a sort of factorization) such that
    /// `self == result & factor`.
    pub fn invert_intersect(&self, factor: &Union) -> Option<Union> {
        if factor == self {
            return Some(universal_union());
        }

        let rfactor = factor.invert();
        if rfactor.is_empty() || rfactor.is_universal() {
            return None;
        }
        let rself = self.invert();

        let inters: Vec<Inter> = rself.inters.iter().filter(|inter| !rfactor.inters.contains(inter)).cloned().collect();
        if rself.inters.len() - inters.len() != rfactor.inters.len() {
            // not possible to invert the intersection
            return None;
        }

        let rself_value = Union::new(inters, false);
        Some(rself_value.invert())
    }

    /// `__and__` (set_expression.py:339).
    pub fn intersection(&self, other: &Union) -> Union {
        if self.is_universal() {
            return other.clone();
        }
        if other.is_universal() {
            return self.clone();
        }
        if self.is_empty() || other.is_empty() {
            return empty_union();
        }
        if self == other {
            return self.clone();
        }
        let pairs = self
            .inters
            .iter()
            .flat_map(|self_inter| other.inters.iter().map(move |other_inter| self_inter.intersection(other_inter)))
            .collect::<Vec<_>>();
        Union::new(pairs, false)
    }

    /// `__or__` (set_expression.py:355).
    pub fn union(&self, other: &Union) -> Union {
        if self.is_empty() {
            return other.clone();
        }
        if other.is_empty() {
            return self.clone();
        }
        if self.is_universal() || other.is_universal() {
            return universal_union();
        }
        if self == other {
            return self.clone();
        }
        let inters = Union::combine(self.inters.clone(), other.inters.clone());
        Union::new(inters, true)
    }

    /// `__invert__` (set_expression.py:368): De Morgan's laws.
    pub fn invert(&self) -> Union {
        if self.is_empty() {
            return universal_union();
        }
        if self.is_universal() {
            return empty_union();
        }

        // ~(A & B) = ~A | ~B
        let inverses_of_inters: Vec<Union> = self
            .inters
            .iter()
            .map(|inter| Union::new(inter.leaves.iter().map(Leaf::invert).map(|leaf| Inter::new(vec![leaf], true)), true))
            .collect();
        let mut result = inverses_of_inters[0].clone();
        // ~(A | B) = ~A & ~B
        for inverse in &inverses_of_inters[1..] {
            result = result.intersection(inverse);
        }
        result
    }

    /// `matches` (set_expression.py:387): whether the given group ids are
    /// included in `self`.
    pub fn matches(&self, user_group_ids: &[i64]) -> bool {
        if self.is_empty() || user_group_ids.is_empty() {
            return false;
        }
        if self.is_universal() {
            return true;
        }
        let user_group_ids: HashSet<i64> = user_group_ids.iter().copied().collect();
        self.inters.iter().any(|inter| inter.matches(&user_group_ids))
    }

    /// `__le__` (set_expression.py:401): whether `self` is a subset of `other`.
    pub fn le(&self, other: &Union) -> bool {
        if self.key == other.key {
            return true;
        }
        if self.is_universal() || other.is_empty() {
            return false;
        }
        if other.is_universal() || self.is_empty() {
            return true;
        }
        self.inters
            .iter()
            .all(|self_inter| other.inters.iter().any(|other_inter| self_inter.le(other_inter)))
    }

    /// `__lt__` (set_expression.py:415).
    pub fn lt(&self, other: &Union) -> bool {
        self != other && self.le(other)
    }

    /// All the intersections of the union (Python accesses `union._Union__inters`).
    pub fn inters(&self) -> &[Inter] {
        &self.inters
    }
}

impl fmt::Display for Union {
    /// `__str__` (set_expression.py:418): an intersection-union representation
    /// using user-readable references, e.g.
    /// `('base.group_user' & 'base.group_multi_company') | 'base.group_public'`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("~*");
        }
        let wrapped = self.inters.len() > 1;
        let parts: Vec<String> = self.inters.iter().map(|inter| inter.to_string_wrapped(wrapped)).collect();
        f.write_str(&parts.join(" | "))
    }
}

/// `EMPTY_UNION = Union()`.
pub fn empty_union() -> Union {
    Union::new(Vec::new(), true)
}

/// `UNIVERSAL_UNION = Union([UNIVERSAL_INTER])`.
pub fn universal_union() -> Union {
    Union::new(vec![universal_inter()], true)
}

// ---------------------------------------------------------------------------
// SetDefinitions
// ---------------------------------------------------------------------------

/// Port of `SetDefinitions` (set_expression.py:11): a collection of set
/// definitions, where each set is defined by an id, a name, its supersets, and
/// the sets that are disjoint with it. Used as a factory to create set
/// expressions.
///
/// Python keys its leaves by int id *and* by str reference in one dict; here
/// the leaves are keyed by id and a `refs` index maps the references.
#[derive(Debug, Clone, Default)]
pub struct SetDefinitions {
    leaves: IndexMap<LeafId, Leaf>,
    refs: IndexMap<String, LeafId>,
}

/// `info.get(key)` as a string.
fn info_str(info: &Object, key: &str) -> Option<String> {
    info.get(key).and_then(Value::as_str).map(str::to_string)
}

/// `info.get("refs")` as a list of names (Python `info.get('refs', ())`).
fn info_refs(info: &Object) -> Vec<String> {
    info.get("refs")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// `info.get(key)` as a list of set ids (Python `info.get(key, ())`).
fn info_ids(info: &Object, key: &str) -> Vec<i64> {
    info.get(key)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

impl SetDefinitions {
    /// `__init__` (set_expression.py:40): `definitions` maps each set id to a
    /// dict with optional keys `"ref"` (the set's name), `"refs"` (multiple
    /// aliases), `"supersets"` (a collection of set ids) and `"disjoints"`.
    /// dict with optional keys `"ref"` (the set's name), `"refs"` (multiple
    /// aliases), `"supersets"` (a collection of set ids) and `"disjoints"`.
    pub fn new(definitions: &IndexMap<i64, Object>) -> OdooResult<SetDefinitions> {
        let mut this = SetDefinitions::default();

        for (&leaf_id, info) in definitions {
            let ref_ = info_str(info, "ref")
                .or_else(|| info_refs(info).into_iter().next())
                .unwrap_or_else(|| leaf_id.to_string());
            if ref_ == "*" {
                return Err(OdooError::internal("The set reference '*' is reserved for the universal set."));
            }
            let leaf = Leaf::new(LeafId::Id(leaf_id), ref_.clone());
            this.leaves.insert(LeafId::Id(leaf_id), leaf);
            this.refs.insert(ref_.clone(), LeafId::Id(leaf_id));
            for extra_ref in info_refs(info) {
                if extra_ref == "*" {
                    return Err(OdooError::internal("The set reference '*' is reserved for the universal set."));
                }
                this.refs.insert(extra_ref, LeafId::Id(leaf_id));
            }
        }

        // compute transitive closure of subsets and supersets
        for (leaf_id, info) in definitions {
            for greater_id in info_ids(info, "supersets") {
                // transitive closure: smaller_ids <= leaf_id <= greater_id <= greater_ids
                let smaller_ids: Vec<LeafId> = this
                    .leaves
                    .get(&LeafId::Id(*leaf_id))
                    .ok_or_else(|| OdooError::internal(format!("unknown set id {leaf_id}")))?
                    .subsets
                    .iter()
                    .cloned()
                    .collect();
                let greater_ids: Vec<LeafId> = this
                    .leaves
                    .get(&LeafId::Id(greater_id))
                    .ok_or_else(|| OdooError::internal(format!("unknown superset id {greater_id}")))?
                    .supersets
                    .iter()
                    .cloned()
                    .collect();
                for smaller_id in &smaller_ids {
                    let supersets = &mut this.leaves.get_mut(smaller_id).expect("leaf exists").supersets;
                    supersets.extend(greater_ids.iter().cloned());
                }
                for greater_id in &greater_ids {
                    let subsets = &mut this.leaves.get_mut(greater_id).expect("leaf exists").subsets;
                    subsets.extend(smaller_ids.iter().cloned());
                }
            }
        }

        // compute transitive closure of disjoint relation
        for (leaf_id, info) in definitions {
            for distinct_id in info_ids(info, "disjoints") {
                // all subsets[leaf_id] are disjoint from all subsets[distinct_id]
                let left_ids: Vec<LeafId> = this.leaves.get(&LeafId::Id(*leaf_id)).expect("leaf exists").subsets.iter().cloned().collect();
                let right_ids: Vec<LeafId> = this
                    .leaves
                    .get(&LeafId::Id(distinct_id))
                    .ok_or_else(|| OdooError::internal(format!("unknown disjoint id {distinct_id}")))?
                    .subsets
                    .iter()
                    .cloned()
                    .collect();
                for left_id in &left_ids {
                    let disjoints = &mut this.leaves.get_mut(left_id).expect("leaf exists").disjoints;
                    disjoints.extend(right_ids.iter().cloned());
                }
                for right_id in &right_ids {
                    let disjoints = &mut this.leaves.get_mut(right_id).expect("leaf exists").disjoints;
                    disjoints.extend(left_ids.iter().cloned());
                }
            }
        }

        Ok(this)
    }

    /// The `empty` property (set_expression.py:96).
    pub fn empty(&self) -> Union {
        empty_union()
    }

    /// The `universe` property (set_expression.py:100).
    pub fn universe(&self) -> Union {
        universal_union()
    }

    /// `parse` (set_expression.py:104): return the set expression corresponding
    /// to `refs`, a comma-separated list of set references optionally preceded
    /// by `!` (negative item). The result is a union between the positive items
    /// each intersected with every negative item
    /// (e.g. `base.group_user,base.group_portal,!base.group_system`).
    pub fn parse(&self, refs: &str, raise_if_not_found: bool) -> OdooResult<Union> {
        let mut positives: Vec<Leaf> = Vec::new();
        let mut negatives: Vec<Leaf> = Vec::new();
        for xmlid in refs.split(',') {
            if let Some(stripped) = xmlid.strip_prefix('!') {
                negatives.push(self.get_leaf(stripped, raise_if_not_found)?.invert());
            } else {
                positives.push(self.get_leaf(xmlid, raise_if_not_found)?);
            }
        }

        if !positives.is_empty() {
            let inters: Vec<Inter> = positives
                .into_iter()
                .map(|leaf| {
                    let mut leaves = vec![leaf];
                    leaves.extend(negatives.iter().cloned());
                    Inter::new(leaves, false)
                })
                .collect();
            Ok(Union::new(inters, false))
        } else {
            Ok(Union::new(vec![Inter::new(negatives, false)], false))
        }
    }

    /// `from_ids` (set_expression.py:126): return the set expression
    /// corresponding to the given set ids.
    pub fn from_ids(&self, ids: &[i64], keep_subsets: bool) -> OdooResult<Union> {
        let mut ids: Vec<i64> = ids.to_vec();
        if keep_subsets {
            let id_set: HashSet<i64> = ids.iter().copied().collect();
            ids.retain(|leaf_id| {
                let leaf = self.leaves.get(&LeafId::Id(*leaf_id)).expect("leaf exists");
                // drop ids having a strict subset in the list
                !leaf.subsets.iter().any(|sub_id| sub_id != &LeafId::Id(*leaf_id) && matches!(sub_id, LeafId::Id(value) if id_set.contains(value)))
            });
        }
        let inters = ids
            .iter()
            .map(|leaf_id| {
                let leaf = self
                    .leaves
                    .get(&LeafId::Id(*leaf_id))
                    .ok_or_else(|| OdooError::internal(format!("unknown set id {leaf_id}")))?
                    .clone();
                Ok::<_, OdooError>(Inter::new(vec![leaf], false))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Union::new(inters, false))
    }

    /// `from_key` (set_expression.py:133): return the set expression
    /// corresponding to the given key, the literal of a `Union.key`
    /// (e.g. `((1, False), (2, True)), ((3, False),)`), parsed by
    /// [`literal_eval`] instead of Python's `ast.literal_eval`.
    pub fn from_key(&self, key: &str) -> OdooResult<Union> {
        let parsed = literal_eval(key)?;
        let Literal::Tuple(inter_literals) = parsed else {
            return Err(OdooError::internal(format!("invalid set expression key: {key:?}")));
        };
        let mut inters = Vec::new();
        for inter_literal in inter_literals {
            let Literal::Tuple(pairs) = inter_literal else {
                return Err(OdooError::internal(format!("invalid set expression key: {key:?}")));
            };
            let mut leaves = Vec::new();
            for pair in pairs {
                let Literal::Tuple(pair_items) = pair else {
                    return Err(OdooError::internal(format!("invalid set expression key: {key:?}")));
                };
                let [leaf_id_literal, Literal::Bool(negative)] = &pair_items[..] else {
                    return Err(OdooError::internal(format!("invalid set expression key: {key:?}")));
                };
                let leaf = self.get_leaf_for_key(leaf_id_literal)?;
                leaves.push(if *negative { leaf.invert() } else { leaf });
            }
            inters.push(Inter::new(leaves, true));
        }
        Ok(Union::new(inters, true))
    }

    /// `get_id` (set_expression.py:146): return a set id from its reference, or
    /// `None` if it does not exist.
    pub fn get_id(&self, ref_: &str) -> Option<LeafId> {
        if ref_ == "*" {
            return Some(LeafId::Star);
        }
        self.refs.get(ref_).cloned()
    }

    /// `__get_leaf` (set_expression.py:153): the leaf for a reference (a name).
    fn get_leaf(&self, reference: &str, raise_if_not_found: bool) -> OdooResult<Leaf> {
        if reference == "*" {
            return Ok(universal_leaf());
        }
        if let Some(leaf_id) = self.refs.get(reference) {
            return Ok(self.leaves.get(leaf_id).expect("ref points to a leaf").clone());
        }
        if !raise_if_not_found {
            return Ok(Leaf::new(LeafId::Unknown(reference.to_string()), reference.to_string()));
        }
        Err(OdooError::internal(format!("KeyError: {reference:?}")))
    }

    /// `__get_leaf` for a key literal, which may be an int id or a name, with
    /// `raise_if_not_found=False` semantics.
    fn get_leaf_for_key(&self, leaf_id: &Literal) -> OdooResult<Leaf> {
        match leaf_id {
            Literal::Int(id) => Ok(self
                .leaves
                .get(&LeafId::Id(*id))
                .cloned()
                .unwrap_or_else(|| Leaf::new(LeafId::Unknown(id.to_string()), id.to_string()))),
            Literal::Str(name) => self.get_leaf(name, false),
            _ => Err(OdooError::internal("invalid set expression key: leaf id must be an int or a string")),
        }
    }

    /// `get_all_ids` (set_expression.py:164): all the ids known in the
    /// definition.
    pub fn get_all_ids(&self) -> Vec<i64> {
        self.leaves
            .keys()
            .filter_map(|id| match id {
                LeafId::Id(value) => Some(*value),
                _ => None,
            })
            .collect()
    }

    /// `get_superset_ids` (set_expression.py:168): the supersets matching the
    /// provided list of ids.
    pub fn get_superset_ids(&self, ids: &[i64]) -> Vec<i64> {
        let mut result = BTreeSet::new();
        for id in ids {
            if let Some(leaf) = self.leaves.get(&LeafId::Id(*id)) {
                for sup_id in &leaf.supersets {
                    if sup_id != &LeafId::Id(*id) {
                        if let LeafId::Id(value) = sup_id {
                            result.insert(*value);
                        }
                    }
                }
            }
        }
        result.into_iter().collect()
    }

    /// `get_subset_ids` (set_expression.py:182): the subsets matching the
    /// provided list of ids.
    pub fn get_subset_ids(&self, ids: &[i64]) -> Vec<i64> {
        let mut result = BTreeSet::new();
        for id in ids {
            if let Some(leaf) = self.leaves.get(&LeafId::Id(*id)) {
                for sub_id in &leaf.subsets {
                    if sub_id != &LeafId::Id(*id) {
                        if let LeafId::Id(value) = sub_id {
                            result.insert(*value);
                        }
                    }
                }
            }
        }
        result.into_iter().collect()
    }

    /// `get_disjoint_ids` (set_expression.py:196): the disjoint sets matching
    /// the provided list of ids.
    pub fn get_disjoint_ids(&self, ids: &[i64]) -> Vec<i64> {
        let mut result = BTreeSet::new();
        for id in ids {
            if let Some(leaf) = self.leaves.get(&LeafId::Id(*id)) {
                for disjoint_id in &leaf.disjoints {
                    if let LeafId::Id(value) = disjoint_id {
                        result.insert(*value);
                    }
                }
            }
        }
        result.into_iter().collect()
    }
}

// ---------------------------------------------------------------------------
// ast.literal_eval for the key grammar
// ---------------------------------------------------------------------------

/// A parsed Python literal (the subset that can appear in a `Union.key`).
#[derive(Debug, Clone, PartialEq)]
enum Literal {
    Int(i64),
    Str(String),
    Bool(bool),
    None,
    Tuple(Vec<Literal>),
}

/// `ast.literal_eval` restricted to the grammar of `Union.key` strings:
/// tuples (parenthesized or implicit), integers, strings, `True`/`False` and
/// `None`. Size-limited like the patched `ast.literal_eval`
/// (`odoo/_monkeypatches/ast.py`).
fn literal_eval(source: &str) -> OdooResult<Literal> {
    crate::_monkeypatches::ast::check_size(source)?;
    let mut parser = LiteralParser { chars: source.chars().collect(), pos: 0 };
    let first = parser.parse_value()?;
    parser.skip_whitespace();
    if parser.peek().is_none() {
        return Ok(first);
    }
    // an implicit top-level tuple: `((1, False),), ((5, False),)`
    let mut items = vec![first];
    while parser.peek() == Some(',') {
        parser.pos += 1;
        parser.skip_whitespace();
        if parser.peek().is_none() {
            break; // trailing comma
        }
        items.push(parser.parse_value()?);
        parser.skip_whitespace();
    }
    if parser.peek().is_some() {
        return Err(OdooError::internal(format!("invalid literal: {source:?}")));
    }
    Ok(Literal::Tuple(items))
}

struct LiteralParser {
    chars: Vec<char>,
    pos: usize,
}

impl LiteralParser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, expected: char) -> OdooResult<()> {
        match self.peek() {
            Some(c) if c == expected => {
                self.pos += 1;
                Ok(())
            }
            _ => Err(OdooError::internal(format!("invalid literal: expected {expected:?}"))),
        }
    }

    fn parse_value(&mut self) -> OdooResult<Literal> {
        self.skip_whitespace();
        match self.peek() {
            Some('(') => self.parse_tuple(),
            Some(quote @ '\'') | Some(quote @ '"') => Ok(Literal::Str(self.parse_string(quote)?)),
            Some(c) if c == '-' || c == '+' || c.is_ascii_digit() => self.parse_int(),
            Some('T') => self.parse_keyword("True", Literal::Bool(true)),
            Some('F') => self.parse_keyword("False", Literal::Bool(false)),
            Some('N') => self.parse_keyword("None", Literal::None),
            _ => Err(OdooError::internal("invalid literal")),
        }
    }

    fn parse_tuple(&mut self) -> OdooResult<Literal> {
        self.expect('(')?;
        let mut items = Vec::new();
        loop {
            self.skip_whitespace();
            if self.peek() == Some(')') {
                self.pos += 1;
                break;
            }
            items.push(self.parse_value()?);
            self.skip_whitespace();
            match self.peek() {
                Some(',') => self.pos += 1, // trailing comma handled at the top
                Some(')') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(OdooError::internal("invalid literal: expected ',' or ')'")),
            }
        }
        Ok(Literal::Tuple(items))
    }

    fn parse_keyword(&mut self, keyword: &str, value: Literal) -> OdooResult<Literal> {
        if self.chars[self.pos..].starts_with(&keyword.chars().collect::<Vec<_>>()) {
            self.pos += keyword.chars().count();
            Ok(value)
        } else {
            Err(OdooError::internal("invalid literal"))
        }
    }

    fn parse_int(&mut self) -> OdooResult<Literal> {
        let start = self.pos;
        if matches!(self.peek(), Some('+') | Some('-')) {
            self.pos += 1;
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(OdooError::internal("invalid literal: expected digits"));
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        text.parse::<i64>()
            .map(Literal::Int)
            .map_err(|_| OdooError::internal("invalid literal: int out of range"))
    }

    fn parse_string(&mut self, quote: char) -> OdooResult<String> {
        self.pos += 1; // the opening quote
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err(OdooError::internal("invalid literal: unterminated string")),
                Some(c) if c == quote => {
                    self.pos += 1;
                    break;
                }
                Some('\\') => {
                    self.pos += 1;
                    let escaped = self.peek().ok_or_else(|| OdooError::internal("invalid literal: unterminated escape"))?;
                    self.pos += 1;
                    match escaped {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        '0' => out.push('\0'),
                        'x' => out.push(self.parse_hex(2)?),
                        'u' => out.push(self.parse_hex(4)?),
                        'U' => out.push(self.parse_hex(8)?),
                        // \', \", \\ and unknown escapes keep the character
                        other => out.push(other),
                    }
                }
                Some(c) => {
                    out.push(c);
                    self.pos += 1;
                }
            }
        }
        Ok(out)
    }

    /// `\xHH`, `\uHHHH`, `\UHHHHHHHH` — `digits` hexadecimal digits → char.
    fn parse_hex(&mut self, digits: usize) -> OdooResult<char> {
        let mut value: u32 = 0;
        for _ in 0..digits {
            let c = self.peek().ok_or_else(|| OdooError::internal("invalid literal: unterminated escape"))?;
            let digit = c.to_digit(16).ok_or_else(|| OdooError::internal("invalid literal: bad escape"))?;
            value = value * 16 + digit;
            self.pos += 1;
        }
        char::from_u32(value).ok_or_else(|| OdooError::internal("invalid literal: bad escape"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The definitions from the class docstring of `SetDefinitions`:
    /// N, Z, Q, R, I (imaginary), C (complex) and R\Q.
    fn number_definitions() -> SetDefinitions {
        let mut defs: IndexMap<i64, Object> = IndexMap::new();
        defs.insert(1, vals!({"ref": "N", "supersets": v!([2])}));
        defs.insert(2, vals!({"ref": "Z", "supersets": v!([3])}));
        defs.insert(3, vals!({"ref": "Q", "supersets": v!([4])}));
        defs.insert(4, vals!({"ref": "R", "supersets": v!([6])}));
        defs.insert(5, vals!({"ref": "I", "supersets": v!([6]), "disjoints": v!([4])}));
        defs.insert(6, vals!({"ref": "C"}));
        defs.insert(7, vals!({"ref": "R\\Q", "supersets": v!([4])}));
        SetDefinitions::new(&defs).unwrap()
    }

    #[test]
    fn docstring_example_relations() {
        let defs = number_definitions();
        // "The supersets of Q (id 3) is R and C with ids [4, 6]"
        assert_eq!(defs.get_superset_ids(&[3]), vec![4, 6]);
        // "The subsets of Q (id 3) is Z and N with ids [1, 2]"
        assert_eq!(defs.get_subset_ids(&[3]), vec![1, 2]);
        // "The disjoint set of Q (id 3) is R\Q and I with ids [7, 5]" — the
        // docstring comment of the Python source; the computed closure only
        // derives I ⊥ R (see the test below)
        assert_eq!(defs.get_disjoint_ids(&[3]), vec![5]);
        // transitive closure reaches C from N
        assert_eq!(defs.get_superset_ids(&[1]), vec![2, 3, 4, 6]);
        assert_eq!(defs.get_subset_ids(&[6]), vec![1, 2, 3, 4, 5, 7]);
        // the disjoint closure reaches all subsets of R from I
        assert_eq!(defs.get_disjoint_ids(&[5]), vec![1, 2, 3, 4, 7]);
        // Q only gets I: the I ⊥ R pair propagates I to every subset of R,
        // but Q and R\Q are never related by this closure
        assert_eq!(defs.get_disjoint_ids(&[3]), vec![5]);
        assert_eq!(defs.get_all_ids(), vec![1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(defs.get_id("Q"), Some(LeafId::Id(3)));
        assert_eq!(defs.get_id("nope"), None);
        assert_eq!(defs.get_id("*"), Some(LeafId::Star));
    }

    #[test]
    fn reserved_star_reference() {
        let mut defs: IndexMap<i64, Object> = IndexMap::new();
        defs.insert(1, vals!({"ref": "*", "supersets": v!([2])}));
        assert!(SetDefinitions::new(&defs).is_err());
    }

    #[test]
    fn parse_matches_groups() {
        let defs = number_definitions();
        let n = defs.parse("N", true).unwrap();
        assert!(n.matches(&[1]));
        assert!(!n.matches(&[2]));
        assert!(!n.matches(&[]));
        // union of positives: N ⊆ Z, so N is absorbed into Z by __combine
        // (like Python; the model assumes group membership propagates to
        // supersets, so a user in N also carries Z)
        let nz = defs.parse("N,Z", true).unwrap();
        assert_eq!(nz, defs.parse("Z", true).unwrap());
        assert!(!nz.matches(&[1]));
        assert!(nz.matches(&[2]));
        assert!(!nz.matches(&[3]));
        // a negative item intersects every positive item
        let not_n = defs.parse("!N", true).unwrap();
        assert!(not_n.matches(&[2]));
        assert!(not_n.matches(&[5]));
        assert!(!not_n.matches(&[1]));
        // positives with negatives
        let both = defs.parse("Z,!N", true).unwrap();
        assert!(both.matches(&[2]));
        assert!(!both.matches(&[1]));
        // unknown refs
        assert!(defs.parse("nope", false).is_ok());
        assert!(defs.parse("nope", true).is_err());
        let unknown = defs.parse("nope", false).unwrap();
        assert!(!unknown.matches(&[1]));
        // the universal set
        let universe = defs.parse("*", true).unwrap();
        assert!(universe.is_universal());
        assert!(universe.matches(&[42]));
    }

    #[test]
    fn from_ids_and_keep_subsets() {
        let defs = number_definitions();
        // N is absorbed into Z by __combine (N ⊆ Z), like Python
        let expr = defs.from_ids(&[1, 2], false).unwrap();
        assert_eq!(expr, defs.parse("Z", true).unwrap());
        // keep_subsets drops ids having a strict subset in the list — the
        // least specific id survives: N ⊂ Z keeps N (used to store minimal keys)
        let expr = defs.from_ids(&[1, 2], true).unwrap();
        assert_eq!(expr, defs.parse("N", true).unwrap());
        // without any subset relation, both ids are kept
        let expr = defs.from_ids(&[1, 5], false).unwrap();
        assert!(expr.matches(&[1]));
        assert!(expr.matches(&[5]));
        // an unknown id is an error
        assert!(defs.from_ids(&[42], false).is_err());
    }

    #[test]
    fn boolean_algebra() {
        let defs = number_definitions();
        let n = defs.parse("N", true).unwrap();
        let z = defs.parse("Z", true).unwrap();
        // N ⊆ Z, so N & Z = N and N | Z = Z
        assert_eq!(n.intersection(&z), n);
        assert_eq!(n.union(&z), z);
        assert!(n.lt(&z));
        assert!(z.le(&z));
        // complement
        let not_n = n.invert();
        assert!(not_n.matches(&[2]));
        assert!(!not_n.matches(&[1]));
        // ~N | N matches everything (though it is not structurally universal:
        // like Python, no merge rule collapses a leaf with its complement)
        let got = not_n.union(&n);
        assert!(got.matches(&[1]));
        assert!(got.matches(&[2]));
        // ~N & N = empty
        assert!(not_n.intersection(&n).is_empty());
        // ~~N = N
        assert_eq!(not_n.invert(), n);
        // De Morgan: ~(N & Z) matches like ~N | ~Z
        let nz = n.intersection(&z);
        let de_morgan = nz.invert();
        let expanded = n.invert().union(&z.invert());
        for ids in [&vec![1i64], &vec![2], &vec![3], &vec![5]] {
            assert_eq!(de_morgan.matches(ids), expanded.matches(ids));
        }
        // ~* and *
        assert_eq!(empty_union().invert(), universal_union());
        assert_eq!(empty_union().to_string(), "~*");
        assert_eq!(universal_union().to_string(), "*");
    }

    #[test]
    fn union_merge_and_display() {
        let defs = number_definitions();
        // (N & ~Q) | (N & Q) = N
        let n = defs.parse("N", true).unwrap();
        let q = defs.parse("Q", true).unwrap();
        let n_and_not_q = n.intersection(&q.invert());
        let n_and_q = n.intersection(&q);
        let merged = n_and_not_q.union(&n_and_q);
        assert_eq!(merged, n);
        assert_eq!(n.to_string(), "'N'");
        // N is absorbed into Z (N ⊆ Z)
        assert_eq!(defs.parse("N,Z", true).unwrap().to_string(), "'Z'");
        // a single-inter union is not wrapped
        assert_eq!(defs.parse("Z,!N", true).unwrap().to_string(), "~'N' & 'Z'");
        let empty = empty_union();
        assert!(empty.is_empty());
        assert!(!empty.matches(&[1]));
    }

    #[test]
    fn key_round_trip() {
        let defs = number_definitions();
        for refs in ["N", "N,Z", "!N", "Z,!N", "*", "I,!R"] {
            let expr = defs.parse(refs, true).unwrap();
            let key = expr.key().to_string();
            let parsed = defs.from_key(&key).unwrap();
            assert_eq!(expr, parsed, "key {key:?} did not round trip");
            for ids in [&vec![1i64], &vec![2], &vec![5], &vec![1, 2, 5], &vec![], &vec![6]] {
                assert_eq!(expr.matches(ids), parsed.matches(ids), "key {key:?} mismatch on {ids:?}");
            }
        }
        // the key of a single-leaf inter has Python's trailing comma
        let key = defs.parse("N", true).unwrap().key().to_string();
        assert_eq!(key, "(((1, False),),)");
        assert_eq!(defs.from_key(&key).unwrap(), defs.parse("N", true).unwrap());
        // from_key with unknown ids keeps them unknown; an UnknownId never
        // matches a plain integer id list (str != int in Python)
        let unknown = defs.from_key("(((99, False),),)").unwrap();
        assert!(!unknown.matches(&[99]));
        assert!(!defs.parse("nope", false).unwrap().matches(&[99]));
    }

    #[test]
    fn from_key_matches_python_semantics() {
        let defs = number_definitions();
        // (((1, False),),): N — union of one inter of one leaf
        let expr = defs.from_key("(((1, False),),)").unwrap();
        assert!(expr.matches(&[1]));
        assert!(!expr.matches(&[2]));
        // (((1, False), (2, True)),): N & ~Z — optimal=True keeps the raw
        // leaves without simplification (like Python), so even though N ⊆ Z
        // makes it unsatisfiable for the model, it is not marked empty
        let expr = defs.from_key("(((1, False), (2, True)),)").unwrap();
        assert!(!expr.is_empty());
        assert!(expr.matches(&[1]));
        assert!(!expr.matches(&[2]));
        // (((1, False), (5, True)),): N & ~I — not empty
        let expr = defs.from_key("(((1, False), (5, True)),)").unwrap();
        assert!(expr.matches(&[1]));
        assert!(!expr.matches(&[5]));
        // (((2, False), (5, True)),): Z & ~I
        let expr = defs.from_key("(((2, False), (5, True)),)").unwrap();
        assert!(expr.matches(&[2]));
        assert!(!expr.matches(&[1]));
        // multiple inters
        let expr = defs.from_key("(((1, False),), ((5, False),))").unwrap();
        assert!(expr.matches(&[1]));
        assert!(expr.matches(&[5]));
        // a two-level literal is not a union key (Python: unpacking TypeError)
        assert!(defs.from_key("((1, False),)").is_err());
        // invalid keys
        assert!(defs.from_key("(1, False)").is_err());
        assert!(defs.from_key("nonsense").is_err());
        assert!(defs.from_key("").is_err());
    }

    #[test]
    fn literal_eval_grammar() {
        assert_eq!(
            literal_eval("((1, False),)").unwrap(),
            Literal::Tuple(vec![Literal::Tuple(vec![Literal::Int(1), Literal::Bool(false)])])
        );
        assert_eq!(
            literal_eval("((1, False), (2, True))").unwrap(),
            Literal::Tuple(vec![
                Literal::Tuple(vec![Literal::Int(1), Literal::Bool(false)]),
                Literal::Tuple(vec![Literal::Int(2), Literal::Bool(true)]),
            ])
        );
        assert_eq!(literal_eval("()").unwrap(), Literal::Tuple(vec![]));
        assert_eq!(literal_eval("((),)").unwrap(), Literal::Tuple(vec![Literal::Tuple(vec![])]));
        assert_eq!(
            literal_eval("(((1, False),),)").unwrap(),
            Literal::Tuple(vec![Literal::Tuple(vec![Literal::Tuple(vec![Literal::Int(1), Literal::Bool(false)])])])
        );
        assert_eq!(literal_eval("  ( ( 1 , False ) , )  ").unwrap(), literal_eval("((1, False),)").unwrap());
        assert_eq!(literal_eval("None").unwrap(), Literal::None);
        // implicit top-level tuple: each element is a 1-tuple of a pair
        assert_eq!(
            literal_eval("((3, False),), ((4, True),)").unwrap(),
            Literal::Tuple(vec![
                Literal::Tuple(vec![Literal::Tuple(vec![Literal::Int(3), Literal::Bool(false)])]),
                Literal::Tuple(vec![Literal::Tuple(vec![Literal::Int(4), Literal::Bool(true)])]),
            ])
        );
        // strings and escapes
        assert_eq!(literal_eval("('a b', False)").unwrap(), Literal::Tuple(vec![Literal::Str("a b".into()), Literal::Bool(false)]));
        assert_eq!(literal_eval(r"('a\'b', True)").unwrap(), Literal::Tuple(vec![Literal::Str("a'b".into()), Literal::Bool(true)]));
        assert_eq!(literal_eval(r"('\u00e9', True)").unwrap(), Literal::Tuple(vec![Literal::Str("é".into()), Literal::Bool(true)]));
        // errors
        assert!(literal_eval("(1,) extra").is_err());
        assert!(literal_eval("(1, )").is_ok());
        assert!(literal_eval("(1,").is_err());
        assert!(literal_eval("(1)").is_ok());
        assert!(literal_eval("(x)").is_err());
    }
}
