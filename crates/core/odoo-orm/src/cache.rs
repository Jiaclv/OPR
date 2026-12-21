//! Port of `odoo/orm/cache.py` (unit: orm-core): the `ormcache` /
//! `ormcache_counter` decorators of the model methods, whose results the
//! registry caches across requests, keyed by expressions referring to the
//! signature of the decorated method:
//!
//! ```python
//! @ormcache('model_name', 'mode')
//! def _compute_domain(self, model_name, mode="read"): ...
//! ```
//!
//! Methods implementing this decorator should never return a Recordset,
//! because the underlying cursor will eventually be closed and raise a
//! `psycopg2.InterfaceError`.
//!
//! Port notes (see the status file):
//! - `determine_key` builds a lambda from the method signature and evaluates
//!   it with `unsafe_eval`; Rust has no runtime evaluation, so the key is
//!   computed from the expressions of [`crate::decorators::OrmcacheSpec`]
//!   against a fixed set of `self.*` attributes plus the call arguments
//!   (keyword arguments first, then positional by index).
//! - the signal/threading machinery of `log_ormcache_stats` is dropped;
//!   the function logs the current stats directly.
//! - `get_cache_size` estimates the size of a cached `Value` (Python walks
//!   the object graph with `sys.getsizeof`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use odoo::prelude::*;

use crate::decorators::OrmcacheSpec;
use crate::environments::cache::{CacheKey, CacheLayer};
use crate::environments::Transaction;
use crate::method::{Method, MethodCtx, MethodFn, Ret};
use crate::model_class::MethodChain;
use crate::records::Records;

/// Statistic counters for cache entries (`ormcache_counter`, cache.py:28).
#[derive(Clone, Debug, Default)]
pub struct OrmcacheCounter {
    /// Cache hits.
    pub hit: u64,
    /// Cache misses.
    pub miss: u64,
    /// Errors computing a cache key.
    pub err: u64,
    /// Time spent generating values (seconds).
    pub gen_time: f64,
    /// The name of the cache the entries live in.
    pub cache_name: String,
    /// Hits that are the first of this transaction for the key.
    pub tx_hit: u64,
    /// Misses that are the first of this transaction for the key.
    pub tx_miss: u64,
    /// Transaction key errors.
    pub tx_err: u64,
}

impl OrmcacheCounter {
    /// `counter.ratio`: `100.0 * self.hit / (self.hit + self.miss or 1)`.
    pub fn ratio(&self) -> f64 {
        100.0 * self.hit as f64 / (self.hit + self.miss).max(1) as f64
    }

    /// `counter.tx_ratio`.
    pub fn tx_ratio(&self) -> f64 {
        100.0 * self.tx_hit as f64 / (self.tx_hit + self.tx_miss).max(1) as f64
    }

    /// `counter.tx_calls`.
    pub fn tx_calls(&self) -> u64 {
        self.tx_hit + self.tx_miss
    }
}

