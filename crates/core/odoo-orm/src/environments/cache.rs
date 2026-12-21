//! Port of `odoo/orm/environments.py`, the cache part (environments.py:1099-1407):
//! `CacheLayer` (the layered mapping of the registry-level caches), `Cache`
//! (the per-transaction field cache view) and `Starred` (the debug repr
//! helper).
//!
//! Layout of the per-field cache ([`FieldCache`]): Python stores, in
//! `transaction.field_data[field]`, a mapping id -> value — or, for
//! context-dependent fields, a mapping cache-key -> {id -> value} (see
//! `Field._get_cache_impl`, fields.py:1714). The port keeps the same shapes,
//! keyed by [`crate::fields::FieldKey`].

use std::fmt;
use std::sync::Arc;

use indexmap::IndexMap;
use odoo::prelude::*;

use odoo_tools::lru::Lru;

use crate::environments::Transaction;
use crate::fields::{FieldDef, FieldKey};
use crate::identifiers::Id;
use crate::records::{ContextReplace, Records};

/// The key of an entry of the registry-level caches (`ormcache`): the Python
/// key is a tuple of arbitrary hashable values; the port canonicalizes it as
/// the JSON of the values (see [`CacheKey::of`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct CacheKey(String);

impl CacheKey {
    /// The canonical key of a cache-entry value: the JSON of the value, which
    /// is deterministic for the hashable values Python accepts (scalars, ids,
    /// tuples of them).
    pub fn of(value: &Value) -> CacheKey {
        CacheKey(value.to_json().to_string())
    }

    /// A key made of a plain string (Python: any hashable as a dict key).
    pub fn raw(key: &str) -> CacheKey {
        CacheKey(format!("{key:?}"))
    }

