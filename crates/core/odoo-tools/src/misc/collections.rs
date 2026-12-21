//! Port of the collection types of `odoo/tools/misc.py`:
//! `OrderedSet`, `LastOrderedSet`, `Callbacks`, `Collector`, `StackMap`,
//! `LazyDict`, `frozendict` (with its `_HashDict` hash folded in),
//! `ReadonlyDict` (deprecated), `ConstantMapping`, `DotDict`.
//!
//! Deviations:
//! - `OrderedSet`/`LastOrderedSet` order comes from an `IndexMap` (Python:
//!   a `dict` of `None` values).
//! - `frozendict` hashing reproduces `hash(frozenset((key, freehash(v))))`
//!   semantics (order-independent), but the hash values themselves are
//!   Rust-computed — they only need to be stable inside this server.

use std::collections::VecDeque;
use std::fmt;
use std::hash::{Hash, Hasher};

use indexmap::IndexMap;

use odoo::prelude::*;

/// A set collection that remembers the elements first insertion order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrderedSet<T: Eq + Hash + Clone> {
    map: IndexMap<T, ()>,
}

impl<T: Eq + Hash + Clone> OrderedSet<T> {
    pub fn new(elems: impl IntoIterator<Item = T>) -> Self {
        let mut set = OrderedSet { map: IndexMap::new() };
        set.update(elems);
        set
    }

    pub fn contains(&self, elem: &T) -> bool {
        self.map.contains_key(elem)
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.map.keys()
    }

    /// `__reversed__`
    pub fn reversed(&self) -> impl Iterator<Item = &T> {
        self.map.keys().rev()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn add(&mut self, elem: T) {
        self.map.insert(elem, ());
    }

    /// `discard`: keeps the order of the remaining elements, like Python's
    /// `dict.pop`.
    pub fn discard(&mut self, elem: &T) {
        self.map.shift_remove(elem);
    }

    pub fn update(&mut self, elems: impl IntoIterator<Item = T>) {
        for elem in elems {
            self.map.insert(elem, ());
        }
    }

    pub fn difference_update(&mut self, elems: impl IntoIterator<Item = T>) {
        for elem in elems {
            self.discard(&elem);
        }
    }

    /// `__and__`: preserve the order of this set.
    pub fn and(&self, other: &OrderedSet<T>) -> OrderedSet<T> {
        let other: std::collections::HashSet<&T> = other.iter().collect();
        OrderedSet { map: self.iter().filter(|value| other.contains(value)).map(|value| (value.clone(), ())).collect() }
    }

    /// `intersection(*others)`
    pub fn intersection<'a>(&'a self, others: impl IntoIterator<Item = &'a OrderedSet<T>>) -> OrderedSet<T> {
        others.into_iter().fold(self.clone(), |acc, other| acc.and(other))
    }

    /// `copy()`
    pub fn copy(&self) -> OrderedSet<T> {
        self.clone()
    }
}

impl<T: Eq + Hash + Clone> FromIterator<T> for OrderedSet<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        OrderedSet::new(iter)
    }
}

impl<T: Eq + Hash + Clone> IntoIterator for OrderedSet<T> {
    type Item = T;
    type IntoIter = indexmap::map::IntoKeys<T, ()>;
    fn into_iter(self) -> Self::IntoIter {
        self.map.into_keys()
    }
}

impl<T: Eq + Hash + Clone + fmt::Display> fmt::Display for OrderedSet<T> {
    /// Python `repr()`: `OrderedSet([a, b])`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let items = self.iter().map(|e| e.to_string()).collect::<Vec<_>>().join(", ");
        write!(f, "OrderedSet([{items}])")
    }
}

/// A set collection that remembers the elements last insertion order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LastOrderedSet<T: Eq + Hash + Clone> {
    set: OrderedSet<T>,
}

impl<T: Eq + Hash + Clone> LastOrderedSet<T> {
    pub fn new(elems: impl IntoIterator<Item = T>) -> Self {
        let mut set = LastOrderedSet { set: OrderedSet::new(Vec::new()) };
        set.update(elems);
        set
    }

