//! Port of `odoo/orm/utils.py` (unit: orm-domain).
//!
//! Small helpers of the ORM (`check_object_name`, `check_pg_name`,
//! `parse_field_expr`, `expand_ids`), its regular expressions, the
//! `_read_group` granularity tables, the `SQL_OPERATORS`, and the reversible
//! id sequences the ORM stores in `records._prefetch_ids`
//! ([`PrefetchRelational`], [`OriginIds`], [`PrefetchUnion`], [`Reversed`],
//! [`Prefetch`], [`ReversibleComparator`]).
//!
//! Python iterates those prefetch objects lazily, consulting the field cache
//! at each iteration; the port keeps that timing by materializing a snapshot
//! of the sequence at call time (`iter()` / `reversed()` return a `Vec`, like
//! `iter(x)` / `reversed(x)` consumed once).

use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::fmt;
use std::fmt::Debug;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

// The odoo-tools dependency: `odoo_tools` is an extern crate in the real crate
// (see crates/core/odoo-orm/Cargo.toml); the unit scratch crate provides it as
// a module instead, and the porting unit's lib.rs re-exports it as
// `crate::odoo_tools` so that this import works in both builds.
#[allow(unused_imports)]

use crate::identifiers::Id;

use odoo_tools::misc::{freehash, unique};
use odoo_tools::sql::SQL;

pub static REGEX_ALPHANUMERIC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9_]+$").unwrap());
pub static REGEX_OBJECT_NAME: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-z0-9_.]+$").unwrap());
pub static REGEX_PG_NAME: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z_][a-z0-9_$]*$").unwrap());
/// Match private methods, to prevent their remote invocation.
pub static REGEX_PRIVATE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(_.*|init)$").unwrap());

/// The types handled as collections (`COLLECTION_TYPES = (list, tuple,
/// AbstractSet)`): `isinstance(value, COLLECTION_TYPES)` on a dynamic `Value`
/// (`Value` has no set variant; sets arrive as arrays).
pub fn is_collection(value: &Value) -> bool {
    matches!(value, Value::Array(_) | Value::Tuple(_))
}

/// The hard-coded super-user id (a.k.a. root user, or OdooBot).
pub const SUPERUSER_ID: i64 = 1;

/// The `dateutil.relativedelta.relativedelta` of a time granularity.
pub use odoo_tools::date_utils::RelativeDelta;

/// `_read_group` stuff: the time granularities of a date/datetime groupby,
/// mapped to their relativedelta (`READ_GROUP_TIME_GRANULARITY`).
pub static READ_GROUP_TIME_GRANULARITY: Lazy<IndexMap<&'static str, RelativeDelta>> = Lazy::new(|| {
    IndexMap::from([
        ("hour", RelativeDelta::hours(1)),
        ("day", RelativeDelta::days(1)),
        ("week", RelativeDelta::days(7)),
        ("month", RelativeDelta::months(1)),
        ("quarter", RelativeDelta::months(3)),
        ("year", RelativeDelta::years(1)),
    ])
});

/// The number granularities, mapped to the SQL `date_part` part
/// (`READ_GROUP_NUMBER_GRANULARITY`). ISO week number, because anything else
/// than ISO is nonsense.
pub static READ_GROUP_NUMBER_GRANULARITY: Lazy<IndexMap<&'static str, &'static str>> = Lazy::new(|| {
    IndexMap::from([
        ("year_number", "year"),
        ("quarter_number", "quarter"),
        ("month_number", "month"),
        ("iso_week_number", "week"),
        ("day_of_year", "doy"),
        ("day_of_month", "day"),
        ("day_of_week", "dow"),
        ("hour_number", "hour"),
        ("minute_number", "minute"),
        ("second_number", "second"),
    ])
});

/// One entry of [`READ_GROUP_ALL_TIME_GRANULARITY`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadGroupGranularity {
    /// A `date_trunc` granularity, advanced by the relativedelta.
    Time(RelativeDelta),
    /// A `date_part` part name.
    Number(&'static str),
}

/// `READ_GROUP_ALL_TIME_GRANULARITY = READ_GROUP_TIME_GRANULARITY |
/// READ_GROUP_NUMBER_GRANULARITY`, time granularities first.
pub static READ_GROUP_ALL_TIME_GRANULARITY: Lazy<IndexMap<&'static str, ReadGroupGranularity>> = Lazy::new(|| {
    READ_GROUP_TIME_GRANULARITY
        .iter()
        .map(|(k, v)| (*k, ReadGroupGranularity::Time(v.clone())))
        .chain(READ_GROUP_NUMBER_GRANULARITY.iter().map(|(k, v)| (*k, ReadGroupGranularity::Number(v))))
        .collect()
});

/// SQL operators with spaces around them; hardcoded to avoid changing SQL
/// injection linting (`SQL_OPERATORS`).
pub static SQL_OPERATORS: Lazy<IndexMap<&'static str, SQL>> = Lazy::new(|| {
    [
        ("=", " = "),
        ("!=", " != "),
        ("in", " IN "),
        ("not in", " NOT IN "),
        ("<", " < "),
        (">", " > "),
        ("<=", " <= "),
        (">=", " >= "),
        ("like", " LIKE "),
        ("ilike", " ILIKE "),
        ("=like", " LIKE "),
        ("=ilike", " ILIKE "),
        ("not like", " NOT LIKE "),
        ("not ilike", " NOT ILIKE "),
        ("not =like", " NOT LIKE "),
        ("not =ilike", " NOT ILIKE "),
    ]
    .into_iter()
    .map(|(op, sql)| (op, SQL::new(sql).unwrap()))
    .collect()
});