    /// The JSON form of the key (for logging).
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The data of one registry-level cache (Python: the `LRU` the registry
/// stores in `registry_caches__`).
pub type CacheData = Lru<CacheKey, Value>;

/// What a [`CacheLayer`] reads through when a key is not in its own data:
/// either the registry's LRU (Python `MutableMapping` given at construction),
/// or another cache layer (Python `CacheLayer(None)` under a saved state).
///
/// The layer parents are shared (`Arc<Mutex<..>>`): Python *aliases* cache
/// layers across the savepoint stack — `state.ormcaches__[name]` and
/// `layer.parent` are the same object (environments.py:1048) — and Rust needs
/// shared ownership for that.
#[derive(Clone)]
pub enum CacheParent {
    /// The registry-level LRU.
    RegistryData(Arc<CacheData>),
    /// A stack of cache layers (savepoints).
    Layer(Arc<std::sync::Mutex<CacheLayer>>),
}

/// Layered mapping for caches (`environments.py:1099`). The transaction keeps
/// one `CacheLayer` per registry cache; savepoints push new layers that
/// `update_parent()` into their parent when they are merged, and whose
/// `restore_state()` drops the data of.
pub struct CacheLayer {
    /// The mapping this layer reads through when a key is missing
    /// (`self.parent`).
    pub parent: Option<CacheParent>,
    /// The data of this layer (`self.data`, an LRU of unbounded size in
    /// practice: `CacheLayer.count` is 999999).
    pub data: CacheData,
}

impl CacheLayer {
    /// The capacity Python gives the layer's LRU (`CacheLayer.count`).
    pub const COUNT: usize = 999_999;

    /// `CacheLayer(parent)`.
    pub fn new(parent: Option<CacheParent>) -> CacheLayer {
        CacheLayer { parent, data: CacheData::new(Self::COUNT) }
    }

    /// `__getitem__`: the value in this layer, else through the parent;
    /// Python raises `KeyError` when there is no parent left.
    pub fn get(&self, key: &CacheKey) -> Option<Value> {
        if let Some(value) = self.data.get(key) {
            return Some(value);
        }
        match &self.parent {
            Some(CacheParent::RegistryData(parent)) => parent.get(key),
            Some(CacheParent::Layer(parent)) => parent.lock().expect("cache layer lock").get(key),
            None => None,
        }
    }

    /// `__contains__`.
    pub fn contains(&self, key: &CacheKey) -> bool {
        self.get(key).is_some()
    }

    /// `__setitem__`: the value goes in this layer only.
    pub fn set(&mut self, key: CacheKey, value: Value) {
        self.data.insert(key, value);
    }

    /// `__iter__`: the parent's keys minus this layer's keys, then this
    /// layer's keys (Python yields `OrderedSet(parent.keys()) - keys` first).
    pub fn keys(&self) -> Vec<CacheKey> {
        let local = self.data.iter().collect::<Vec<_>>();
        match &self.parent {
            None => local,
            Some(CacheParent::RegistryData(parent)) => {
                let local_set: std::collections::HashSet<_> = local.iter().cloned().collect();
                parent
                    .iter()
                    .filter(|k| !local_set.contains(k))
                    .chain(local)
                    .collect()
            }
            Some(CacheParent::Layer(parent)) => {
                let local_set: std::collections::HashSet<_> = local.iter().cloned().collect();
                parent
                    .lock()
                    .expect("cache layer lock")
                    .keys()
                    .into_iter()
                    .filter(|k| !local_set.contains(k))
                    .chain(local)
                    .collect()
            }
        }
    }

    /// `__len__` (an approximation: the sum of the lengths, as in Python).
    pub fn len(&self) -> usize {
        let parent_len = match &self.parent {
            None => 0,
            Some(CacheParent::RegistryData(parent)) => parent.len(),
            Some(CacheParent::Layer(parent)) => parent.lock().expect("cache layer lock").len(),
        };
        self.data.len() + parent_len
    }

    /// Whether the layer is empty (approximation, like [`CacheLayer::len`]).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `snapshot`: the whole mapping, parent included (`dict(self)`).
    pub fn snapshot(&self) -> IndexMap<CacheKey, Value> {
        let mut result = IndexMap::new();
        for key in self.keys() {
            if let Some(value) = self.get(&key) {
                result.insert(key, value);
            }
        }
        result
    }

    /// `count`: the capacity of the layer's LRU (environments.py:1136).
    pub fn count(&self) -> usize {
        Self::COUNT
    }

    /// `clear()`: drop the data of this layer and of its parent chain (kept
    /// for the tests that put a `CacheLayer` on the registry, as in Python).
    pub fn clear(&mut self) {
        self.data.clear();
        // Python: `if self.parent is not None: self.parent = {}` — the parent
        // becomes an empty mapping, hiding the registry data behind it; the
        // port drops the link (a shared registry LRU cannot be cleared
        // through its `Arc`).
        self.parent = None;
    }

    /// `update_parent()`: move the data from this layer to the parent.
    pub fn update_parent(&mut self) {
        let entries = self.data.snapshot();
        if entries.is_empty() {
            return;
        }
        match self.parent.as_ref() {
            None => {} // Python: `if self.parent is None: return`
            Some(CacheParent::RegistryData(parent)) => {
                // the LRU takes `&self` (internal mutex)
                for (key, value) in entries {
                    parent.insert(key, value);
                }
                self.data.clear();
            }
            Some(CacheParent::Layer(parent)) => {
                let parent = parent.lock().expect("cache layer lock");
                for (key, value) in entries {
                    parent.data.insert(key, value);
                }
                self.data.clear();
            }
        }
    }
}

impl fmt::Debug for CacheLayer {
    /// Python's `__str__`: the sizes of the layers down the chain.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut sizes = vec![self.data.len()];
        let mut parent = self.parent.clone();
        while let Some(layer) = parent {
            match &layer {
                CacheParent::RegistryData(data) => {
                    sizes.push(data.len());
                    break;
                }
                CacheParent::Layer(inner) => {
                    let inner = inner.lock().expect("cache layer lock");
                    sizes.push(inner.data.len());
                    parent = inner.parent.clone();
                }
            }
        }
        f.debug_struct("CacheLayer").field("layers", &sizes).finish()
    }
}

/// The cache data of one field (`Field._get_cache`, fields.py:1700): a
/// mapping from record id to value — or, for context-dependent fields, from
/// cache key to such a mapping (`Field._get_cache_impl`, fields.py:1714).
#[derive(Clone)]
pub enum FieldCache {
    /// A plain id -> value mapping.
    Plain(IndexMap<Id, Value>),
    /// A cache-key -> id -> value mapping (context-dependent fields; the key
    /// is `env.cache_key(field)`).
    Contextual(IndexMap<CacheKey, IndexMap<Id, Value>>),
}

impl FieldCache {
    /// An empty cache of the given kind.
    pub fn empty(contextual: bool) -> FieldCache {
        if contextual {
            FieldCache::Contextual(IndexMap::new())
        } else {
            FieldCache::Plain(IndexMap::new())
        }
    }

    /// The ids that have a value in this cache — for a contextual cache, the
    /// ids of the sub-cache selected by ``key`` when given, else the ids of
    /// all the sub-caches (`Field._get_all_cache_ids`, fields.py:1737).
    pub fn ids(&self, key: Option<&CacheKey>) -> Vec<Id> {
        match self {
            FieldCache::Plain(cache) => cache.keys().cloned().collect(),
            FieldCache::Contextual(caches) => match key {
                Some(key) => caches.get(key).map(|cache| cache.keys().cloned().collect()).unwrap_or_default(),
                None => {
                    // Python: `collections.ChainMap(*cache.values())`
                    let mut ids = Vec::new();
                    let mut seen = std::collections::HashSet::new();
                    for cache in caches.values() {
                        for id in cache.keys() {
                            if seen.insert(id.clone()) {
                                ids.push(id.clone());
                            }
                        }
                    }
                    ids
                }
            },
        }
    }