    pub fn add(&mut self, elem: T) {
        self.set.discard(&elem);
        self.set.add(elem);
    }

    pub fn copy(&self) -> LastOrderedSet<T> {
        LastOrderedSet { set: self.set.copy() }
    }
}

// The remaining OrderedSet API is shared.
impl<T: Eq + Hash + Clone> std::ops::Deref for LastOrderedSet<T> {
    type Target = OrderedSet<T>;
    fn deref(&self) -> &OrderedSet<T> {
        &self.set
    }
}

impl<T: Eq + Hash + Clone> std::ops::DerefMut for LastOrderedSet<T> {
    fn deref_mut(&mut self) -> &mut OrderedSet<T> {
        &mut self.set
    }
}

impl<T: Eq + Hash + Clone> FromIterator<T> for LastOrderedSet<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        LastOrderedSet::new(iter)
    }
}

/// A mapping from keys to tuples. This implements a relation, and can be seen
/// as a space optimization for `defaultdict(tuple)` (tuples become `Vec`s).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Collector<K: Eq + Hash + Clone, T: Clone> {
    inner: IndexMap<K, Vec<T>>,
}

impl<K: Eq + Hash + Clone, T: Clone> Collector<K, T> {
    pub fn new() -> Self {
        Collector { inner: IndexMap::new() }
    }