/// Check if the given name is a valid model name.
///
/// The _name attribute in osv and osv_memory object is subject to some
/// restrictions. This function returns True or False whether the given name
/// is allowed or not.
///
/// TODO: this is an approximation. The goal in this approximation is to
/// disallow uppercase characters (in some places, we quote table/column names
/// and in other not, which leads to this kind of errors:
/// `psycopg2.ProgrammingError: relation "xxx" does not exist`).
///
/// The same restriction should apply to both osv and osv_memory objects for
/// consistency.
pub fn check_object_name(name: &str) -> bool {
    REGEX_OBJECT_NAME.is_match(name)
}

/// Check whether the given name is a valid PostgreSQL identifier name.
///
/// # Errors
///
/// `ValidationError` when the name has invalid characters, or is longer than
/// PostgreSQL's 63-byte identifier limit.
pub fn check_pg_name(name: &str) -> OdooResult<()> {
    if !REGEX_PG_NAME.is_match(name) {
        return Err(OdooError::validation(format!(
            "Invalid characters in table name {}",
            Value::from(name).py_repr()
        )));
    }
    if name.chars().count() > 63 {
        return Err(OdooError::validation(format!("Table name {} is too long", Value::from(name).py_repr())));
    }
    Ok(())
}

/// Split a field expression into its field name and the property path that
/// follows the first dot: `"partner_id.name"` gives
/// `("partner_id", Some("name"))`, `"name"` gives `("name", None)`.
///
/// Returns `None` where Python raises `ValueError` (an empty field name).
pub fn parse_field_expr(field_expr: &str) -> Option<(String, Option<String>)> {
    let (field_expr, property_name) = match field_expr.find('.') {
        Some(property_index) => (&field_expr[..property_index], Some(field_expr[property_index + 1..].to_string())),
        None => (field_expr, None),
    };
    if field_expr.is_empty() {
        return None; // Python: raise ValueError(f"Invalid field expression {field_expr!r}")
    }
    Some((field_expr.to_string(), property_name))
}

/// Return an iterator of unique ids from the concatenation of ``id0`` and
/// ``ids``, and of the same kind (all real or all new). (Python's generator
/// pulls ``ids`` lazily; the port collects the source eagerly — every call
/// site consumes the result completely.)
pub fn expand_ids<I: PrefetchId>(id0: I, ids: impl IntoIterator<Item = I>) -> ExpandIds<I> {
    let kind = id0.is_truthy();
    let mut seen = HashSet::new();
    seen.insert(id0.clone());
    ExpandIds { first: Some(id0), ids: ids.into_iter().collect::<Vec<_>>().into_iter(), seen, kind }
}

/// The iterator of [`expand_ids`].
pub struct ExpandIds<I: PrefetchId> {
    first: Option<I>,
    ids: std::vec::IntoIter<I>,
    seen: HashSet<I>,
    kind: bool,
}

impl<I: PrefetchId> Iterator for ExpandIds<I> {
    type Item = I;

    fn next(&mut self) -> Option<I> {
        if let Some(id0) = self.first.take() {
            return Some(id0);
        }
        loop {
            let id_ = self.ids.next()?;
            if !self.seen.contains(&id_) && id_.is_truthy() == self.kind {
                self.seen.insert(id_.clone());
                return Some(id_);
            }
        }
    }
}

/// The record-id kinds the prefetch code handles (Python `IdType = int |
/// NewId | str`; the port has [`Id`]): identity (`Eq` + `Hash`), Python
/// truthiness (`bool(id_)`), and the origin id of new ids (`id_.origin`).
pub trait PrefetchId: Clone + Debug + Eq + Hash + Send + Sync + 'static {
    /// `bool(id_)`: a new id is falsy, as is a database id `0`.
    fn is_truthy(&self) -> bool;

    /// `id_.origin`: the actual id of a new id, `None` otherwise.
    fn origin(&self) -> Option<i64>;

    /// Wrap an actual id into this kind: [`Id::Db`] for `Id`, the value
    /// itself for `i64`.
    fn from_origin(origin: i64) -> Self;
}

impl PrefetchId for Id {
    fn is_truthy(&self) -> bool {
        match self {
            Id::Db(id) => *id != 0,
            Id::New(_) => false,
        }
    }

    fn origin(&self) -> Option<i64> {
        match self {
            Id::Db(_) => None,
            Id::New(new_id) => new_id.origin(),
        }
    }

    fn from_origin(origin: i64) -> Self {
        Id::Db(origin)
    }
}

impl PrefetchId for i64 {
    fn is_truthy(&self) -> bool {
        *self != 0
    }

    fn origin(&self) -> Option<i64> {
        None
    }

    fn from_origin(origin: i64) -> Self {
        origin
    }
}

//
// The value of records._prefetch_ids must be iterable and reversible
//

/// The cached value of one record for a relational field, as the prefetch
/// reads it out of `field._get_cache(env)`.
#[derive(Clone, Debug)]
pub enum RelationalCache<I: PrefetchId> {
    /// many2one: the comodel id (`None` = the field is not set — Python
    /// caches `None`, which `field_cache.get(id)` cannot tell apart from a
    /// missing entry, so both are skipped).
    Many2one(Option<I>),
    /// one2many / many2many: the ids of the related records (an empty list is
    /// skipped, like any falsy cached value).
    Many(Vec<I>),
}