    /// The value of one id (`None` when absent).
    fn get_by(&self, key: Option<&CacheKey>, id: &Id) -> Option<&Value> {
        match self {
            FieldCache::Plain(cache) => cache.get(id),
            FieldCache::Contextual(caches) => caches.get(key?).and_then(|cache| cache.get(id)),
        }
    }

    /// Set the value of one id, creating the intermediate mappings as needed.
    fn set(&mut self, key: Option<CacheKey>, id: Id, value: Value) {
        match self {
            FieldCache::Plain(cache) => {
                cache.insert(id, value);
            }
            FieldCache::Contextual(caches) => {
                caches
                    .entry(key.expect("contextual cache requires a cache key"))
                    .or_default()
                    .insert(id, value);
            }
        }
    }

    /// Remove one id (`Field._invalidate_cache`, fields.py:1734); without a
    /// cache key, remove it from every sub-cache.
    fn remove(&mut self, key: Option<&CacheKey>, id: &Id) {
        match self {
            FieldCache::Plain(cache) => {
                cache.shift_remove(id);
            }
            FieldCache::Contextual(caches) => match key {
                Some(key) => {
                    if let Some(cache) = caches.get_mut(key) {
                        cache.shift_remove(id);
                    }
                }
                None => {
                    for cache in caches.values_mut() {
                        cache.shift_remove(id);
                    }
                }
            },
        }
    }

    /// Clear every mapping (`Field._invalidate_cache(ids=None)`).
    fn clear(&mut self) {
        match self {
            FieldCache::Plain(cache) => cache.clear(),
            FieldCache::Contextual(caches) => caches.clear(),
        }
    }
}

/// Implementation of the cache of records (`Cache`, environments.py:1174): a
/// view over the transaction's `field_data`, partitioned by field then by
/// record.
///
/// The methods that may need the environment's cache key (context-dependent
/// fields) are `async`: computing `env.cache_key(field)` may resolve
/// `env.company`, which is a field read in the port (see the status file).
pub struct Cache {
    transaction: Transaction,
}

impl Cache {
    /// `Cache(transaction)`.
    pub fn new(transaction: Transaction) -> Cache {
        Cache { transaction }
    }

    /// The transaction this cache is a view of.
    pub fn transaction(&self) -> &Transaction {
        &self.transaction
    }

    /// Whether ``field`` is context-dependent (`field in
    /// env._field_depends_context`, fields.py:1719).
    fn is_context_dependent(&self, field: &FieldKey) -> bool {
        self.transaction
            .registry()
            .field_depends_context
            .get(field)
            .is_some_and(|keys| !keys.is_empty())
    }

    /// The environment-specific part of the cache key, `None` for fields that
    /// do not depend on the context.
    async fn field_cache_key(&self, env: &crate::environments::Environment, field: &FieldDef) -> OdooResult<Option<CacheKey>> {
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        if !self.is_context_dependent(&field_key) {
            return Ok(None);
        }
        let key = env.cache_key(field).await?;
        Ok(Some(CacheKey::of(&Value::Array(key))))
    }

    /// `Field._get_cache(env)` (fields.py:1700): make sure the field has a
    /// cache entry (Python: `env.transaction.field_data[self]` on a
    /// defaultdict; `_get_field_cache` / `_set_field_cache` of
    /// environments.py:1219/1223).
    pub async fn ensure_field_cache(&self, env: &crate::environments::Environment, field: &FieldDef) -> OdooResult<()> {
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        let contextual = self.is_context_dependent(&field_key);
        // Python also selects the (possibly empty) sub-cache of the current
        // environment: `cache.setdefault(env.cache_key(self), {})`
        let key = self.field_cache_key(env, field).await?;
        let mut data = self.transaction.lock();
        let cache = data.field_data.entry(field_key).or_insert_with(|| FieldCache::empty(contextual));
        if let (Some(key), FieldCache::Contextual(caches)) = (key, cache) {
            caches.entry(key).or_default();
        }
        Ok(())
    }

    /// `cache.contains(record, field)`: whether ``record`` has a value for
    /// ``field`` (environments.py:1227).
    pub async fn contains(&self, record: &Records, field: &FieldDef) -> OdooResult<bool> {
        let id = record.id()?;
        let key = self.field_cache_key(record.env(), field).await?;
        let data = self.transaction.lock();
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        Ok(data
            .field_data
            .get(&field_key)
            .map(|cache| cache.get_by(key.as_ref(), &id).is_some())
            .unwrap_or(false))
    }

