//! Port of `odoo/tools/lru.py` (unit: tools-b).
//!
//! Implementation of a length-limited LRU map (`LRU`), a `MutableMapping`
//! in Python. Both backing dicts are `IndexMap`s: Python dicts are insertion
//! ordered and `LRU` relies on that for the recency order.
//!
//! The Python class claims lock-free reads; in Rust every access takes the
//! single internal lock, which gives the same visible behaviour without the
//! documented `_values <= _ordering` tolerance for torn reads.

use std::hash::Hash;
use std::sync::{Mutex, MutexGuard};

use indexmap::IndexMap;

/// A length-limited LRU map (`odoo.tools.lru.LRU`).
///
/// The least recently used entry is evicted when the map grows past `count`.
/// `get` refreshes the recency of the key; `peek`-style access does not exist
/// in the Python class either.
#[derive(Debug)]
pub struct Lru<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    inner: Mutex<Inner<K, V>>,
}

#[derive(Debug)]
struct Inner<K, V> {
    count: usize,
    values: IndexMap<K, V>,
    // Only keeps track of the order of the values, the most recently used
    // ones being last.
    ordering: IndexMap<K, ()>,
}

impl<K, V> Lru<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    /// `LRU(count, pairs=())`.
    ///
    /// # Panics
    ///
    /// Like Python's `assert`, when `count` is not positive.
    pub fn new(count: usize) -> Self {
        assert!(count > 0, "LRU needs a positive count");
        Lru { inner: Mutex::new(Inner { count, values: IndexMap::new(), ordering: IndexMap::new() }) }
    }

    /// `LRU(count, pairs)`: insert every `(key, value)` like `__setitem__`.
    pub fn with_pairs(count: usize, pairs: impl IntoIterator<Item = (K, V)>) -> Self {
        let lru = Lru::new(count);
        for (key, value) in pairs {
            lru.insert(key, value);
        }
        lru
    }

    fn lock(&self) -> MutexGuard<'_, Inner<K, V>> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The `count` property: the maximum number of entries.
    pub fn count(&self) -> usize {
        self.lock().count
    }

    /// The `count` setter: shrink by evicting least recently used entries.
    ///
    /// # Panics
    ///
    /// Like Python's `assert`, when `count` is not positive.
    pub fn set_count(&self, count: usize) {
        assert!(count > 0, "LRU needs a positive count");
        let mut inner = self.lock();
        inner.count = count;
        while inner.values.len() > count {
            Self::pop_lru(&mut inner);
        }
    }

    /// Remove the least recently used entry (the first one in `ordering`).
    fn pop_lru(inner: &mut Inner<K, V>) {
        if let Some(oldest) = inner.ordering.keys().next().cloned() {
            inner.ordering.shift_remove(&oldest);
            inner.values.shift_remove(&oldest);
        }
    }

    /// `key in lru` (`__contains__`).
    pub fn contains(&self, key: &K) -> bool {
        self.lock().values.contains_key(key)
    }

    /// `lru[key]` (`__getitem__`): returns `None` where Python raises
    /// `KeyError`, and moves the key to the most recently used position.
    pub fn get(&self, key: &K) -> Option<V> {
        let mut inner = self.lock();
        let val = inner.values.get(key).cloned()?;
        // move key at the last position in ordering
        inner.ordering.shift_remove(key);
        inner.ordering.insert(key.clone(), ());
        Some(val)
    }

    /// `lru[key] = val` (`__setitem__`): insert and evict least recently used
    /// entries while the map is over its count.
    pub fn insert(&self, key: K, val: V) {
        let mut inner = self.lock();
        inner.values.insert(key.clone(), val);
        inner.ordering.shift_remove(&key);
        inner.ordering.insert(key.clone(), ());
        loop {
            // if we have too many keys in ordering, filter them out
            if inner.ordering.len() > inner.values.len() {
                let stale: Vec<K> = inner
                    .ordering
                    .keys()
                    .filter(|k| !inner.values.contains_key(*k))
                    .cloned()
                    .collect();
                for k in stale {
                    inner.ordering.shift_remove(&k);
                }
            }
            // check if we have too many keys
            if inner.values.len() <= inner.count {
                break;
            }
            // if so, pop the least recently used
            Self::pop_lru(&mut inner);
        }
    }

    /// `lru.pop(key)` / `lru.pop(key, default)`: `None` where Python would
    /// raise `KeyError` (no default given), the removed value otherwise.
    pub fn pop(&self, key: &K) -> Option<V> {
        let mut inner = self.lock();
        inner.ordering.shift_remove(key);
        inner.values.shift_remove(key)
    }

    /// `len(lru)` (`__len__`).
    pub fn len(&self) -> usize {
        self.lock().values.len()
    }

    /// `bool(lru)` — the Python mapping truthiness (`__len__`).
    pub fn is_empty(&self) -> bool {
        self.lock().values.is_empty()
    }

    /// A copy of the LRU, ordered according to recency, LRU first
    /// (the `snapshot` property).
    pub fn snapshot(&self) -> IndexMap<K, V> {
        let inner = self.lock();
        let mut result: IndexMap<K, V> = IndexMap::new();
        for key in inner.ordering.keys() {
            if let Some(val) = inner.values.get(key) {
                result.insert(key.clone(), val.clone());
            }
        }
        if result.len() < inner.values.len() {
            // keys in values were missing from ordering, add them
            for (key, val) in &inner.values {
                result.entry(key.clone()).or_insert_with(|| val.clone());
            }
        }
        result
    }

    /// `iter(lru)` (`__iter__`): yields the keys, least recently used first.
    pub fn iter(&self) -> impl Iterator<Item = K> {
        self.snapshot().into_keys()
    }

    /// `lru.clear()`.
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.ordering.clear();
        inner.values.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_insert_get() {
        let lru: Lru<i32, &str> = Lru::new(3);
        lru.insert(1, "one");
        lru.insert(2, "two");
        assert_eq!(lru.get(&1), Some("one"));
        assert_eq!(lru.get(&2), Some("two"));
        assert!(lru.contains(&1));
        assert!(!lru.contains(&3));
        assert_eq!(lru.len(), 2);
    }

    #[test]
    fn test_eviction_order() {
        // The first inserted key is evicted when the count is exceeded.
        let lru: Lru<i32, i32> = Lru::with_pairs(2, [(1, 1), (2, 2)]);
        assert_eq!(lru.snapshot().keys().copied().collect::<Vec<_>>(), vec![1, 2]);
        lru.insert(3, 3);
        assert_eq!(lru.len(), 2);
        assert_eq!(lru.get(&1), None);
        assert_eq!(lru.get(&2), Some(2));
        assert_eq!(lru.get(&3), Some(3));
    }

    #[test]
    fn test_get_refreshes_recency() {
        let lru: Lru<i32, i32> = Lru::with_pairs(2, [(1, 1), (2, 2)]);
        // make 1 the most recently used
        assert_eq!(lru.get(&1), Some(1));
        lru.insert(3, 3);
        // 2 is now the least recently used
        assert_eq!(lru.get(&2), None);
        assert_eq!(lru.get(&1), Some(1));
        assert_eq!(lru.get(&3), Some(3));
    }

    #[test]
    fn test_reinsert_same_key() {
        let lru: Lru<&str, i32> = Lru::new(2);
        lru.insert("a", 1);
        lru.insert("b", 2);
        lru.insert("a", 10); // existing key: refreshed, not evicted
        assert_eq!(lru.get(&"a"), Some(10));
        assert_eq!(lru.get(&"b"), Some(2));
        assert_eq!(lru.len(), 2);
    }

    #[test]
    fn test_set_count_shrinks() {
        let lru: Lru<i32, i32> = Lru::with_pairs(3, [(1, 1), (2, 2), (3, 3)]);
        lru.set_count(1);
        assert_eq!(lru.count(), 1);
        assert_eq!(lru.len(), 1);
        assert_eq!(lru.snapshot().keys().copied().collect::<Vec<_>>(), vec![3]);
    }

    #[test]
    fn test_pop() {
        let lru: Lru<i32, i32> = Lru::with_pairs(3, [(1, 1), (2, 2)]);
        assert_eq!(lru.pop(&1), Some(1));
        assert_eq!(lru.pop(&1), None);
        assert_eq!(lru.len(), 1);
    }

    #[test]
    fn test_iter_is_lru_first() {
        let lru: Lru<i32, i32> = Lru::with_pairs(3, [(1, 1), (2, 2), (3, 3)]);
        assert_eq!(lru.get(&2), Some(2)); // 2 becomes MRU
        assert_eq!(lru.iter().collect::<Vec<_>>(), vec![1, 3, 2]);
    }

    #[test]
    fn test_clear() {
        let lru: Lru<i32, i32> = Lru::with_pairs(3, [(1, 1), (2, 2)]);
        lru.clear();
        assert!(lru.is_empty());
        assert_eq!(lru.len(), 0);
        assert_eq!(lru.get(&1), None);
    }

    #[test]
    #[should_panic(expected = "LRU needs a positive count")]
    fn test_zero_count_panics() {
        let _: Lru<i32, i32> = Lru::new(0);
    }
}