/// A snapshot of a relational field's cache (`field._get_cache(env)`): the
/// cached value of every record for that field. An empty snapshot means the
/// field has no cached value at all (Python: `not field_cache`).
pub type FieldCacheSnapshot<I> = IndexMap<I, RelationalCache<I>>;

/// `field._get_cache(env)`, re-evaluated at each iteration: the Python
/// prefetch object keeps the environment alive and looks the mapping up
/// lazily; the port clones a snapshot of the cache at iteration time instead.
pub type FieldCacheGetter<I> = Arc<dyn Fn() -> FieldCacheSnapshot<I> + Send + Sync>;

/// The identity of a relational field as the prefetch objects see it
/// (`self._field`): fields are compared and hashed by identity (`is` in
/// Python) and read for nothing but their type name. `fields.rs` (unit
/// orm-core) wraps its field definitions in a type implementing this, with
/// one `Arc` per field for the whole life of the registry.
pub trait PrefetchField: Send + Sync + 'static {
    /// `field.type`: `'many2one'`, `'one2many'`, `'many2many'`, ...
    fn field_type(&self) -> &'static str;
}

/// A prefetch object for the values of a relational field
/// (`Prefetch.relational(field, records, fallback=())`): yields, for the
/// records' prefetch ids, the comodel ids present in the field's cache —
/// falling back to ``fallback`` when the field has no cached value at all.
#[derive(Clone)]
pub struct PrefetchRelational<I: PrefetchId> {
    /// The identity of the field (`self._field`).
    field: Arc<dyn PrefetchField>,
    /// The prefetch ids of the records (`self._records._prefetch_ids`).
    records: Box<Prefetch<I>>,
    /// Yielded when the field has no cached value at all (`self._fallback`).
    fallback: Box<Prefetch<I>>,
    /// The cache lookup, re-evaluated at each iteration.
    get_cache: FieldCacheGetter<I>,
}

impl<I: PrefetchId> fmt::Debug for PrefetchRelational<I> {
    /// The cache accessor is opaque; only the field type, records and
    /// fallback are shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrefetchRelational")
            .field("field", &self.field.field_type())
            .field("records", &self.records)
            .field("fallback", &self.fallback)
            .finish_non_exhaustive()
    }
}

impl<I: PrefetchId> PrefetchRelational<I> {
    /// `PrefetchRelational(field, records, fallback)`: the cache accessor
    /// stands for `field._get_cache(env)` (see [`FieldCacheGetter`]); the
    /// default fallback is [`Prefetch::empty`].
    pub fn new(
        field: Arc<dyn PrefetchField>,
        records: Prefetch<I>,
        fallback: Prefetch<I>,
        get_cache: FieldCacheGetter<I>,
    ) -> Self {
        Self { field, records: Box::new(records), fallback: Box::new(fallback), get_cache }
    }

    /// The field identity (`self._field`), for comparisons and hashing.
    pub fn field(&self) -> &Arc<dyn PrefetchField> {
        &self.field
    }

    /// `__iter__`: the comodel ids in the cache for the records' prefetch
    /// ids, or ``fallback`` when the field has nothing cached.
    pub fn iter(&self) -> Vec<I> {
        let cache = (self.get_cache)();
        if cache.is_empty() {
            return self.fallback.iter();
        }
        let mut ids = Vec::new();
        if self.field.field_type() == "many2one" {
            for id_ in self.records.iter() {
                if let Some(RelationalCache::Many2one(Some(coid))) = cache.get(&id_) {
                    ids.push(coid.clone());
                }
            }
        } else {
            for id_ in unique(self.records.iter()) {
                if let Some(RelationalCache::Many(coids)) = cache.get(&id_) {
                    ids.extend(coids.iter().cloned());
                }
            }
        }
        ids
    }

    /// `__reversed__`: the same ids, from the reversed records' prefetch ids.
    pub fn reversed(&self) -> Vec<I> {
        let cache = (self.get_cache)();
        if cache.is_empty() {
            return self.fallback.reversed();
        }
        let mut ids = Vec::new();
        if self.field.field_type() == "many2one" {
            for id_ in self.records.reversed() {
                if let Some(RelationalCache::Many2one(Some(coid))) = cache.get(&id_) {
                    ids.push(coid.clone());
                }
            }
        } else {
            for id_ in unique(self.records.reversed()) {
                if let Some(RelationalCache::Many(coids)) = cache.get(&id_) {
                    ids.extend(coids.iter().cloned());
                }
            }
        }
        ids
    }

    /// `__hash__`: `hash(field) ^ freehash(records._prefetch_ids)` — the
    /// field identity is the address of its `Arc`.
    pub fn py_hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        (Arc::as_ptr(&self.field) as *const u8 as usize).hash(&mut hasher);
        hasher.finish() ^ self.records.py_hash()
    }
}

/// `__eq__`: the same field (`is`) and the same records' prefetch ids.
impl<I: PrefetchId> PartialEq for PrefetchRelational<I> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.field, &other.field) && self.records == other.records
    }
}
impl<I: PrefetchId> Eq for PrefetchRelational<I> {}