    /// `cache.contains_field(field)`: whether ``field`` has a value for at
    /// least one record (environments.py:1231).
    pub fn contains_field(&self, field: &FieldKey) -> bool {
        let data = self.transaction.lock();
        match data.field_data.get(field) {
            None => false,
            // 'cache' keys are tuples if 'field' is context-dependent, record
            // ids otherwise; Python checks `any(value for value in
            // cache.values())` for context-dependent fields
            Some(FieldCache::Plain(cache)) => !cache.is_empty(),
            Some(FieldCache::Contextual(caches)) => caches.values().any(|cache| !cache.is_empty()),
        }
    }

    /// `cache.get(record, field)`: the value of ``field`` for ``record``;
    /// Python raises `CacheMiss` when absent (environments.py:1241). Python
    /// reads `record._ids[0]` (no singleton check — `get` on a multi
    /// recordset returns the first record's value).
    pub async fn get(&self, record: &Records, field: &FieldDef) -> OdooResult<Value> {
        let id = record.ids().first().cloned().ok_or_else(|| {
            OdooError::cache_miss(format!("{}: no ids", record))
        })?;
        let key = self.field_cache_key(record.env(), field).await?;
        let data = self.transaction.lock();
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        match data
            .field_data
            .get(&field_key)
            .and_then(|cache| cache.get_by(key.as_ref(), &id))
        {
            Some(value) => Ok(value.clone()),
            None => Err(OdooError::cache_miss(format!(
                "{}: no value in cache for {}",
                record,
                field.display_name(),
            ))),
        }
    }

    /// `cache.get(record, field, default)`: the value, or ``default``.
    pub async fn get_or(&self, record: &Records, field: &FieldDef, default: Value) -> OdooResult<Value> {
        let id = record.ids().first().cloned().ok_or_else(|| {
            OdooError::cache_miss(format!("{}: no ids", record))
        })?;
        let key = self.field_cache_key(record.env(), field).await?;
        let data = self.transaction.lock();
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        Ok(data
            .field_data
            .get(&field_key)
            .and_then(|cache| cache.get_by(key.as_ref(), &id))
            .cloned()
            .unwrap_or(default))
    }

    /// `cache.set(record, field, value, dirty=False)`: set the value of
    /// ``field`` for ``record`` — `Field._update_cache` (fields.py:1783).
    ///
    /// One can normally make a clean field dirty but not the other way
    /// around; updating a dirty field without ``dirty=True`` is a programming
    /// error and logs an error.
    pub async fn set(&self, record: &Records, field: &FieldDef, value: Value, dirty: bool) -> OdooResult<()> {
        let key = self.field_cache_key(record.env(), field).await?;
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        let mut data = self.transaction.lock();
        let cache = data
            .field_data
            .entry(field_key.clone())
            .or_insert_with(|| FieldCache::empty(key.is_some()));
        for id in record.ids() {
            cache.set(key.clone(), id.clone(), value.clone());
        }
        // dirty only makes sense for stored column fields
        if field.column_type().is_some() && field.store == Some(true) {
            if dirty {
                data.field_dirty
                    .entry(field_key)
                    .or_default()
                    .update(record.ids().iter().filter(|id| id.is_truthy()).cloned());
            } else {
                let dirty_ids = data.field_dirty.get(&field_key);
                if dirty_ids.is_some_and(|ids| ids.iter().any(|id| record.ids().contains(id))) {
                    log::error!(
                        "Field._update_cache() updating the value on {}.{} where dirty flag is already set",
                        record,
                        field.name,
                    );
                }
            }
        }
        Ok(())
    }

    /// `cache.update(records, field, values, dirty=False)`: set the values of
    /// ``field`` for several ``records`` (environments.py:1262).
    pub async fn update(&self, records: &Records, field: &FieldDef, values: Vec<Value>, dirty: bool) -> OdooResult<()> {
        // Python: `zip(records, values)` — the shortest wins
        for (index, record) in records.iter().enumerate() {
            let Some(value) = values.get(index) else { break };
            self.set(&record, field, value.clone(), dirty).await?;
        }
        Ok(())
    }

    /// `cache.update_raw(...)`: a variant of [`Cache::update`] without the
    /// logic for translated fields — here, the `prefetch_langs` context of
    /// translated fields (environments.py:1274).
    pub async fn update_raw(&self, records: &Records, field: &FieldDef, values: Vec<Value>, dirty: bool) -> OdooResult<()> {
        let records = if field.is_translated() {
            records.with_context(vals! {"prefetch_langs": true})
        } else {
            records.clone()
        };
        self.update(&records, field, values, dirty).await
    }