/// Statistic counters dictionary, maps (dbname, method name) to counter
/// (`_COUNTERS`, cache.py:55).
static COUNTERS: OnceLock<Mutex<HashMap<(String, &'static str), OrmcacheCounter>>> = OnceLock::new();

fn counters() -> MutexGuard<'static, HashMap<(String, &'static str), OrmcacheCounter>> {
    COUNTERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The counter of one method, created on demand (Python: a defaultdict).
fn counter_for(db_name: &str, method_name: &'static str) -> (String, &'static str) {
    let key = (db_name.to_string(), method_name);
    let mut counters = counters();
    counters.entry(key.clone()).or_default();
    key
}

/// LRU cache decorator for model methods (`ormcache`, cache.py:59): bound to
/// one method, it looks the call up in the transaction's ormcache layer named
/// by the spec, and calls the method on a miss.
pub struct OrmCache {
    /// The name of the registry cache the results go into
    /// (`ormcache(cache=...)`, one of `registry._REGISTRY_CACHES`).
    pub cache_name: String,
    /// The key expressions (`ormcache(*args)`).
    pub keys: Vec<String>,
    /// The decorated method (`self.method`), bound at construction.
    method: MethodFn,
    /// The name of the decorated method (the counters key, Python: the
    /// function object).
    pub method_name: &'static str,
    /// A single-method chain, for calling the method with the calling
    /// convention (`super()` correctly reports "no super implementation",
    /// like Python where the ormcache wrapper hides the MRO).
    chain: Arc<MethodChain>,
}

impl OrmCache {
    /// `ormcache(*args, cache='default')` bound to a method (`__call__`):
    /// build the cache object for one method from its spec.
    pub fn new(spec: OrmcacheSpec, method_name: &'static str, method: MethodFn) -> OrmCache {
        // Python: `assert not hasattr(self, 'method')` — one ormcache per
        // method; the port binds the method at construction, so the assertion
        // holds by construction.
        OrmCache {
            cache_name: spec.cache_name,
            keys: spec.keys,
            method,
            method_name,
            chain: Arc::new(MethodChain::from_methods(vec![Method::new(method_name, method)])),
        }
    }

    /// The bound method, for the dispatcher.
    pub fn method(&self) -> MethodFn {
        self.method
    }

    /// `determine_key()` + `self.key(*args)`: the cache key of a call — the
    /// tuple `('self._name', method, *key_expressions)` (cache.py:136).
    ///
    /// The expressions are evaluated against the call:
    /// - `self._name` -> the model name;
    /// - `self._uid` / `self.env.uid` -> the user id;
    /// - `self.env.su` -> the superuser flag;
    /// - `self.env.cr.dbname` -> the database name;
    /// - `self.env.lang` -> the context lang;
    /// - any other expression -> a call argument, by keyword name first, then
    ///   positionally (the positional index is the rank of the expression
    ///   among the non-`self` ones — the closest stand-in for the Python
    ///   lambda built from the method signature).
    pub fn key(&self, recs: &Records, args: &[Value], kwargs: &Object) -> OdooResult<Vec<Value>> {
        let mut key = Vec::with_capacity(self.keys.len() + 2);
        key.push(Value::from(recs.model_name()));
        key.push(Value::from(self.method_name));
        let mut positional = 0usize;
        for expression in &self.keys {
            key.push(self.evaluate(expression, recs, args, kwargs, &mut positional)?);
        }
        Ok(key)
    }

    /// Evaluate one key expression (see [`OrmCache::key`]).
    fn evaluate(
        &self,
        expression: &str,
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        positional: &mut usize,
    ) -> OdooResult<Value> {
        match expression {
            "self._name" => Ok(Value::from(recs.model_name())),
            "self._uid" | "self.env.uid" => Ok(Value::from(recs.env().uid())),
            "self.env.su" => Ok(Value::from(recs.env().su())),
            "self.env.cr.dbname" => Ok(Value::from(recs.env().cr().dbname())),
            "self.env.lang" => Ok(recs.env().context().get("lang").cloned().unwrap_or(null)),
            _ => {
                // a parameter of the method: keyword first, then positional
                if let Some(value) = kwargs.get(expression) {
                    return Ok(value.clone());
                }
                let value = args.get(*positional).cloned().ok_or_else(|| {
                    OdooError::internal(format!(
                        "ormcache key expression {expression:?} of method {:?} has no corresponding argument",
                        self.method_name,
                    ))
                })?;
                *positional += 1;
                Ok(value)
            }
        }
    }

    /// The transaction layer the entries live in (`model.env.transaction.
    /// ormcaches__[self.cache_name]`); a missing layer is an error (Python
    /// raises through the `TypeError` of a closed transaction).
    fn layer(&self, recs: &Records) -> OdooResult<Arc<Mutex<CacheLayer>>> {
        let transaction = recs.env().transaction();
        let layer = transaction.lock().ormcaches.get(self.cache_name.as_str()).cloned();
        match layer {
            Some(layer) => Ok(layer),
            None => Err(OdooError::internal(format!(
                "no ormcache layer named {:?} on the transaction",
                self.cache_name,
            ))),
        }
    }

    /// The counter of this call (cache.py:107).
    fn counter_key(&self, recs: &Records) -> (String, &'static str) {
        counter_for(&recs.env().registry().db_name, self.method_name)
    }

    /// The transaction bookkeeping of the first lookups (`tx_lookups`,
    /// cache.py:151): the set of keys already looked up on this cursor, kept
    /// in `cr.cache['_ormcache_lookups']`.
    fn register_tx_lookup(&self, recs: &Records, key: &CacheKey) -> bool {
        let cr_cache = recs.env().cr().cache.clone();
        let mut cache = cr_cache.lock().expect("cr cache lock");
        let lookups = cache
            .entry("_ormcache_lookups".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        let tx_key = Value::from(key.as_str());
        let first = !lookups.as_array().is_some_and(|items| items.iter().any(|item| item.py_eq(&tx_key)));
        if first {
            if let Some(items) = lookups.as_array_mut() {
                items.push(tx_key);
            }
        }
        first
    }

    /// `lookup(*args, **kwargs)` (cache.py:140): return the cached value, or
    /// call the method on a miss and cache the result.
    pub async fn lookup(&self, recs: &Records, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
        let layer = self.layer(recs)?;
        let key = self.key(recs, args, kwargs)?;
        let key_cache = CacheKey::of(&Value::Array(key.clone()));
        let counter_key = self.counter_key(recs);
        let tx_first_lookup = self.register_tx_lookup(recs, &key_cache);

        {
            let mut counters = counters();
            let counter = counters.get_mut(&counter_key).expect("counter created above");
            counter.cache_name.clone_from(&self.cache_name);
        }

        let cached = layer.lock().expect("cache layer lock").get(&key_cache);
        let value = match cached {
            Some(value) => {
                let mut counters = counters();
                let counter = counters.get_mut(&counter_key).expect("counter created above");
                counter.hit += 1;
                counter.tx_hit += u64::from(tx_first_lookup);
                return Ok(Ret::Value(value));
            }
            None => {
                {
                    let mut counters = counters();
                    let counter = counters.get_mut(&counter_key).expect("counter created above");
                    counter.miss += 1;
                    counter.tx_miss += u64::from(tx_first_lookup);
                }
                let start = Instant::now();
                let mut ctx = MethodCtx::new(Arc::clone(&self.chain), 0);
                let value = (self.method)(recs, args, kwargs, &mut ctx).await?;
                let mut counters = counters();
                counters
                    .get_mut(&counter_key)
                    .expect("counter created above")
                    .gen_time += start.elapsed().as_secs_f64();
                value
            }
        };

        // cache the value — only when it is a plain value; Python caches
        // whatever the method returns and relies on the discipline of never
        // returning a recordset; the port refuses recordsets explicitly
        let cached_value = match &value {
            Ret::None => null,
            Ret::Value(value) => value.clone(),
            Ret::Records(_) => {
                return Err(OdooError::internal(format!(
                    "ormcache method {:?} returned a recordset; cached methods must return plain values",
                    self.method_name,
                )));
            }
        };
        layer.lock().expect("cache layer lock").set(key_cache, cached_value);
        Ok(value)
    }

    /// `get_value(*args, cache_default=None, **kwargs)` (cache.py:96): return
    /// the cached result of the call, or ``default`` if it is not in the
    /// cache. Unlike [`OrmCache::lookup`], this never computes it.
    pub fn get_value(&self, recs: &Records, args: &[Value], kwargs: &Object, default: Value) -> OdooResult<Value> {
        let layer = self.layer(recs)?;
        let key = self.key(recs, args, kwargs)?;
        let key_cache = CacheKey::of(&Value::Array(key.clone()));
        let counter_key = self.counter_key(recs);
        let tx_first_lookup = self.register_tx_lookup(recs, &key_cache);

        {
            let mut counters = counters();
            let counter = counters.get_mut(&counter_key).expect("counter created above");
            counter.cache_name.clone_from(&self.cache_name);
        }

        let cached = { layer.lock().expect("cache layer lock").get(&key_cache) };
        match cached {
            Some(value) => {
                let mut counters = counters();
                let counter = counters.get_mut(&counter_key).expect("counter created above");
                counter.hit += 1;
                counter.tx_hit += u64::from(tx_first_lookup);
                Ok(value)
            }
            None => {
                let mut counters = counters();
                let counter = counters.get_mut(&counter_key).expect("counter created above");
                counter.miss += 1;
                counter.tx_miss += u64::from(tx_first_lookup);
                Ok(default)
            }
        }
    }

    /// `add_value(*args, cache_value=None, **kwargs)` (cache.py:90): store a
    /// value in the cache without calling the method.
    pub fn add_value(&self, recs: &Records, args: &[Value], kwargs: &Object, cache_value: Value) -> OdooResult<()> {
        let layer = self.layer(recs)?;
        let key = self.key(recs, args, kwargs)?;
        layer
            .lock()
            .expect("cache layer lock")
            .set(CacheKey::of(&Value::Array(key)), cache_value);
        Ok(())
    }

    /// `set`: the value goes in the transaction's layer, like `add_value`
    /// with the key already computed (used by the tests and by code that
    /// caches a value computed elsewhere).
    pub fn set(&self, recs: &Records, key: Vec<Value>, cache_value: Value) -> OdooResult<()> {
        let layer = self.layer(recs)?;
        layer
            .lock()
            .expect("cache layer lock")
            .set(CacheKey::of(&Value::Array(key)), cache_value);
        Ok(())
    }

    /// `invalidate`: clear this cache for the transaction (the dispatcher and
    /// `transaction.invalidate_ormcache` clear whole caches by name).
    pub fn invalidate(&self, transaction: &Transaction) {
        transaction.invalidate_ormcache(&self.cache_name);
    }

    /// `clear`: drop every entry of this cache on the transaction — the
    /// layer of `cache_name` is replaced by an empty one, like
    /// `transaction.invalidate_ormcache` does for the named subsets.
    pub fn clear(&self, transaction: &Transaction) {
        transaction.invalidate_ormcache(&self.cache_name);
    }
}

/// `get_cache_key_counter(bound_method, *args, **kwargs)` (cache.py:328):
/// return the cache layer name, the cache key and the stat counter for the
/// given call. Used for testing only.
pub fn get_cache_key_counter(
    recs: &Records,
    ormcache: &OrmCache,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<(String, Vec<Value>, OrmcacheCounter)> {
    let key = ormcache.key(recs, args, kwargs)?;
    let counter_key = ormcache.counter_key(recs);
    let counter = counters().get(&counter_key).cloned().unwrap_or_default();
    Ok((ormcache.cache_name.clone(), key, counter))
}

/// `log_ormcache_stats(sig=None, frame=None)` (cache.py:184): log statistics
/// of ormcache usage by database, cache and method.
///
/// Python collects the data in a thread triggered by `SIGUSR1`/`SIGUSR2`;
/// Rust has no signal handlers here, so the function logs the current stats
/// directly.
pub fn log_ormcache_stats() {
    let mut log_msgs = vec!["Caches stats:".to_string()];
    // {dbname: {method: counter}} — collected into owned data (the counters
    // map is behind a global mutex)
    let mut by_db: HashMap<String, Vec<(&'static str, OrmcacheCounter)>> = HashMap::new();
    for ((db_name, method), counter) in counters().iter() {
        by_db
            .entry(db_name.clone())
            .or_default()
            .push((method, counter.clone()));
    }

    // browse the values in cache (Python: Registry.registries.snapshot)
    for (db_name, registry) in crate::registry::Registry::all() {
        log_msgs.push(format!("Database {db_name}:"));
        let caches = registry.registry_caches();
        for (cache_name, (_seq, cache)) in caches.iter() {
            log_msgs.push(format!(" * {cache_name}: {}/{}", cache.len(), cache.count()));
        }
        if let Some(stats) = by_db.get(db_name.as_str()) {
            log_msgs.push("Details:".to_string());
            log_msgs.push(format!(
                "{:>25},{:>7},{:>6},{:>6},{:>6},{:>13},{:>10},{:>13},{:>8}  Method",
                "Cache Name", "Entry", "Hit", "Miss", "Err", "Gen Time [s]", "Hit Ratio", "TX Hit Ratio", "TX Call"
            ));
            let mut stats = stats.clone();
            // sort by -gen_time then method name (Python: `-sz_entries_sum`)
            stats.sort_by(|(a_method, a_counter), (b_method, b_counter)| {
                b_counter
                    .gen_time
                    .partial_cmp(&a_counter.gen_time)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a_method.cmp(b_method))
            });
            for (method, counter) in stats {
                log_msgs.push(format!(
                    "{:>25},{:>7},{:>6},{:>6},{:>6},{:>13.3},{:>9.1}%,{:>12.1}%,{:>8}  {}",
                    counter.cache_name,
                    cache_entries_for(&db_name, method),
                    counter.hit,
                    counter.miss,
                    counter.err,
                    counter.gen_time,
                    counter.ratio(),
                    counter.tx_ratio(),
                    counter.tx_calls(),
                    method,
                ));
            }
        }
    }
    log::info!("{}", log_msgs.join("\n"));
}

/// The number of entries a method has in the caches of one database
/// (Python: the `StatsLine.nb_entries`, cache.py:230).
fn cache_entries_for(db_name: &str, method: &'static str) -> usize {
    let mut entries = 0;
    for (name, registry) in crate::registry::Registry::all() {
        if name.as_str() != db_name {
            continue;
        }
        let caches = registry.registry_caches();
        for (_seq, cache) in caches.values() {
            // the cache keys are `[model_name, method_name, ...]`
            for key in cache.iter() {
                if let Some(parts) = parse_key_parts(&key) {
                    if parts.get(1).and_then(Value::as_str) == Some(method) {
                        entries += 1;
                    }
                }
            }
        }
    }
    entries
}

/// Parse the stored canonical key back into its value parts (the keys are
/// JSON; see `CacheKey::of`).
fn parse_key_parts(key: &CacheKey) -> Option<Vec<Value>> {
    let json: serde_json::Value = serde_json::from_str(key.as_str()).ok()?;
    Value::from_json(json).as_slice().map(<[Value]>::to_vec)
}

/// `get_cache_size(obj)` (cache.py:339): estimate the size of a cached value.
///
/// Python walks the object graph with `sys.getsizeof`; the port estimates the
/// size of the canonical JSON of the `Value` (a lower bound for scalars, a
/// reasonable estimate for mappings and lists). Object values are refused
/// with an error log like Python does for BaseModel/Environment (`'<obj> is
/// cached by <method>'`): they must not be cached.
pub fn get_cache_size(value: &Value, cache_info: &str) -> u64 {
    if matches!(value, Value::Object(_)) {
        log::error!("{cache_info} cached an object value; cached methods must return plain values");
    }
    serde_json::to_string(&value.to_json()).map(|s| s.len() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::identifiers::Id;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    // `method!` is exported at the crate root; import it under the module
    // name of this scope.
    use crate::method;

    fn test_env() -> (Environment, Arc<Registry>) {
        test_env_in("test_db")
    }

    /// The same fixture on a caller-chosen database name: the ormcache
    /// counters are keyed by db name, so parallel tests must not share them.
    fn test_env_in(db_name: &str) -> (Environment, Arc<Registry>) {
        let mut registry = Registry::init(db_name, Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.models.insert("res.partner".into(), Arc::new(class));
        // a seeded registry cache, as `setup_signaling` would create
        registry.registry_caches().insert(
            "default".to_string(),
            (0, Arc::new(crate::environments::CacheData::new(8192))),
        );
        let registry = Arc::new(registry);
        (Environment::detached(Arc::clone(&registry)), registry)
    }

    // The cached method: `_compute_domain(self, model_name, mode='read')`.
    method! {
        /// A stand-in for an ormcache'd model method.
        async fn compute_domain_test(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = crate::method::Params::new(args, kwargs);
            let model_name: String = p.get("model_name", String::new())?;
            let mode: String = p.get("mode", "read".to_string())?;
            p.done()?;
            Ok(Ret::Value(v!({"model": model_name, "mode": mode, "computed_for": recs.model_name()})))
        }
    }

    fn ormcache() -> OrmCache {
        OrmCache::new(
            crate::decorators::OrmcacheSpec {
                cache_name: "default".to_string(),
                keys: vec!["model_name".to_string(), "mode".to_string()],
            },
            "compute_domain_test",
            compute_domain_test,
        )
    }

    #[tokio::test]
    async fn test_ormcache_key_and_lookup() {
        let (env, _registry) = test_env();
        let recs = env.model("res.partner").browse(vec![Id::Db(1)]);
        let cache = ormcache();
        // prime the transaction's ormcache layer
        env.transaction().prime_registry_caches();

        // the key: [model name, method name, model_name arg, mode arg]
        let key = cache.key(&recs, &[v!("res.company"), v!("read")], &Object::new()).unwrap();
        assert_eq!(key, vec![v!("res.partner"), v!("compute_domain_test"), v!("res.company"), v!("read")]);
        // keyword arguments win over positional
        let key = cache
            .key(&recs, &[v!("ignored")], &vals! {"model_name": "res.users", "mode": "write"})
            .unwrap();
        assert_eq!(key[2], v!("res.users"));
        assert_eq!(key[3], v!("write"));

        // first lookup: a miss, then the method runs and the result is cached
        let (_, _, before) =
            get_cache_key_counter(&recs, &cache, &[v!("res.company"), v!("read")], &Object::new()).unwrap();
        let ret = cache.lookup(&recs, &[v!("res.company"), v!("read")], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("mode").and_then(Value::as_str), Some("read"));

        // second lookup: a hit with the cached value
        let ret = cache.lookup(&recs, &[v!("res.company"), v!("read")], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("mode").and_then(Value::as_str), Some("read"));

        // get_value returns the cached value without computing
        let value = cache
            .get_value(&recs, &[v!("res.company"), v!("read")], &Object::new(), null)
            .unwrap();
        assert_eq!(value.get("model").and_then(Value::as_str), Some("res.company"));
        // a different key misses and falls back on the default
        let value = cache
            .get_value(&recs, &[v!("res.company"), v!("write")], &Object::new(), v!("nope"))
            .unwrap();
        assert_eq!(value, v!("nope"));

        // add_value stores without computing
        cache
            .add_value(&recs, &[v!("res.company"), v!("write")], &Object::new(), v!("cached"))
            .unwrap();
        assert_eq!(
            cache.get_value(&recs, &[v!("res.company"), v!("write")], &Object::new(), null).unwrap(),
            v!("cached")
        );

        // the counters, as deltas over the test (the global counters are
        // shared by every test on the same db name): two hits, two misses,
        // one cached generation
        let (name, key, counter) = get_cache_key_counter(
            &recs,
            &cache,
            &[v!("res.company"), v!("read")],
            &Object::new(),
        )
        .unwrap();
        assert_eq!(name, "default");
        assert_eq!(key[0], v!("res.partner"));
        // hits: lookup#2, get_value(read), get_value(cached write);
        // misses: lookup#1, get_value(missing write)
        assert_eq!(counter.hit - before.hit, 3);
        assert_eq!(counter.miss - before.miss, 2);
        assert!(counter.gen_time >= before.gen_time);
        let delta_ratio = 100.0 * (counter.hit - before.hit) as f64
            / (counter.hit - before.hit + counter.miss - before.miss).max(1) as f64;
        assert!((delta_ratio - 60.0).abs() < 0.01, "{}", delta_ratio);

        // invalidate/clear: the layer is emptied
        cache.invalidate(env.transaction());
        assert_eq!(
            cache.get_value(&recs, &[v!("res.company"), v!("read")], &Object::new(), v!("gone")).unwrap(),
            v!("gone")
        );
        let direct_key = cache.key(&recs, &[v!("res.company"), v!("read")], &Object::new()).unwrap();
        cache.set(&recs, direct_key, v!("direct")).unwrap();
        assert_eq!(
            cache.get_value(&recs, &[v!("res.company"), v!("read")], &Object::new(), null).unwrap(),
            v!("direct")
        );
        cache.clear(env.transaction());
    }

    #[tokio::test]
    async fn test_ormcache_transaction_layering() {
        // a value cached before save_state is visible after (parent layers);
        // a value cached inside the savepoint disappears on restore.
        // A separate db name keeps the global counters disjoint from
        // `test_ormcache_key_and_lookup` (they run in parallel).
        let (env, _registry) = test_env_in("layer_db");
        let recs = env.model("res.partner").browse(vec![Id::Db(1)]);
        let cache = ormcache();
        env.transaction().prime_registry_caches();

        cache
            .add_value(&recs, &[v!("x"), v!("read")], &Object::new(), v!("before"))
            .unwrap();
        env.transaction().save_state().await.unwrap();
        assert_eq!(
            cache
                .get_value(&recs, &[v!("x"), v!("read")], &Object::new(), null)
                .unwrap(),
            v!("before")
        );
        cache
            .add_value(&recs, &[v!("x"), v!("read")], &Object::new(), v!("inside"))
            .unwrap();
        assert_eq!(
            cache
                .get_value(&recs, &[v!("x"), v!("read")], &Object::new(), null)
                .unwrap(),
            v!("inside")
        );
        env.transaction().restore_state().await.unwrap();
        // Python: `_wrote__` is false, so restore_state *pushes* the inner
        // layer's data into the saved parent before wrapping it — the visible
        // value after restore is the inner one.
        assert_eq!(
            cache
                .get_value(&recs, &[v!("x"), v!("read")], &Object::new(), null)
                .unwrap(),
            v!("inside")
        );
    }

    #[test]
    fn test_counter_ratios_and_stats() {
        let mut counter = OrmcacheCounter::default();
        counter.cache_name = "default".into();
        assert_eq!(counter.ratio(), 0.0);
        assert_eq!(counter.tx_calls(), 0);
        counter.hit = 3;
        counter.miss = 1;
        counter.tx_hit = 1;
        counter.tx_miss = 2;
        assert!((counter.ratio() - 75.0).abs() < 0.01);
        assert!((counter.tx_ratio() - 100.0 / 3.0).abs() < 0.01);
        assert_eq!(counter.tx_calls(), 3);
        // get_cache_size estimates from the canonical JSON
        assert!(get_cache_size(&v!("hello"), "test") > 0);
        assert!(get_cache_size(&v!({"a": 1, "b": v!([1, 2])}), "test") > get_cache_size(&v!(1), "test"));
        // log_ormcache_stats runs without entries
        log_ormcache_stats();
    }

    #[test]
    fn test_key_expression_evaluation() {
        let (env, _registry) = test_env();
        let ctx_env = env.derived(None, Some(vals! {"lang": "fr_FR"}), None).unwrap();
        let recs = ctx_env.model("res.partner").browse(vec![Id::Db(1)]);
        let cache = OrmCache::new(
            crate::decorators::OrmcacheSpec {
                cache_name: "default".to_string(),
                keys: vec![
                    "self._name".to_string(),
                    "self.env.cr.dbname".to_string(),
                    "self.env.lang".to_string(),
                    "mode".to_string(),
                ],
            },
            "compute_domain_test",
            compute_domain_test,
        );
        let key = cache.key(&recs, &[], &vals! {"mode": "read"}).unwrap();
        // the key always starts with (self._name, method), like Python's
        // `values = ['self._name', 'method', *self.args]` (cache.py:136)
        assert_eq!(key[0], v!("res.partner"));
        assert_eq!(key[1], v!("compute_domain_test"));
        assert_eq!(key[2], v!("res.partner")); // the self._name expression
        assert_eq!(key[3], v!("test_db")); // self.env.cr.dbname
        assert_eq!(key[4], v!("fr_FR")); // self.env.lang
        assert_eq!(key[5], v!("read")); // the mode argument
        // an unknown expression without a matching argument is an error
        let cache = OrmCache::new(
            crate::decorators::OrmcacheSpec {
                cache_name: "default".to_string(),
                keys: vec!["company_id".to_string()],
            },
            "compute_domain_test",
            compute_domain_test,
        );
        assert!(cache.key(&recs, &[], &Object::new()).is_err());
    }
}