/// A reversible iterable returning the origin ids of a collection of ``ids``
/// (`Prefetch.origin`). Actual ids are returned as is, and ids without
/// origin are not returned.
#[derive(Clone, Debug)]
pub struct OriginIds<I: PrefetchId> {
    /// The wrapped ids (`self.ids`).
    pub ids: Box<Prefetch<I>>,
}

impl<I: PrefetchId> OriginIds<I> {
    /// `OriginIds(ids)`: wraps any prefetch sequence.
    pub fn new(ids: Prefetch<I>) -> Self {
        Self { ids: Box::new(ids) }
    }

    /// `OriginIds(tuple(ids))`: the common case of wrapping plain ids.
    pub fn from_ids(ids: impl IntoIterator<Item = I>) -> Self {
        Self::new(Prefetch::Seq(ids.into_iter().collect()))
    }

    /// `__iter__`: `id_ or id_.origin`, keeping the truthy results. (Python
    /// crashes on a real id `0` — `0.origin` raises — where the port skips
    /// it; ids are never `0` in practice.)
    pub fn iter(&self) -> Vec<I> {
        self.ids
            .iter()
            .into_iter()
            .filter_map(|id_| {
                let origin = if id_.is_truthy() { id_ } else { I::from_origin(id_.origin()?) };
                origin.is_truthy().then_some(origin)
            })
            .collect()
    }

    /// `__reversed__`: the origin ids, from the reversed collection.
    pub fn reversed(&self) -> Vec<I> {
        self.ids
            .reversed()
            .into_iter()
            .filter_map(|id_| {
                let origin = if id_.is_truthy() { id_ } else { I::from_origin(id_.origin()?) };
                origin.is_truthy().then_some(origin)
            })
            .collect()
    }

    /// `__hash__`: `freehash(self.ids) ^ 1`.
    pub fn py_hash(&self) -> u64 {
        self.ids.py_hash() ^ 1
    }
}

/// `__eq__`: `isinstance(other, OriginIds) and self.ids == other.ids`.
impl<I: PrefetchId> PartialEq for OriginIds<I> {
    fn eq(&self, other: &Self) -> bool {
        self.ids == other.ids
    }
}
impl<I: PrefetchId> Eq for OriginIds<I> {}

/// A prefetch object for the concatenation/union of recordsets
/// (`PrefetchUnion(*prefetches)`).
///
/// Python compares two of them by identity (no `__eq__`); the port keeps
/// that: the `Arc` built by [`PrefetchUnion::new`] is the identity, shared by
/// clones of the same union.
#[derive(Clone, Debug)]
pub struct PrefetchUnion<I: PrefetchId> {
    /// The concatenated prefetches (`self._prefetches`).
    inner: Arc<Vec<Prefetch<I>>>,
}

impl<I: PrefetchId> PrefetchUnion<I> {
    /// `PrefetchUnion(*prefetches)`.
    pub fn new(prefetches: Vec<Prefetch<I>>) -> Self {
        Self { inner: Arc::new(prefetches) }
    }

    /// The concatenated prefetches (`self._prefetches`).
    pub fn prefetches(&self) -> &[Prefetch<I>] {
        &self.inner
    }

    /// `__iter__`: the concatenation of the prefetches.
    pub fn iter(&self) -> Vec<I> {
        self.inner.iter().flat_map(|p| p.iter()).collect()
    }

    /// `__reversed__`: the concatenation of the reversed prefetches.
    pub fn reversed(&self) -> Vec<I> {
        self.inner.iter().rev().flat_map(|p| p.reversed()).collect()
    }

    /// The default object hash: the identity of the instance.
    pub fn py_hash(&self) -> u64 {
        Arc::as_ptr(&self.inner) as *const u8 as usize as u64
    }
}

/// Python defines no `__eq__`: identity of the object.
impl<I: PrefetchId> PartialEq for PrefetchUnion<I> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}
impl<I: PrefetchId> Eq for PrefetchUnion<I> {}

/// `tools.ReversedIterable(prefetch)` — `models.py` wraps a prefetch with it
/// to iterate it backwards (`sorted(..., reverse=...)` keeps the recordset's
/// prefetch reversible). `iter()` gives the reversed view and `reversed()`
/// the forward one. Like [`PrefetchUnion`], instances compare by identity.
#[derive(Clone, Debug)]
pub struct Reversed<I: PrefetchId> {
    inner: Arc<Prefetch<I>>,
}

impl<I: PrefetchId> Reversed<I> {
    /// `ReversedIterable(iterable)`.
    pub fn new(inner: Prefetch<I>) -> Self {
        Self { inner: Arc::new(inner) }
    }

    /// `__iter__`: the reversed view.
    pub fn iter(&self) -> Vec<I> {
        self.inner.reversed()
    }

    /// `__reversed__`: the forward view.
    pub fn reversed(&self) -> Vec<I> {
        self.inner.iter()
    }

    /// The default object hash: the identity of the instance.
    pub fn py_hash(&self) -> u64 {
        Arc::as_ptr(&self.inner) as *const u8 as usize as u64
    }
}

/// Python defines no `__eq__`: identity of the object.
impl<I: PrefetchId> PartialEq for Reversed<I> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}
impl<I: PrefetchId> Eq for Reversed<I> {}