    /// `__getitem__`: the values of `key`, empty when absent.
    pub fn get(&self, key: &K) -> &[T] {
        self.inner.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// `__setitem__`: an empty `val` removes the key (order-preserving, like
    /// Python's `dict.pop`).
    pub fn set(&mut self, key: K, val: impl IntoIterator<Item = T>) {
        let val: Vec<T> = val.into_iter().collect();
        if val.is_empty() {
            self.inner.shift_remove(&key);
        } else {
            self.inner.insert(key, val);
        }
    }

    /// `add(key, val)`: append `val` unless already present.
    pub fn add(&mut self, key: K, val: T)
    where
        T: PartialEq,
    {
        let vals = self.get(&key).to_vec();
        if !vals.contains(&val) {
            let mut vals = vals;
            vals.push(val);
            self.inner.insert(key, vals);
        }
    }

    /// `discard_keys_and_values(excludes)`: remove every key in `excluded_keys`
    /// and every value in `excluded_values` from all entries. (Python passes a
    /// single collection of `K | T`; Rust separates the two.)
    pub fn discard_keys_and_values(&mut self, excluded_keys: &[K], excluded_values: &[T])
    where
        T: PartialEq,
    {
        for key in excluded_keys {
            self.inner.shift_remove(key);
        }
        for (key, vals) in self.inner.iter_mut() {
            let _ = key;
            vals.retain(|val| !excluded_values.contains(val));
        }
        self.inner.retain(|_, vals| !vals.is_empty());
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &[T])> {
        self.inner.iter().map(|(k, v)| (k, v.as_slice()))
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.inner.keys()
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

impl<K: Eq + Hash + Clone, T: Clone> IntoIterator for Collector<K, T> {
    type Item = (K, Vec<T>);
    type IntoIter = indexmap::map::IntoIter<K, Vec<T>>;
    fn into_iter(self) -> Self::IntoIter {
        self.inner.into_iter()
    }
}

/// A stack of mappings behaving as a single mapping, used to implement nested
/// scopes. The lookups search the stack from top to bottom, and return the
/// first value found. Mutable operations modify the topmost mapping only.
#[derive(Debug, Clone, Default)]
pub struct StackMap<K: Eq + Hash + Clone, T: Clone> {
    maps: Vec<IndexMap<K, T>>,
}

impl<K: Eq + Hash + Clone, T: Clone> StackMap<K, T> {
    /// `__getitem__`: search from top to bottom, first match wins
    /// (`KeyError` → `None`).
    pub fn get(&self, key: &K) -> Option<&T> {
        for mapping in self.maps.iter().rev() {
            if let Some(value) = mapping.get(key) {
                return Some(value);
            }
        }
        None
    }

    /// `__setitem__`: sets in the topmost mapping (panics when the stack is
    /// empty, like Python's `IndexError` on `_maps[-1]`).
    pub fn set(&mut self, key: K, val: T) {
        self.maps
            .last_mut()
            .expect("StackMap is empty: pushmap() first")
            .insert(key, val);
    }

    /// `__delitem__`: removes from the topmost mapping only.
    pub fn del(&mut self, key: &K) {
        self.maps.last_mut().expect("StackMap is empty: pushmap() first").shift_remove(key);
    }

    /// All keys of the stack (a set: no duplicates, arbitrary order).
    pub fn keys(&self) -> Vec<K> {
        let mut keys: Vec<K> = Vec::new();
        for mapping in &self.maps {
            for key in mapping.keys() {
                if !keys.contains(key) {
                    keys.push(key.clone());
                }
            }
        }
        keys
    }

    pub fn len(&self) -> usize {
        self.keys().len()
    }

    pub fn is_empty(&self) -> bool {
        self.maps.iter().all(IndexMap::is_empty)
    }

    pub fn pushmap(&mut self, m: Option<IndexMap<K, T>>) {
        self.maps.push(m.unwrap_or_default());
    }

    pub fn popmap(&mut self) -> IndexMap<K, T> {
        self.maps.pop().unwrap_or_default()
    }
}

impl<K: Eq + Hash + Clone + fmt::Debug, T: Clone + fmt::Debug> fmt::Display for StackMap<K, T> {
    /// Python `__str__`: `<StackMap [{...}, ...]>`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<StackMap {:?}>", self.maps)
    }
}

/// A kind of `defaultdict` where the function accepts the key.
#[derive(Debug, Clone)]
pub struct LazyDict<K: Eq + Hash + Clone, T: Clone, F: Fn(&K) -> T> {
    func: F,
    map: IndexMap<K, T>,
}

impl<K: Eq + Hash + Clone, T: Clone, F: Fn(&K) -> T> LazyDict<K, T, F> {
    pub fn new(func: F) -> Self {
        LazyDict { func, map: IndexMap::new() }
    }

    /// `d[k]`: compute, store and return the value for `k` (`__missing__`).
    pub fn get(&mut self, k: K) -> &T {
        if !self.map.contains_key(&k) {
            let v = (self.func)(&k);
            self.map.insert(k.clone(), v);
        }
        self.map.get(&k).expect("just inserted")
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// A simple queue of callback functions. Upon run, every function is called
/// (in addition order), and the queue is emptied.
///
/// The queue also provides a `data` dictionary, freely usable to store
/// anything, mostly aimed at aggregating data for callbacks; it is cleared by
/// [`Callbacks::run`] once all callbacks have been called.
#[derive(Default)]
pub struct Callbacks {
    funcs: VecDeque<Box<dyn FnMut()>>,
    pub data: Object,
}

impl Callbacks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the given function.
    pub fn add(&mut self, func: impl FnMut() + 'static) {
        self.funcs.push_back(Box::new(func));
    }

    /// Call all the functions (in addition order), then clear associated data.
    pub fn run(&mut self) {
        while let Some(mut func) = self.funcs.pop_front() {
            func();
        }
        self.clear();
    }

    /// Remove all callbacks and data from self.
    pub fn clear(&mut self) {
        self.funcs.clear();
        self.data.clear();
    }

    pub fn len(&self) -> usize {
        self.funcs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.funcs.is_empty()
    }
}

/// Immutable dict (`frozendict`): an immutable copy of a mapping that can be
/// hashed. The internal dictionary is not accessible, which guarantees
/// immutability.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrozenDict {
    map: Object,
}

impl FrozenDict {
    /// `frozendict(mapping, **kw)`
    pub fn new(pairs: impl IntoIterator<Item = (String, Value)>) -> Self {
        FrozenDict { map: pairs.into_iter().collect() }
    }

    pub fn from_mapping(mapping: &Object) -> Self {
        FrozenDict { map: mapping.clone() }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.map.get(key)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.map.iter()
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.map.keys()
    }

    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.map.values()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

impl Hash for FrozenDict {
    /// `hash(frozenset((key, freehash(val)) for key, val in items.items()))`:
    /// order-independent. For the hash to be correct, one should not modify
    /// the dict's content — impossible here, the map is private.
    fn hash<H: Hasher>(&self, state: &mut H) {
        let mut combined: u64 = 0;
        for (key, val) in &self.map {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut hasher);
            let entry = hasher.finish() ^ super::hash::freehash(val);
            combined ^= entry;
        }
        state.write_u64(combined);
    }
}

impl FromIterator<(String, Value)> for FrozenDict {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(iter: I) -> Self {
        FrozenDict::new(iter)
    }
}

/// `ReadonlyDict(mapping, **kw)` — deprecated since Odoo 20, use
/// [`FrozenDict`]. Warns like the Python version before returning.
pub fn readonly_dict(pairs: impl IntoIterator<Item = (String, Value)>) -> FrozenDict {
    log::warn!("ReadonlyDict is deprecated starting Odoo 20, use frozendict");
    FrozenDict::new(pairs)
}

/// An immutable mapping returning the provided value for every single key.
/// Useful for default values of methods. (`len` and iteration are empty, like
/// the Python version.)
#[derive(Debug, Clone, PartialEq)]
pub struct ConstantMapping<T> {
    value: T,
}

impl<T> ConstantMapping<T> {
    pub fn new(value: T) -> Self {
        ConstantMapping { value }
    }

    /// `__getitem__`: the same value for every key.
    pub fn get(&self, _item: &Value) -> &T {
        &self.value
    }

    /// The constant value.
    pub fn value(&self) -> &T {
        &self.value
    }
}

/// Helper for dot.notation access to dictionary attributes:
///
/// ```text
/// let foo = DotDict::new(v!({"bar": false}));
/// foo.get("bar")  // Value::Bool(false)
/// ```
///
/// Python wraps nested dicts in `DotDict` on access so that `foo.a.b` works;
/// Rust has no attribute access, so nested dicts are returned as plain
/// `Value`s (callers chain `.get()` on their own).
#[derive(Debug, Clone, PartialEq)]
pub struct DotDict {
    inner: Object,
}

impl DotDict {
    pub fn new(value: Value) -> Option<Self> {
        value.as_object().map(|o| DotDict { inner: o.clone() })
    }

    /// `__getattr__`: the value for `attrib`, or `None`.
    pub fn get(&self, attrib: &str) -> Option<Value> {
        self.inner.get(attrib).cloned()
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_set_first_insertion_order() {
        let mut s = OrderedSet::new([3, 1, 2, 1]);
        assert_eq!(s.iter().copied().collect::<Vec<_>>(), vec![3, 1, 2]);
        assert!(s.contains(&1));
        assert_eq!(s.len(), 3);
        s.add(2); // already there: order unchanged
        assert_eq!(s.iter().copied().collect::<Vec<_>>(), vec![3, 1, 2]);
        s.discard(&1);
        assert_eq!(s.iter().copied().collect::<Vec<_>>(), vec![3, 2]);
        let other = OrderedSet::new([2, 9]);
        assert_eq!(s.and(&other).iter().copied().collect::<Vec<_>>(), vec![2]);
        s.difference_update([2, 42]);
        assert_eq!(s.iter().copied().collect::<Vec<_>>(), vec![3]);
    }

    #[test]
    fn last_ordered_set_last_insertion_order() {
        let mut s = LastOrderedSet::new([1, 2, 3]);
        s.add(1);
        assert_eq!(s.iter().copied().collect::<Vec<_>>(), vec![2, 3, 1]);
    }

    #[test]
    fn collector_is_a_relation() {
        let mut c: Collector<String, i64> = Collector::new();
        c.set("a".to_string(), [1, 2]);
        assert_eq!(c.get(&"a".to_string()), &[1, 2]);
        assert!(c.get(&"missing".to_string()).is_empty());
        c.add("a".to_string(), 3);
        c.add("a".to_string(), 3); // no duplicates
        assert_eq!(c.get(&"a".to_string()), &[1, 2, 3]);
        c.set("b".to_string(), Vec::<i64>::new()); // empty removes the key
        assert_eq!(c.len(), 1);
        // Python: `excludes` is a mixed collection of keys and values; keys in
        // excludes drop the whole row, values are filtered out of the rows
        c.set("b".to_string(), [2, 9]);
        c.discard_keys_and_values(&["b".to_string()], &[2]);
        assert!(c.get(&"b".to_string()).is_empty()); // key removed
        assert_eq!(c.get(&"a".to_string()), &[1, 3]); // value 2 filtered out
    }

    #[test]
    fn stackmap_nested_scopes() {
        let mut base: IndexMap<String, i64> = IndexMap::new();
        base.insert("x".to_string(), 1);
        let mut sm: StackMap<String, i64> = StackMap::default();
        sm.pushmap(Some(base));
        sm.pushmap(None);
        // lookups search the stack from top to bottom and return the FIRST
        // value found — the empty top map falls through to base
        assert_eq!(sm.get(&"x".to_string()), Some(&1));
        sm.set("x".to_string(), 2);
        assert_eq!(sm.get(&"x".to_string()), Some(&2));
        sm.popmap();
        assert_eq!(sm.get(&"x".to_string()), Some(&1));
        sm.del(&"x".to_string());
        assert_eq!(sm.get(&"x".to_string()), None);
        assert_eq!(sm.keys(), Vec::<String>::new());
    }

    #[test]
    fn lazy_dict_computes_once() {
        let mut d: LazyDict<String, i64, _> = LazyDict::new(|k: &String| k.len() as i64);
        assert_eq!(*d.get("abc".to_string()), 3);
        assert_eq!(d.len(), 1);
        assert_eq!(*d.get("abc".to_string()), 3);
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn callbacks_run_in_order_then_clear() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let calls = Rc::new(RefCell::new(Vec::<&str>::new()));
        let mut cb = Callbacks::new();
        cb.data.insert("foo".to_string(), Value::Array(vec![Value::Int(1), Value::Int(2)]));
        cb.add(|| {});
        let calls_ref = Rc::clone(&calls);
        cb.add(move || calls_ref.borrow_mut().push("bar"));
        assert_eq!(cb.len(), 2);
        cb.run();
        assert_eq!(cb.len(), 0);
        assert!(cb.data.is_empty());
        assert_eq!(*calls.borrow(), vec!["bar"]);
    }

    #[test]
    fn frozen_dict_hash_is_order_independent() {
        use std::collections::hash_map::DefaultHasher;
        let mut a: Object = vals! {"x": 1, "y": "s"};
        let mut b: Object = vals! {"y": "s", "x": 1};
        let (ha, hb) = {
            let mut hasher = DefaultHasher::new();
            FrozenDict::from_mapping(&a).hash(&mut hasher);
            let ha = hasher.finish();
            let mut hasher = DefaultHasher::new();
            FrozenDict::from_mapping(&b).hash(&mut hasher);
            (ha, hasher.finish())
        };
        assert_eq!(ha, hb);
        a.insert("z".to_string(), Value::Int(0));
        b.insert("z".to_string(), Value::Int(1));
        let (ha, hb) = {
            let mut hasher = DefaultHasher::new();
            FrozenDict::from_mapping(&a).hash(&mut hasher);
            let ha = hasher.finish();
            let mut hasher = DefaultHasher::new();
            FrozenDict::from_mapping(&b).hash(&mut hasher);
            (ha, hasher.finish())
        };
        assert_ne!(ha, hb);
    }

    #[test]
    fn frozen_dict_is_immutable_mapping() {
        let d = FrozenDict::new([("a".to_string(), Value::Int(1))]);
        assert_eq!(d.get("a"), Some(&Value::Int(1)));
        assert!(d.contains("a"));
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn constant_mapping_returns_value_for_any_key() {
        let m = ConstantMapping::new(42i64);
        assert_eq!(*m.get(&Value::from("anything")), 42);
        assert_eq!(*m.get(&Value::Null), 42);
    }

    #[test]
    fn dot_dict_get() {
        let foo = DotDict::new(v!({"bar": false, "nested": v!({"x": 1})})).unwrap();
        assert_eq!(foo.get("bar"), Some(Value::Bool(false)));
        assert_eq!(foo.get("nested"), Some(v!({"x": 1})));
        assert_eq!(foo.get("missing"), None);
    }
}