    /// `cache.remove(record, field)`: remove the value of ``field`` for
    /// ``record`` (environments.py:1283).
    pub async fn remove(&self, record: &Records, field: &FieldDef) -> OdooResult<()> {
        let id = record.id()?;
        let key = self.field_cache_key(record.env(), field).await?;
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        let mut data = self.transaction.lock();
        // Python: `assert record.id not in self.transaction.field_dirty.get(field, ())`
        debug_assert!(!data
            .field_dirty
            .get(&field_key)
            .is_some_and(|ids| ids.contains(&id)));
        if let Some(cache) = data.field_data.get_mut(&field_key) {
            cache.remove(key.as_ref(), &id);
        }
        Ok(())
    }

    /// `cache.get_values(records, field)`: the cached values of ``field`` for
    /// ``records`` (environments.py:1292).
    pub async fn get_values(&self, records: &Records, field: &FieldDef) -> OdooResult<Vec<Value>> {
        let key = self.field_cache_key(records.env(), field).await?;
        let data = self.transaction.lock();
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        let mut values = Vec::new();
        if let Some(cache) = data.field_data.get(&field_key) {
            for id in records.ids() {
                if let Some(value) = cache.get_by(key.as_ref(), id) {
                    values.push(value.clone());
                }
            }
        }
        Ok(values)
    }

    /// `cache.get_fields(record)`: the fields with a value for ``record``
    /// (environments.py:1301).
    pub async fn get_fields(&self, record: &Records) -> OdooResult<Vec<FieldDef>> {
        let id = record.id()?;
        let fields: Vec<(String, FieldDef)> = record
            .class()
            .fields
            .iter()
            .filter(|(name, _)| name.as_str() != "id")
            .map(|(_, field)| (field.name.clone(), field.clone()))
            .collect();
        let mut result = Vec::new();
        for (_, field) in fields {
            let key = self.field_cache_key(record.env(), &field).await?;
            let data = self.transaction.lock();
            let field_key = crate::fields::field_key(&field.model_name, &field.name);
            if data
                .field_data
                .get(&field_key)
                .is_some_and(|cache| cache.get_by(key.as_ref(), &id).is_some())
            {
                drop(data);
                result.push(field);
            }
        }
        Ok(result)
    }

    /// `cache.get_records(model, field, all_contexts=False)`: the records of
    /// ``model`` that have a value for ``field`` (environments.py:1307).
    pub async fn get_records(&self, model: &Records, field: &FieldDef, all_contexts: bool) -> OdooResult<Records> {
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        let contextual = self.is_context_dependent(&field_key);
        let ids: Vec<Id> = {
            let data = self.transaction.lock();
            match data.field_data.get(&field_key) {
                None => Vec::new(),
                Some(cache) => {
                    if all_contexts && contextual {
                        cache.ids(None)
                    } else {
                        let key = self.field_cache_key(model.env(), field).await?;
                        cache.ids(key.as_ref())
                    }
                }
            }
        };
        Ok(model.browse(ids))
    }

    /// `cache.get_missing_ids(records, field)`: the ids of ``records`` that
    /// have no value for ``field`` — `Field._cache_missing_ids`
    /// (fields.py:1745).
    pub async fn get_missing_ids(&self, records: &Records, field: &FieldDef) -> OdooResult<Vec<Id>> {
        let key = self.field_cache_key(records.env(), field).await?;
        let data = self.transaction.lock();
        let field_key = crate::fields::field_key(&field.model_name, &field.name);
        Ok(match data.field_data.get(&field_key) {
            None => records.ids().to_vec(),
            Some(cache) => records
                .ids()
                .iter()
                .filter(|id| cache.get_by(key.as_ref(), id).is_none())
                .cloned()
                .collect(),
        })
    }

    /// `cache.invalidate(spec=None)`: invalidate the cache, partially or
    /// totally depending on ``spec`` (`[(field, ids), (field, None), ...]`)
    /// — the partial form is `Field._invalidate_cache` (fields.py:1723).
    pub async fn invalidate(&self, spec: Option<InvalidateSpec>) -> OdooResult<()> {
        let Some(spec) = spec else {
            self.transaction.invalidate_field_data();
            return Ok(());
        };
        let mut data = self.transaction.lock();
        for (field, ids) in spec {
            let Some(cache) = data.field_data.get_mut(&field) else { continue };
            match ids {
                None => cache.clear(),
                Some(ids) => {
                    for id in ids {
                        cache.remove(None, &id);
                    }
                }
            }
        }
        Ok(())
    }