/// The id sequence the ORM stores in `records._prefetch_ids` (Python's
/// `Reversible[IdType]`): one of the prefetch objects of this module, or a
/// plain in-memory sequence (Python: the tuples/lists that flow through).
/// `Prefetch` is also the namespace of the Python class: [`Prefetch::union`]
/// is `Prefetch.union()`, [`Prefetch::origin`] is `Prefetch.origin`,
/// [`Prefetch::relational`] is `Prefetch.relational`.
#[derive(Clone, Debug)]
pub enum Prefetch<I: PrefetchId> {
    /// A materialized sequence of ids (Python: a tuple or list of ids).
    Seq(Vec<I>),
    /// `Prefetch.relational(field, records, fallback)`.
    Relational(PrefetchRelational<I>),
    /// `Prefetch.origin(ids)`.
    Origin(OriginIds<I>),
    /// `Prefetch.union(...)`.
    Union(PrefetchUnion<I>),
    /// `tools.ReversedIterable(...)`.
    Reversed(Reversed<I>),
}

impl<I: PrefetchId> Prefetch<I> {
    /// An empty sequence (Python: `()`, the default ``fallback`` and the
    /// result of `Prefetch.union()` without arguments).
    pub fn empty() -> Self {
        Prefetch::Seq(Vec::new())
    }

    /// A sequence from any iterator of ids.
    pub fn seq(ids: impl IntoIterator<Item = I>) -> Self {
        Prefetch::Seq(ids.into_iter().collect())
    }

    /// `Prefetch.relational(field, records, fallback=())`; the cache
    /// accessor stands for `field._get_cache(env)` (see [`FieldCacheGetter`]).
    pub fn relational(
        field: Arc<dyn PrefetchField>,
        records: Prefetch<I>,
        fallback: Prefetch<I>,
        get_cache: FieldCacheGetter<I>,
    ) -> Prefetch<I> {
        Prefetch::Relational(PrefetchRelational::new(field, records, fallback, get_cache))
    }

    /// `Prefetch.origin(ids)`.
    pub fn origin(ids: Prefetch<I>) -> Prefetch<I> {
        Prefetch::Origin(OriginIds::new(ids))
    }

    /// The field identity of a [`Prefetch::Relational`]
    /// (`PrefetchRelational._field`); `None` for the other variants.
    pub fn field(&self) -> Option<&Arc<dyn PrefetchField>> {
        match self {
            Prefetch::Relational(p) => Some(p.field()),
            _ => None,
        }
    }

    /// `Prefetch.union(*prefetches)`: a prefetch object for the
    /// concatenation/union of recordsets. `PrefetchUnion`s are flattened one
    /// level, equal prefetches are kept once (Python: a dict keyed by an
    /// always-hashable wrapper — in the port every `Prefetch` is hashable,
    /// so this is a plain insertion-ordered dedup), and a single one is
    /// returned as is.
    pub fn union(prefetches: impl IntoIterator<Item = Prefetch<I>>) -> Prefetch<I> {
        // Python: `if not prefetches: return ()`
        let mut kept: Vec<Prefetch<I>> = Vec::new();
        for prefetch in prefetches {
            // `prefetch._prefetches if isinstance(prefetch, PrefetchUnion)
            //  else (prefetch,)`
            let inner = match &prefetch {
                Prefetch::Union(u) => u.prefetches().to_vec(),
                _ => vec![prefetch],
            };
            for p in inner {
                // dict semantics: an equal key keeps its first position, the
                // value is replaced by the latest one.
                match kept.iter_mut().find(|k| *k == &p) {
                    Some(existing) => *existing = p,
                    None => kept.push(p),
                }
            }
        }
        if kept.is_empty() {
            return Prefetch::empty();
        }
        if kept.len() == 1 {
            return kept.swap_remove(0);
        }
        Prefetch::Union(PrefetchUnion::new(kept))
    }

    /// `iter(prefetch)`: the ids, computed at call time (the Python
    /// generators are consumed at most once per call site; the port
    /// materializes the same sequence).
    pub fn iter(&self) -> Vec<I> {
        match self {
            Prefetch::Seq(ids) => ids.clone(),
            Prefetch::Relational(p) => p.iter(),
            Prefetch::Origin(p) => p.iter(),
            Prefetch::Union(p) => p.iter(),
            Prefetch::Reversed(p) => p.iter(),
        }
    }

    /// `reversed(prefetch)`.
    pub fn reversed(&self) -> Vec<I> {
        match self {
            Prefetch::Seq(ids) => ids.iter().rev().cloned().collect(),
            Prefetch::Relational(p) => p.reversed(),
            Prefetch::Origin(p) => p.reversed(),
            Prefetch::Union(p) => p.reversed(),
            Prefetch::Reversed(p) => p.reversed(),
        }
    }

    /// `__hash__` of each Python class (through `freehash`, which the ORM
    /// applies to the prefetch objects): order-insensitive over the elements
    /// for `Seq` (Python hashes tuples like frozensets in `freehash`), and
    /// the instance identity for `PrefetchUnion` / `Reversed`.
    pub fn py_hash(&self) -> u64 {
        match self {
            Prefetch::Seq(ids) => {
                // freehash(tuple): frozenset semantics — XOR of the elements
                let mut hash = 0u64;
                for id_ in ids {
                    let mut hasher = DefaultHasher::new();
                    id_.hash(&mut hasher);
                    hash ^= hasher.finish();
                }
                hash
            }
            Prefetch::Relational(p) => p.py_hash(),
            Prefetch::Origin(p) => p.py_hash(),
            Prefetch::Union(p) => p.py_hash(),
            Prefetch::Reversed(p) => p.py_hash(),
        }
    }
}