    /// `cache.clear()`: invalidate the cache and its dirty flags
    /// (environments.py:1345).
    pub fn clear(&self) {
        let mut data = self.transaction.lock();
        data.field_data.clear();
        data.field_dirty.clear();
        data.field_data_patches.clear();
    }

    /// `cache.check(env)`: check the consistency of the cache for the given
    /// environment (environments.py:1351) — a debugging tool that compares
    /// the cached values with the database.
    pub async fn check(&self, env: &crate::environments::Environment) -> OdooResult<()> {
        let mut invalids: Vec<String> = Vec::new();
        let depends_context = env.registry().field_depends_context.clone();
        let entries: Vec<(FieldKey, FieldCache)> = {
            let data = self.transaction.lock();
            data.field_data.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        for (field_key, field_cache) in entries {
            let class = env.registry().get_model(&field_key.0)?;
            let Some(field) = class.field(&field_key.1) else { continue };
            // check column fields only
            if field.store != Some(true) || field.column_type().is_none() || field.is_translated() || field.company_dependent {
                continue;
            }
            let model = env.model(&field_key.0);
            if depends_context.contains_key(&field_key) {
                let FieldCache::Contextual(caches) = &field_cache else { continue };
                for (cache_key, inner_cache) in caches {
                    // reconstruct the context from the canonical key
                    let json: serde_json::Value = serde_json::from_str(cache_key.as_str())
                        .map_err(|e| OdooError::internal(format!("bad cache key: {e}")))?;
                    let key_values = Value::from_json(json);
                    let key_values = key_values.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
                    let mut context: Object = depends_context[&field_key]
                        .iter()
                        .cloned()
                        .zip(key_values)
                        .collect();
                    if let Some(company) = context.shift_remove("company") {
                        // the cache key 'company' actually comes from context
                        // key 'allowed_company_ids' (see env.cache_key())
                        context.insert("allowed_company_ids".into(), v!([company]));
                    }
                    let model = model.with_context(ContextReplace(context));
                    self.check_cache(&model, field, inner_cache, &mut invalids).await?;
                }
            } else {
                let FieldCache::Plain(cache) = &field_cache else { continue };
                self.check_cache(&model, field, cache, &mut invalids).await?;
            }
        }
        if !invalids.is_empty() {
            log::warn!("Invalid cache: {}", invalids.join("; "));
        }
        Ok(())
    }

    /// The `process()` closure of `Cache.check` (environments.py:1356).
    async fn check_cache(
        &self,
        model: &Records,
        field: &FieldDef,
        cache: &IndexMap<Id, Value>,
        invalids: &mut Vec<String>,
    ) -> OdooResult<()> {
        // ignore new records and records to flush
        let dirty_ids = self
            .transaction
            .lock()
            .field_dirty
            .get(&crate::fields::field_key(&field.model_name, &field.name))
            .cloned();
        let ids: Vec<Id> = cache
            .keys()
            .filter(|id| id.is_truthy() && !dirty_ids.as_ref().is_some_and(|set| set.contains(id)))
            .cloned()
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        // select the column for the given ids
        let sql = odoo_tools::sql::SQL::format(
            "SELECT %s, %s FROM %s WHERE %s IN %s",
            [
                odoo_tools::sql::SqlArg::from(odoo::sql_db::quote_identifier("id")),
                odoo_tools::sql::SqlArg::from(odoo::sql_db::quote_identifier(field.name.as_str())),
                odoo_tools::sql::SqlArg::from(odoo::sql_db::quote_identifier(model.class().table().as_str())),
                odoo_tools::sql::SqlArg::from(odoo::sql_db::quote_identifier("id")),
                odoo_tools::sql::SqlArg::from(Value::Tuple(
                    ids.iter().map(|id| Value::Int(id.as_i64().unwrap_or(0))).collect(),
                )),
            ],
        )?;
        let rows = model.env().execute_query(&sql).await?;
        // compare returned values with corresponding values in cache
        for row in rows {
            let id = row.first().and_then(Value::as_i64).map(Id::Db);
            let (Some(id), Some(value)) = (id, row.get(1)) else { continue };
            let Some(cached) = cache.get(&id) else { continue };
            if value.py_eq(cached) || (!value.is_truthy() && !cached.is_truthy()) {
                continue;
            }
            invalids.push(format!(
                "({}, {}): cached {} != fetched {}",
                model,
                field.display_name(),
                cached.py_repr(),
                value.py_repr(),
            ));
        }
        Ok(())
    }
}

/// Simple helper to ``repr`` a value with a star suffix (`Starred`,
/// environments.py:1399): the cache debug view marks dirty entries.
pub struct Starred(pub Value);

impl fmt::Display for Starred {
    /// `__repr__`: `f"{self.value!r}*"` — the Python repr of the value with a
    /// star.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}*", self.0.py_repr())
    }
}

/// The `spec` of [`Cache::invalidate`]: `[(field, ids), (field, None), ...]`
/// — `ids` of `None` invalidates the field everywhere.
pub type InvalidateSpec = Vec<(FieldKey, Option<Vec<Id>>)>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    fn test_env() -> (Environment, Arc<Registry>) {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), crate::fields::FieldDef::id());
        let mut name = crate::fields::FieldDef::char("name").store(true);
        name.setup_attrs("res.partner", "name");
        class.fields.insert("name".into(), name);
        registry.models.insert("res.partner".into(), Arc::new(class));
        // a seeded registry cache, as `setup_signaling` would create
        registry.registry_caches().insert(
            "default".to_string(),
            (0, Arc::new(CacheData::new(8192))),
        );
        let registry = Arc::new(registry);
        (Environment::detached(Arc::clone(&registry)), registry)
    }

    #[test]
    fn test_cache_layer_layering() {
        let registry_data = Arc::new(CacheData::new(10));
        registry_data.insert(CacheKey::of(&v!(1)), v!("registry"));

        let mut layer = CacheLayer::new(Some(CacheParent::RegistryData(Arc::clone(&registry_data))));
        layer.set(CacheKey::of(&v!(2)), v!("local"));
        // reads go through the parent
        assert_eq!(layer.get(&CacheKey::of(&v!(1))).and_then(|v| v.as_str().map(str::to_string)), Some("registry".into()));
        assert_eq!(layer.get(&CacheKey::of(&v!(2))), Some(v!("local")));
        assert!(layer.contains(&CacheKey::of(&v!(1))));
        // keys: parent first (minus local), then local
        assert_eq!(layer.keys(), vec![CacheKey::of(&v!(1)), CacheKey::of(&v!(2))]);
        assert_eq!(layer.len(), 2);
        assert_eq!(layer.count(), CacheLayer::COUNT);
        assert_eq!(layer.snapshot().len(), 2);

        // update_parent pushes the local data into the registry LRU
        layer.update_parent();
        assert_eq!(layer.data.len(), 0);
        assert_eq!(registry_data.get(&CacheKey::of(&v!(2))), Some(v!("local")));

        // layered cache layers (savepoints): the parent is a shared layer
        let mut base = CacheLayer::new(None);
        base.set(CacheKey::of(&v!(3)), v!("base"));
        let base = Arc::new(std::sync::Mutex::new(base));
        let mut child = CacheLayer::new(Some(CacheParent::Layer(Arc::clone(&base))));
        child.set(CacheKey::of(&v!(4)), v!("child"));
        assert_eq!(child.keys().len(), 2);
        child.update_parent();
        assert_eq!(child.data.len(), 0);
        let CacheParent::Layer(parent) = child.parent.as_ref().unwrap() else { panic!() };
        assert_eq!(parent.lock().unwrap().get(&CacheKey::of(&v!(4))), Some(v!("child")));
        // the parent keeps its own data
        assert_eq!(base.lock().unwrap().get(&CacheKey::of(&v!(3))), Some(v!("base")));
        // clear clears the whole chain
        child.clear();
        assert!(child.get(&CacheKey::of(&v!(3))).is_none());
        assert!(child.parent.is_none());
    }

    #[test]
    fn test_cache_key_forms() {
        // CacheKey::of canonicalizes a value; CacheKey::raw makes a plain key
        assert_eq!(CacheKey::of(&v!((1, "x"))), CacheKey::of(&v!((1, "x"))));
        assert_ne!(CacheKey::of(&v!((1, "x"))), CacheKey::of(&v!((1, "y"))));
        assert_eq!(CacheKey::raw("invalidated_in_setup").as_str(), "\"invalidated_in_setup\"");
    }

    #[tokio::test]
    async fn test_field_cache_get_set_remove() {
        let (env, registry) = test_env();
        let recs = env.model("res.partner").browse(vec![Id::Db(1), Id::Db(2)]);
        let field = registry.get_model("res.partner").unwrap().get_field("name").unwrap().clone();
        let cache = env.cache();
        let field_key = crate::fields::field_key("res.partner", "name");

        // missing values raise CacheMiss (the odoo.exceptions.CacheMiss
        // equivalent), get_or falls back
        assert!(cache.get(&recs, &field).await.is_err());
        assert_eq!(cache.get_or(&recs, &field, v!("default")).await.unwrap(), v!("default"));
        assert!(!cache.contains_field(&field_key));

        // set values per record
        cache.set(&recs.browse(1), &field, v!("Alice"), false).await.unwrap();
        cache.set(&recs.browse(2), &field, v!("Bob"), true).await.unwrap();
        assert_eq!(cache.get(&recs.browse(1), &field).await.unwrap(), v!("Alice"));
        assert_eq!(cache.get_or(&recs.browse(2), &field, null).await.unwrap(), v!("Bob"));
        assert!(cache.contains(&recs.browse(1), &field).await.unwrap());
        assert!(cache.contains_field(&field_key));
        // the dirty flag of record 2
        assert!(env.transaction().lock().field_dirty[&field_key].contains(&Id::Db(2)));
        assert!(!env.transaction().lock().field_dirty[&field_key].contains(&Id::Db(1)));

        // update: zip records/values
        cache.update(&recs, &field, vec![v!("A2"), v!("B2")], false).await.unwrap();
        assert_eq!(cache.get(&recs.browse(1), &field).await.unwrap(), v!("A2"));
        // updating a dirty field without dirty=True logs an error (no raise)
        cache.update(&recs, &field, vec![v!("A3"), v!("B3")], false).await.unwrap();

        // get_values / get_missing_ids / get_fields / get_records
        assert_eq!(cache.get_values(&recs, &field).await.unwrap(), vec![v!("A3"), v!("B3")]);
        let missing = cache.get_missing_ids(&recs.browse(vec![Id::Db(1), Id::Db(9)]), &field).await.unwrap();
        assert_eq!(missing, vec![Id::Db(9)]);
        let fields = cache.get_fields(&recs.browse(1)).await.unwrap();
        assert_eq!(fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["name"]);
        let records = cache.get_records(&recs, &field, false).await.unwrap();
        assert_eq!(records.ids(), recs.ids());

        // remove
        cache.remove(&recs.browse(1), &field).await.unwrap();
        assert!(!cache.contains(&recs.browse(1), &field).await.unwrap());
        assert_eq!(cache.get_missing_ids(&recs, &field).await.unwrap(), vec![Id::Db(1)]);

        // partial invalidate
        cache.invalidate(Some(vec![(field_key.clone(), Some(vec![Id::Db(2)]))])).await.unwrap();
        assert!(!cache.contains(&recs.browse(2), &field).await.unwrap());
        // full invalidate through the cache
        cache.set(&recs.browse(1), &field, v!("Alice"), false).await.unwrap();
        cache.invalidate(None).await.unwrap();
        assert!(!cache.contains_field(&field_key));
    }

    #[tokio::test]
    async fn test_field_cache_contextual() {
        // a registry where 'name' is context-dependent (as registry setup
        // would declare it)
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), crate::fields::FieldDef::id());
        let mut name = crate::fields::FieldDef::char("name");
        name.setup_attrs("res.partner", "name");
        class.fields.insert("name".into(), name);
        registry.models.insert("res.partner".into(), Arc::new(class));
        registry
            .field_depends_context
            .insert(crate::fields::field_key("res.partner", "name"), vec!["lang".to_string()]);
        let registry = Arc::new(registry);
        let env = Environment::detached(Arc::clone(&registry));
        let recs = env.model("res.partner").browse(1);
        let field = registry.get_model("res.partner").unwrap().get_field("name").unwrap().clone();
        let cache = env.cache();

        // values are keyed by the env's cache key: two envs with different
        // contexts have different values
        let fr = env.derived(None, Some(vals! {"lang": "fr_FR"}), None).unwrap();
        let en = env.derived(None, Some(vals! {"lang": "en_US"}), None).unwrap();
        cache.set(&fr.model("res.partner").browse(1), &field, v!("bonjour"), false).await.unwrap();
        cache.set(&en.model("res.partner").browse(1), &field, v!("hello"), false).await.unwrap();
        assert_eq!(cache.get(&fr.model("res.partner").browse(1), &field).await.unwrap(), v!("bonjour"));
        assert_eq!(cache.get(&en.model("res.partner").browse(1), &field).await.unwrap(), v!("hello"));
        // the records with a value in any context
        let all = cache.get_records(&recs, &field, true).await.unwrap();
        assert_eq!(all.ids(), &[Id::Db(1)]);
        // the recordset in one context only sees its own value (Python:
        // `get_records(model.env)` uses the passed environment's cache key —
        // the base env here has no lang, so its own sub-cache is empty)
        let fr_only = cache.get_records(&fr.model("res.partner"), &field, false).await.unwrap();
        assert_eq!(fr_only.ids(), &[Id::Db(1)]);
        let base_only = cache.get_records(&recs, &field, false).await.unwrap();
        assert!(base_only.is_empty());
    }

    #[test]
    fn test_starred_display() {
        assert_eq!(format!("{}", Starred(v!(5))), "5*");
        assert_eq!(format!("{}", Starred(v!("x"))), "'x'*");
    }
}