/// `__eq__` of each Python class: value equality for `Seq` (a tuple/list),
/// [`PrefetchRelational`] and [`OriginIds`]; instance identity for
/// [`PrefetchUnion`] and [`Reversed`] (Python defines no `__eq__` for them).
impl<I: PrefetchId> PartialEq for Prefetch<I> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Prefetch::Seq(a), Prefetch::Seq(b)) => a == b,
            (Prefetch::Relational(a), Prefetch::Relational(b)) => a == b,
            (Prefetch::Origin(a), Prefetch::Origin(b)) => a == b,
            (Prefetch::Union(a), Prefetch::Union(b)) => a == b,
            (Prefetch::Reversed(a), Prefetch::Reversed(b)) => a == b,
            _ => false,
        }
    }
}
impl<I: PrefetchId> Eq for Prefetch<I> {}

impl<I: PrefetchId> Hash for Prefetch<I> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.py_hash());
    }
}

/// A sort key wrapping a field value (`ReversibleComparator`, built by
/// `models.py::_sorted_order_to_function`): orders ``None`` first or last
/// (``none_first``), and reverses the comparison (``reverse``). Python gets
/// the full ordering from `functools.total_ordering`; the port provides
/// [`ReversibleComparator::cmp`].
#[derive(Clone, Debug)]
pub struct ReversibleComparator {
    item: Value,
    reverse: bool,
    none_first: bool,
}

impl ReversibleComparator {
    /// `ReversibleComparator(item, reverse=False, none_first=False)`.
    pub fn new(item: Value, reverse: bool, none_first: bool) -> Self {
        Self { item, reverse, none_first }
    }

    /// The wrapped value.
    pub fn item(&self) -> &Value {
        &self.item
    }

    /// `__lt__`: `False` when the wrapped values are equal; `None` sorts
    /// first or last according to ``none_first``; otherwise the values are
    /// compared, swapped when ``reverse``.
    pub fn lt(&self, other: &ReversibleComparator) -> bool {
        let item = &self.item;
        let item_cmp = &other.item;
        if item.py_eq(item_cmp) {
            return false;
        }
        if item.is_null() {
            return self.none_first;
        }
        if item_cmp.is_null() {
            return !self.none_first;
        }
        let (item, item_cmp) = if self.reverse { (item_cmp, item) } else { (item, item_cmp) };
        // Python `item < item_cmp` raises on incomparable values; the port
        // treats "incomparable" as "not less" (`py_cmp` gives `None`).
        matches!(item.py_cmp(item_cmp), Some(Ordering::Less))
    }

    /// The total ordering `functools.total_ordering` derives from `__lt__`.
    pub fn cmp(&self, other: &ReversibleComparator) -> Ordering {
        if self.lt(other) {
            Ordering::Less
        } else if other.lt(self) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }

    /// `__eq__`: the wrapped values are equal.
    pub fn py_eq(&self, other: &ReversibleComparator) -> bool {
        self.item.py_eq(&other.item)
    }

    /// `__hash__`: `hash(self.item)`.
    pub fn py_hash(&self) -> u64 {
        freehash(&self.item)
    }
}

impl PartialEq for ReversibleComparator {
    fn eq(&self, other: &Self) -> bool {
        self.py_eq(other)
    }
}
impl Eq for ReversibleComparator {}

impl PartialOrd for ReversibleComparator {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ReversibleComparator {
    fn cmp(&self, other: &Self) -> Ordering {
        ReversibleComparator::cmp(self, other)
    }
}

impl Hash for ReversibleComparator {
    /// `__hash__` — the Python-style hash of the wrapped value.
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.py_hash());
    }
}

impl fmt::Display for ReversibleComparator {
    /// `__repr__`: `<ReversibleComparator 5 reverse>`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "<ReversibleComparator {}{}>",
            self.item.py_repr(),
            if self.reverse { " reverse" } else { "" }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identifiers::NewId;

    #[test]
    fn test_check_object_name() {
        assert!(check_object_name("res_partner"));
        assert!(check_object_name("res.partner"));
        assert!(check_object_name("res.partner_2"));
        assert!(!check_object_name("Res.partner")); // uppercase
        assert!(!check_object_name("res partner"));
        assert!(!check_object_name(""));
        assert!(!check_object_name("res-partner"));
    }

    #[test]
    fn test_check_pg_name() {
        assert!(check_pg_name("partner_2").is_ok());
        assert!(check_pg_name("Partner_2").is_ok()); // IGNORECASE
        // ValidationError: invalid characters
        let err = check_pg_name("partner-name").unwrap_err();
        assert!(err.is_user_error());
        assert_eq!(
            err.to_string(),
            OdooError::validation("Invalid characters in table name 'partner-name'").to_string()
        );
        // ValidationError: too long
        let long = "a".repeat(64);
        let err = check_pg_name(&long).unwrap_err();
        assert!(err.is_user_error());
        assert!(check_pg_name(&"a".repeat(63)).is_ok());
    }

    #[test]
    fn test_parse_field_expr() {
        assert_eq!(parse_field_expr("name"), Some(("name".into(), None)));
        assert_eq!(parse_field_expr("partner_id.name"), Some(("partner_id".into(), Some("name".into()))));
        assert_eq!(parse_field_expr("a.b.c"), Some(("a".into(), Some("b.c".into()))));
        assert_eq!(parse_field_expr(".name"), None); // Python: ValueError
        assert_eq!(parse_field_expr("name."), Some(("name".into(), Some(String::new()))));
        assert_eq!(parse_field_expr(""), None);
    }

    #[test]
    fn test_expand_ids() {
        // all real ids
        let ids: Vec<i64> = expand_ids(5, [5, 7, 0, 2]).collect();
        assert_eq!(ids, vec![5, 7, 2]);
        // all new ids: the truthy ints do not belong to the kind
        let id0 = Id::New(NewId::new());
        let ids: Vec<Id> = expand_ids(id0.clone(), [Id::New(NewId::new()), Id::Db(3), Id::Db(7)]).collect();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], id0);
        assert_ne!(ids[1], ids[0]);
        assert!(ids.iter().skip(1).all(|id_| !id_.is_truthy()));
    }

    #[test]
    fn test_constants() {
        assert_eq!(SUPERUSER_ID, 1);
        assert!(is_collection(&v!([1, 2])));
        assert!(is_collection(&v!((1, 2))));
        assert!(!is_collection(&v!({"a": 1})));
        assert!(!is_collection(&v!(1)));
        assert_eq!(SQL_OPERATORS["in"].sql_tuple().0, " IN ");
        assert_eq!(SQL_OPERATORS["=ilike"].sql_tuple().0, " ILIKE ");
        assert_eq!(SQL_OPERATORS["not =like"].sql_tuple().0, " NOT LIKE ");
        assert_eq!(READ_GROUP_TIME_GRANULARITY["week"], RelativeDelta::days(7));
        assert_eq!(READ_GROUP_TIME_GRANULARITY["quarter"], RelativeDelta::months(3));
        assert_eq!(READ_GROUP_NUMBER_GRANULARITY["iso_week_number"], "week");
        // the merged map: time granularities first, then numbers
        let all = &*READ_GROUP_ALL_TIME_GRANULARITY;
        assert_eq!(all["hour"], ReadGroupGranularity::Time(RelativeDelta::hours(1)));
        assert_eq!(all["year_number"], ReadGroupGranularity::Number("year"));
        let keys: Vec<_> = all.keys().copied().collect();
        assert_eq!(keys[0], "hour");
        assert_eq!(keys[6], "year_number");
        // private methods
        assert!(REGEX_PRIVATE.is_match("_compute_name"));
        assert!(REGEX_PRIVATE.is_match("init"));
        assert!(!REGEX_PRIVATE.is_match("init_2"));
        assert!(!REGEX_PRIVATE.is_match("read_group"));
    }

    /// A stand-in field identity for the tests.
    struct TestField {
        ftype: &'static str,
    }
    impl PrefetchField for TestField {
        fn field_type(&self) -> &'static str {
            self.ftype
        }
    }

    fn field(ftype: &'static str) -> Arc<dyn PrefetchField> {
        Arc::new(TestField { ftype })
    }

    fn cache(pairs: &[(i64, RelationalCache<Id>)]) -> FieldCacheSnapshot<Id> {
        pairs.iter().map(|(id, c)| (Id::Db(*id), c.clone())).collect()
    }

    fn m2o(id: Option<i64>) -> RelationalCache<Id> {
        RelationalCache::Many2one(id.map(Id::Db))
    }

    #[test]
    fn test_prefetch_relational_many2one() {
        let records = Prefetch::seq([Id::Db(1), Id::Db(2), Id::Db(3)]);
        let getter: FieldCacheGetter<Id> = Arc::new(|| {
            cache(&[(1, m2o(Some(10))), (2, m2o(None)), (3, m2o(Some(30)))])
        });
        let prefetch = Prefetch::relational(field("many2one"), records, Prefetch::empty(), getter);
        // unset many2one (cached None) is skipped, like a missing entry
        assert_eq!(prefetch.iter(), vec![Id::Db(10), Id::Db(30)]);
        assert_eq!(prefetch.reversed(), vec![Id::Db(30), Id::Db(10)]);
    }

    #[test]
    fn test_prefetch_relational_x2many() {
        let records = Prefetch::seq([Id::Db(1), Id::Db(1), Id::Db(2)]);
        let getter: FieldCacheGetter<Id> = Arc::new(|| {
            cache(&[(1, RelationalCache::Many(vec![Id::Db(10), Id::Db(11)])), (2, RelationalCache::Many(vec![]))])
        });
        let prefetch = Prefetch::relational(field("many2many"), records, Prefetch::empty(), getter);
        // duplicates of the record ids are uniquified, empty lists skipped
        assert_eq!(prefetch.iter(), vec![Id::Db(10), Id::Db(11)]);
    }

    #[test]
    fn test_prefetch_relational_fallback() {
        let records = Prefetch::seq([Id::Db(1), Id::Db(2)]);
        let getter: FieldCacheGetter<Id> = Arc::new(|| IndexMap::new());
        let prefetch = Prefetch::relational(field("many2one"), records, Prefetch::seq([Id::Db(7), Id::Db(8)]), getter);
        assert_eq!(prefetch.iter(), vec![Id::Db(7), Id::Db(8)]);
        assert_eq!(prefetch.reversed(), vec![Id::Db(8), Id::Db(7)]);
    }

    #[test]
    fn test_origin_ids() {
        let ids = Prefetch::origin(Prefetch::seq([
            Id::Db(1),
            Id::New(NewId::with_origin(2)),
            Id::New(NewId::new()), // no origin: not returned
            Id::Db(0),             // Python would crash on `0.origin`; skipped
        ]));
        assert_eq!(ids.iter(), vec![Id::Db(1), Id::Db(2)]);
        assert_eq!(ids.reversed(), vec![Id::Db(2), Id::Db(1)]);
    }

    #[test]
    fn test_prefetch_union() {
        let a = Prefetch::seq([Id::Db(1), Id::Db(2)]);
        let same_as_a = Prefetch::seq([Id::Db(1), Id::Db(2)]);
        let b = Prefetch::seq([Id::Db(3)]);
        // equal prefetches are kept once, insertion order preserved
        let union = Prefetch::union([a, same_as_a, b.clone()]);
        let Prefetch::Union(u) = &union else { panic!("expected a union") };
        assert_eq!(u.prefetches().len(), 2);
        assert_eq!(union.iter(), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
        assert_eq!(union.reversed(), vec![Id::Db(3), Id::Db(2), Id::Db(1)]);
        // a single prefetch is returned as is
        assert_eq!(Prefetch::union([b.clone()]), b);
        // unions are flattened one level
        let u = Prefetch::union([Prefetch::seq([Id::Db(1)]), Prefetch::seq([Id::Db(2)])]);
        let flat = Prefetch::union([u.clone(), Prefetch::seq([Id::Db(3)])]);
        assert_eq!(flat.iter(), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
        // no prefetch at all: the empty tuple
        assert_eq!(Prefetch::union(Vec::<Prefetch<Id>>::new()), Prefetch::empty());
        // equal Seqs share the freehash (order-insensitive), but compare ordered
        assert_eq!(Prefetch::seq([Id::Db(1), Id::Db(2)]).py_hash(), Prefetch::seq([Id::Db(2), Id::Db(1)]).py_hash());
        assert_ne!(Prefetch::seq([Id::Db(1), Id::Db(2)]), Prefetch::seq([Id::Db(2), Id::Db(1)]));
    }

    #[test]
    fn test_prefetch_relational_equality() {
        let records = Prefetch::seq([Id::Db(1)]);
        let other_records = Prefetch::seq([Id::Db(2)]);
        let getter: FieldCacheGetter<Id> = Arc::new(|| IndexMap::new());
        let f = field("many2one");
        let p1 = Prefetch::relational(f.clone(), records.clone(), Prefetch::empty(), getter.clone());
        let p2 = Prefetch::relational(f, other_records, Prefetch::empty(), getter);
        assert_ne!(p1, p2);
        assert_eq!(
            p1,
            Prefetch::relational(p1.field().unwrap().clone(), records, Prefetch::empty(), Arc::new(|| IndexMap::new()))
        );
        // equal prefetch objects hash equally
        let q = Prefetch::relational(
            p1.field().unwrap().clone(),
            Prefetch::seq([Id::Db(1)]),
            Prefetch::empty(),
            Arc::new(|| IndexMap::new()),
        );
        assert_eq!(p1.py_hash(), q.py_hash());
        // unions compare by identity, like Python
        let u1 = Prefetch::union([Prefetch::seq([Id::Db(1)]), Prefetch::seq([Id::Db(2)])]);
        let u2 = Prefetch::union([Prefetch::seq([Id::Db(1)]), Prefetch::seq([Id::Db(2)])]);
        assert_ne!(u1, u2); // two unions, even structurally equal
        assert_eq!(u1.clone(), u1);
    }

    #[test]
    fn test_reversed() {
        let inner = Prefetch::seq([Id::Db(1), Id::Db(2), Id::Db(3)]);
        let reversed = Prefetch::Reversed(Reversed::new(inner));
        assert_eq!(reversed.iter(), vec![Id::Db(3), Id::Db(2), Id::Db(1)]);
        assert_eq!(reversed.reversed(), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
    }

    #[test]
    fn test_reversible_comparator() {
        let none = Value::Null;
        // None first: None < 1
        let cmp = |item, reverse, none_first| ReversibleComparator::new(item, reverse, none_first);
        assert!(cmp(none.clone(), false, true).lt(&cmp(Value::from(1i64), false, true)));
        assert!(!cmp(none.clone(), false, false).lt(&cmp(Value::from(1i64), false, false)));
        assert!(cmp(Value::from(1i64), false, false).lt(&cmp(none.clone(), false, false)));
        assert!(!cmp(Value::from(1i64), false, true).lt(&cmp(none.clone(), false, true)));
        // None == None is equal, whatever none_first
        assert!(!cmp(none.clone(), false, true).lt(&cmp(none, false, true)));
        // reverse
        assert!(cmp(Value::from(2i64), true, false).lt(&cmp(Value::from(1i64), true, false)));
        assert!(!cmp(Value::from(1i64), true, false).lt(&cmp(Value::from(2i64), true, false)));
        // equality, ordering, repr
        let a = cmp(Value::from(5i64), true, false);
        let b = cmp(Value::from(5i64), true, false);
        assert_eq!(a, b);
        assert_eq!(a.cmp(&b), Ordering::Equal);
        assert_eq!(a.cmp(&cmp(Value::from(6i64), true, false)), Ordering::Greater);
        assert_eq!(format!("{a}"), "<ReversibleComparator 5 reverse>");
        assert_eq!(format!("{}", cmp(Value::from(5i64), false, false)), "<ReversibleComparator 5>");
    }
}
