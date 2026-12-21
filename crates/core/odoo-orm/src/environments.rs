//! Port of `odoo/orm/environments.py` (unit: orm-core, step 1 — structure).
//!
//! The `Environment` stores the contextual data the ORM works with: the
//! cursor, the user id, the context, the superuser flag, the transaction
//! (cache, recomputations, signaling) and the registry. A `Transaction` holds
//! the ORM data structures shared by all the environments of one cursor
//! transaction; its state is stacked by savepoints.
//!
//! Step 1 provides the complete structure: the types, their constructors, the
//! pure accessors and the small self-contained methods
//! (`lookup_env`, `add_env`, `compactify_envs`, the invalidations of plain
//! maps, `CacheLayer`). The bodies that need the field machinery, the
//! recomputation bookkeeping, the flush or the signaling against the database
//! are `todo!()` for step 2 (unit orm-records and friends).

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use chrono_tz::Tz;
use once_cell::sync::Lazy;

use odoo::prelude::*;
use odoo::sql_db::{BoxFuture, Cursor, CursorHooks};

// The odoo-tools dependency: `odoo_tools` is an extern crate in the real crate
// (see crates/core/odoo-orm/Cargo.toml); the unit scratch crate provides it as
// a module instead, and the porting unit's lib.rs re-exports it as
// `crate::odoo_tools` so that this import works in both builds.
#[allow(unused_imports)]

use odoo_tools::lru::Lru;

use crate::fields::{FieldDef, FieldKey};
use crate::identifiers::Id;
use crate::records::Records;
use crate::registry::{Registry, _CACHES_BY_KEY};
use crate::utils::SUPERUSER_ID;

/// The maximum number of iterations of the recomputation/flushing fixpoints
/// (`environments.py:41`).
pub const MAX_FIXPOINT_ITERATIONS: usize = 10;

/// Used as a reference size in a transaction's environments
/// (`environments.py:42`).
pub const ENVS_SIZE: usize = 20;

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
pub enum CacheParent {
    /// The registry-level LRU.
    RegistryData(Arc<CacheData>),
    /// A stack of cache layers (savepoints).
    Layer(Box<CacheLayer>),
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
            Some(CacheParent::Layer(parent)) => parent.get(key),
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
            Some(CacheParent::Layer(parent)) => parent.len(),
        };
        self.data.len() + parent_len
    }

    /// Whether the layer is empty (approximation, like [`CacheLayer::len`]).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `snapshot`: the whole mapping, parent included (`dict(self)`).
    pub fn snapshot(&self) -> indexmap::IndexMap<CacheKey, Value> {
        let mut result = indexmap::IndexMap::new();
        for key in self.keys() {
            if let Some(value) = self.get(&key) {
                result.insert(key, value);
            }
        }
        result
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
        match self.parent.as_mut() {
            None => {} // Python: `if self.parent is None: return`
            Some(CacheParent::RegistryData(parent)) => {
                // the LRU takes `&self` (internal mutex)
                for (key, value) in entries {
                    parent.insert(key, value);
                }
                self.data.clear();
            }
            Some(CacheParent::Layer(parent)) => {
                for (key, value) in entries {
                    parent.set(key, value);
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
        let mut parent = self.parent.as_ref();
        while let Some(layer) = parent {
            match layer {
                CacheParent::RegistryData(data) => {
                    sizes.push(data.len());
                    break;
                }
                CacheParent::Layer(inner) => {
                    sizes.push(inner.data.len());
                    parent = inner.parent.as_ref();
                }
            }
        }
        f.debug_struct("CacheLayer").field("layers", &sizes).finish()
    }
}

/// The transaction state that can be stacked for savepoint operations
/// (`TransactionState`, a NamedTuple in Python).
pub struct TransactionState {
    /// The default environment at the time of the save.
    pub default_env: Option<Weak<EnvironmentInner>>,
    /// The ormcache layers at the time of the save (`ormcaches__`).
    pub ormcaches: HashMap<String, CacheLayer>,
    /// The registry invalidation counter (`registry_invalidated`).
    pub registry_invalidated: u64,
    /// The registry sequence at the time of the save (`registry_sequence`).
    pub registry_sequence: i64,
}

/// The key of the access cache: the canonical form of
/// `(uid, *ir.access._get_access_context())` (Python: a hashable tuple; the
/// port canonicalizes it as the JSON of the tuple, like [`CacheKey`]).
pub type AccessContext = CacheKey;

/// The `spec` of [`Cache::invalidate`]: `[(field, ids), (field, None), ...]`
/// — `ids` of `None` invalidates the field everywhere.
pub type InvalidateSpec = Vec<(FieldKey, Option<Vec<Id>>)>;

/// A local stand-in for `odoo.tools.misc.StackMap` (unit tools-*): a stack of
/// maps, consulted from the top. The ORM only uses it for the protected ids
/// (`transaction.protected`).
pub struct StackMap<K, V> {
    frames: Vec<HashMap<K, V>>,
}

impl<K: Clone + Eq + std::hash::Hash, V: Clone> StackMap<K, V> {
    /// `StackMap()`: one empty frame.
    pub fn new() -> StackMap<K, V> {
        StackMap { frames: vec![HashMap::new()] }
    }

    /// `pushmap()`.
    pub fn pushmap(&mut self) {
        self.frames.push(HashMap::new());
    }

    /// `popmap()`.
    pub fn popmap(&mut self) {
        if self.frames.len() > 1 {
            self.frames.pop();
        }
    }

    /// `get(key)`: the value in the topmost frame that has it.
    pub fn get(&self, key: &K) -> Option<&V> {
        self.frames.iter().rev().find_map(|frame| frame.get(key))
    }

    /// `__setitem__`: write in the topmost frame.
    pub fn set(&mut self, key: K, value: V) {
        if let Some(frame) = self.frames.last_mut() {
            frame.insert(key, value);
        }
    }

    /// Whether no frame holds the key.
    pub fn is_empty(&self) -> bool {
        self.frames.iter().all(|frame| frame.is_empty())
    }
}

impl<K: Clone + Eq + std::hash::Hash, V: Clone> Default for StackMap<K, V> {
    fn default() -> StackMap<K, V> {
        StackMap::new()
    }
}

/// The shared data of a [`Transaction`] (`Transaction.__init__`,
/// environments.py:608), guarded by the mutex of [`TransactionInner`]. The
/// public fields are the parts step 2 works on.
pub struct TransactionData {
    /// Recently used environments, most recent first (`_recent_envs`).
    ///
    /// Deviation from Python: the port keeps weak handles (see the status
    /// file) so that dropping the last handle of an environment frees it; the
    /// lookup semantics are the ones of Python.
    pub recent_envs: VecDeque<Weak<EnvironmentInner>>,
    /// All environments in order of creation (`_weak_envs`).
    pub weak_envs: Vec<Weak<EnvironmentInner>>,
    /// Default environment, used for flushing (`default_env`).
    pub default_env: Option<Weak<EnvironmentInner>>,
    /// Set when the registry must be re-setup (`_registry_invalidated`).
    pub registry_invalidated: u64,
    /// The registry sequence this transaction started from
    /// (`_registry_sequence`).
    pub registry_sequence: i64,
    /// Copy of the registry caches at check-signaling time
    /// (`_registry_caches__`): name -> (sequence, data).
    pub registry_caches: HashMap<String, (i64, Arc<CacheData>)>,
    /// The current ormcache data for the transaction (`ormcaches__`).
    pub ormcaches: HashMap<String, CacheLayer>,
    /// Transaction state manipulated by savepoints (`_state_stack__`).
    pub state_stack: Vec<TransactionState>,
    /// Whether updates were done in this transaction (`_wrote__`).
    pub wrote: bool,
    /// Cache data: `{field: cache}` — the port keeps the payload dynamic
    /// (`Value`), the field cache layouts belong to step 2.
    pub field_data: HashMap<FieldKey, Value>,
    /// `{field: ids}` — fields and ids changed in the cache but not yet
    /// written in the database (`field_dirty`).
    pub field_dirty: HashMap<FieldKey, Vec<Id>>,
    /// `{field: {record_id: ids}}` — record ids to be added to the values of
    /// x2many fields if they are not in cache yet (`field_data_patches`).
    pub field_data_patches: HashMap<FieldKey, HashMap<Id, Vec<Id>>>,
    /// Fields to protect `{field: ids}` (`protected`).
    pub protected: StackMap<FieldKey, Vec<Id>>,
    /// Pending computations `{field: ids}` (`tocompute`).
    pub tocompute: HashMap<FieldKey, Vec<Id>>,
    /// Permission cache for record access by user:
    /// `{access_context: {model_name: {record_id: bool}}}` (`access_read`).
    pub access_read: HashMap<AccessContext, HashMap<String, HashMap<Id, bool>>>,
}

/// The shared inner value of a [`Transaction`]: the registry it works on and
/// the guarded transaction data. This is the type the cursor stores as its
/// hooks ([`Transaction::as_hooks`]), and its identity is the transaction's.
pub struct TransactionInner {
    /// The registry the transaction works with (`self.registry`).
    pub registry: Arc<Registry>,
    /// The mutable ORM structures of the transaction.
    data: Mutex<TransactionData>,
}

/// The live transactions, so that [`Transaction::current`] can find the
/// transaction installed on a cursor (Python: `cr.transaction`). Pruned of
/// dead entries on each insertion.
static TRANSACTIONS: Lazy<Mutex<Vec<Weak<TransactionInner>>>> = Lazy::new(|| Mutex::new(Vec::new()));

/// An object holding ORM data structures for a transaction (`Transaction`,
/// environments.py:581). Cheap to clone; identity is the `Arc`.
#[derive(Clone)]
pub struct Transaction(Arc<TransactionInner>);

/// The data of an `Environment` (`Environment` of environments.py:45). All
/// the attributes are read-only once initialized (Python `__setattr__`
/// raises); the port keeps them private behind an `Arc`, with accessors.
pub struct EnvironmentInner {
    /// The current database cursor (`cr`). `None` for a *detached*
    /// environment (a test/bootstrap environment without a database; see
    /// [`Environment::detached`]).
    cr: Option<Cursor>,
    /// The current user id (`uid`).
    uid: i64,
    /// The current context (`context`, a frozendict in Python).
    context: Object,
    /// Whether in superuser mode (`su`).
    su: bool,
    /// The transaction this environment belongs to (`transaction`).
    transaction: Transaction,
    /// The cache object of the transaction (the `cache` cached property).
    cache: Cache,
    /// The registry (the `registry` cached property).
    registry: Arc<Registry>,
}

/// The environment of a recordset (contract §7). Cheap to clone; identity is
/// the `Arc` (Python compares environments by identity).
#[derive(Clone)]
pub struct Environment(pub(crate) Arc<EnvironmentInner>);

impl Environment {
    /// `Environment(cr, uid, context, su)` (environments.py:64): reuse the
    /// transaction installed on the cursor, else create one; return the
    /// existing environment when one matches, as Python's `__new__` does.
    pub fn new(cr: Cursor, uid: i64, context: Object, su: bool, registry: Arc<Registry>) -> OdooResult<Environment> {
        let mut su = su;
        if uid == SUPERUSER_ID {
            su = true;
        }
        let transaction = match Transaction::current(&cr) {
            Some(transaction) => transaction,
            None => {
                // Python: log an error when the cursor is closing (`cr._closing`).
                if cr.is_closed() {
                    log::error!("The cursor is being closed, but starts a new transaction");
                }
                Transaction::new(&cr, Arc::clone(&registry))
            }
        };
        if let Some(env) = transaction.lookup_env(uid, su, &context) {
            return Ok(env);
        }
        Ok(Environment::from_parts(Some(cr), uid, context, su, Arc::clone(&registry), transaction))
    }

    /// An environment without a cursor, for tests and for the bootstrap code
    /// that inspects registry structures without a database.
    ///
    /// Deviation from Python, which always requires a cursor: `cr()` panics on
    /// such an environment (see the status file).
    pub fn detached(registry: Arc<Registry>) -> Environment {
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        Environment::from_parts(None, SUPERUSER_ID, Object::new(), true, Arc::clone(&registry), transaction)
    }

    /// [`Environment::detached`] with an explicit uid and superuser mode (a
    /// uid of `SUPERUSER_ID` forces su, as in Python).
    pub fn detached_as(registry: Arc<Registry>, uid: i64, su: bool) -> Environment {
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        Environment::from_parts(None, uid, Object::new(), su, registry, transaction)
    }

    /// Build the environment from its parts and register it on the
    /// transaction (Python: `object.__new__` + `transaction.add_env(self)`).
    fn from_parts(
        cr: Option<Cursor>,
        uid: i64,
        context: Object,
        su: bool,
        registry: Arc<Registry>,
        transaction: Transaction,
    ) -> Environment {
        let env = Environment(Arc::new(EnvironmentInner {
            cr,
            uid,
            context,
            su,
            cache: Cache::new(transaction.clone()),
            registry,
            transaction: transaction.clone(),
        }));
        transaction.add_env(&env);
        env
    }

    /// `env(user=..., context=..., su=...)` (`Environment.__call__`,
    /// environments.py:128): return an environment based on ``self`` with
    /// modified parameters. ``user`` is the new user id, ``context`` the new
    /// context when given, ``su`` the new superuser mode.
    ///
    /// Python's `cr=` parameter (calling with another cursor) has no
    /// equivalent here; a different cursor means a different transaction, and
    /// belongs to step 2 (see the status file).
    pub fn derived(
        &self,
        user: Option<i64>,
        context: Option<Object>,
        su: Option<bool>,
    ) -> OdooResult<Environment> {
        let inner = &*self.0;
        let uid = user.unwrap_or(inner.uid);
        // Python: `su = (user is None and self.su) if su is None else su`
        let mut su = match su {
            Some(su) => su,
            None => user.is_none() && inner.su,
        };
        if uid == SUPERUSER_ID {
            su = true;
        }
        let context = match context {
            Some(context) => context,
            None => {
                if su && !inner.su {
                    // Python: `clean_context(self.context)` (odoo/tools/misc.py:927)
                    // — drops the `default_*` keys. Ported here (not yet in
                    // odoo-tools); move it to `odoo_tools::misc` when that
                    // unit provides it (see the status file).
                    clean_context(&inner.context)
                } else {
                    inner.context.clone()
                }
            }
        };
        if let Some(env) = inner.transaction.lookup_env(uid, su, &context) {
            return Ok(env);
        }
        Ok(Environment::from_parts(inner.cr.clone(), uid, context, su, Arc::clone(&inner.registry), inner.transaction.clone()))
    }

    /// Identity of two environments (Python `__eq__`: `self is other`).
    pub fn ptr_eq(&self, other: &Environment) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// The downgrade of the environment, for the transaction's weak lists.
    pub(crate) fn downgrade(&self) -> Weak<EnvironmentInner> {
        Arc::downgrade(&self.0)
    }

    //
    // Mapping methods (environments.py:100)
    //

    /// `model_name in env`: whether the given model exists.
    pub fn contains_model(&self, model_name: &str) -> bool {
        self.0.registry.contains(model_name)
    }

    /// `env[model_name]`: an empty recordset of the given model. Python raises
    /// `KeyError` for an unknown model; the port panics with the same intent
    /// (the model name is expected to exist — use [`Environment::try_model`]
    /// for the fallible form).
    pub fn model(&self, model_name: &str) -> Records {
        match self.try_model(model_name) {
            Ok(recs) => recs,
            Err(err) => panic!("{err}"),
        }
    }

    /// The fallible form of [`Environment::model`].
    pub fn try_model(&self, model_name: &str) -> OdooResult<Records> {
        let class = self.0.registry.get_model(model_name)?;
        Ok(Records::new(self.clone(), class, ()))
    }

    /// `iter(env)`: the model names.
    pub fn model_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.0.registry.iter().map(|name| name.as_str())
    }

    /// `len(env)`: the size of the model registry.
    pub fn len(&self) -> usize {
        self.0.registry.len()
    }

    /// Whether the registry has no model (never true of a loaded registry).
    pub fn is_empty(&self) -> bool {
        self.0.registry.is_empty()
    }

    //
    // Accessors (read-only once initialized, like Python's `__setattr__`).
    //

    /// `env.cr`: the current database cursor. Panics on a detached
    /// environment, which has none.
    pub fn cr(&self) -> &Cursor {
        self.0.cr.as_ref().expect("environment has no cursor (detached environment)")
    }

    /// The cursor, when the environment has one (detached environments do
    /// not).
    pub fn cr_opt(&self) -> Option<&Cursor> {
        self.0.cr.as_ref()
    }

    /// `env.uid`: the current user id.
    pub fn uid(&self) -> i64 {
        self.0.uid
    }

    /// `env.su`: whether in superuser mode.
    pub fn su(&self) -> bool {
        self.0.su
    }

    /// `env.context`: the current context.
    pub fn context(&self) -> &Object {
        &self.0.context
    }

    /// `env.transaction`: the transaction of the cursor.
    pub fn transaction(&self) -> &Transaction {
        &self.0.transaction
    }

    /// `env.registry`: the registry associated with the transaction.
    pub fn registry(&self) -> &Arc<Registry> {
        &self.0.registry
    }

    /// `env.cache`: the cache object of the transaction (a cached property in
    /// Python).
    pub fn cache(&self) -> &Cache {
        &self.0.cache
    }

    /// `env.is_superuser()`.
    pub fn is_superuser(&self) -> bool {
        self.su()
    }

    /// `env.is_admin()`: whether the current user has group "Access Rights",
    /// or is in superuser mode.
    pub fn is_admin(&self) -> OdooResult<bool> {
        todo!("TODO(port): environments.py:184 calls res.users._is_admin (unit orm-records)")
    }

    /// `env.is_system()`: whether the current user has group "Settings", or is
    /// in superuser mode.
    pub fn is_system(&self) -> OdooResult<bool> {
        todo!("TODO(port): environments.py:189 calls res.users._is_system (unit orm-records)")
    }

    /// `env.user`: the current user (as an instance), sudoed.
    pub fn user(&self) -> Records {
        let sudo_env = self.derived(None, None, Some(true)).expect("derived environment");
        sudo_env.model("res.users").browse(vec![self.0.uid])
    }

    /// `env.company`: the current company; falls back on the current user's
    /// main company when `allowed_company_ids` is not in the context.
    pub fn company(&self) -> OdooResult<Records> {
        todo!("TODO(port): environments.py:238 needs env.user.company_id (unit orm-records)")
    }

    /// `env.companies`: the enabled companies of the user.
    pub fn companies(&self) -> OdooResult<Records> {
        todo!("TODO(port): environments.py:268 needs user._get_company_ids (unit orm-records)")
    }

    /// `env.website`: the current website (possibly empty).
    pub fn website(&self) -> Records {
        let website_id = self
            .context()
            .get("website_id")
            .and_then(Value::to_ids)
            .unwrap_or_default();
        self.model("website").browse(website_id)
    }

    /// `env.tz`: the current timezone info, defaults to UTC. Only the
    /// context's `tz` is consulted for now; Python also falls back on
    /// `self.user.tz` (a field read, unit orm-records).
    pub fn tz(&self) -> Tz {
        if let Some(timezone) = self.context().get("tz").and_then(Value::as_str) {
            match timezone.parse::<Tz>() {
                Ok(tz) => return tz,
                Err(_) => log::debug!("Invalid timezone {timezone:?}"),
            }
        }
        // Python: `or self.user.tz` — the fallback needs a field read on
        // res.users.
        todo!("TODO(port): environments.py:317 falls back to user.tz (unit orm-records)")
    }

    /// `env.lang`: the current language code. Python additionally validates
    /// the code against `res.lang` (a database lookup, not done here yet —
    /// see the status file).
    pub fn lang(&self) -> Option<String> {
        self.context().get("lang").and_then(Value::as_str).map(str::to_string)
    }

    /// `env._lang`: the technical language code of the current context for
    /// **model_terms** translated fields.
    pub fn technical_lang(&self) -> String {
        let context = self.context();
        let mut lang = self.lang().unwrap_or_else(|| "en_US".to_string());
        if context.contains_key("edit_translations") || context.contains_key("check_translations") {
            lang = format!("_{lang}");
        }
        lang
    }

    /// `env._(source, *args, **kwargs)`: translate the term using the current
    /// environment's language.
    pub fn translate(&self, source: &str) -> OdooResult<String> {
        let _ = source;
        todo!("TODO(port): environments.py:346 needs odoo_tools::translate::get_translation (unit tools-*)")
    }

    /// `env.ref(xml_id, raise_if_not_found)` — the Python method is named
    /// `ref`, a Rust keyword; the port appends an underscore.
    pub async fn ref_(&self, xml_id: &str, raise_if_not_found: bool) -> OdooResult<Option<Records>> {
        let _ = (xml_id, raise_if_not_found);
        todo!("TODO(port): environments.py:160 calls ir.model.data._xmlid_to_res_model_res_id (unit orm-read)")
    }

    //
    // Caches and recomputations
    //

    /// `env.clear()` — deprecated in Python ("use transaction.clear or
    /// transaction.reset").
    pub fn clear(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:382 deprecated alias of transaction.clear (step 2)")
    }

    /// `env.invalidate_all(flush=True)`: invalidate the cache of all records.
    pub async fn invalidate_all(&self, flush: bool) -> OdooResult<()> {
        if flush {
            self.flush_all().await?;
        }
        self.transaction().invalidate_field_data();
        Ok(())
    }

    /// `env._recompute_all()`: process all pending computations.
    pub async fn recompute_all(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:400 needs model._recompute_field (unit orm-records)")
    }

    /// `env.flush_all()`: flush all pending computations and updates to the
    /// database.
    pub async fn flush_all(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:412 needs flush_model (unit orm-crud)")
    }

    /// `env.is_protected(field, record)`: whether `record` is protected
    /// against invalidation or recomputation for `field`.
    pub fn is_protected(&self, field: &FieldDef, record: &Records) -> OdooResult<bool> {
        let _ = (field, record);
        todo!("TODO(port): environments.py:424 needs record.id and the protected stack (step 2)")
    }

    /// `env.protected(field)`: the recordset for which ``field`` should not be
    /// invalidated or recomputed.
    pub fn protected(&self, field: &FieldDef) -> OdooResult<Records> {
        let _ = field;
        todo!("TODO(port): environments.py:430 (step 2)")
    }

    /// `env.protecting(what, records)`: prevent the invalidation or
    /// recomputation of fields on records; the body runs inside the
    /// protection.
    pub async fn protecting<F, Fut, T>(&self, what: Vec<(Vec<FieldDef>, Records)>, body: F) -> OdooResult<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        let _ = (what, body);
        todo!("TODO(port): environments.py:443 (step 2)")
    }

    /// `env.fields_to_compute()`: a view on the fields to compute.
    pub fn fields_to_compute(&self) -> Vec<FieldKey> {
        self.transaction().lock().tocompute.keys().cloned().collect()
    }

    /// `env.records_to_compute(field)`: the records to compute for ``field``.
    pub fn records_to_compute(&self, field: &FieldKey) -> OdooResult<Records> {
        let _ = field;
        todo!("TODO(port): environments.py:471 needs the field's model (step 2)")
    }

    /// `env.is_to_compute(field, record)`: whether ``field`` must be computed
    /// on ``record``.
    pub fn is_to_compute(&self, field: &FieldKey, record: &Records) -> OdooResult<bool> {
        let _ = (field, record);
        todo!("TODO(port): environments.py:476 needs record.id (step 2)")
    }

    /// `env.not_to_compute(field, records)`: the subset of ``records`` for
    /// which ``field`` must not be computed.
    pub fn not_to_compute(&self, field: &FieldKey, records: &Records) -> OdooResult<Records> {
        let _ = (field, records);
        todo!("TODO(port): environments.py:480 (step 2)")
    }

    /// `env.add_to_compute(field, records)`: mark ``field`` to be computed on
    /// ``records``.
    pub fn add_to_compute(&self, field: FieldKey, records: &Records) -> OdooResult<()> {
        let _ = (field, records);
        todo!("TODO(port): environments.py:485 needs records._ids and field.store/compute (step 2)")
    }

    /// `env.remove_to_compute(field, records)`: mark ``field`` as computed on
    /// ``records``.
    pub fn remove_to_compute(&self, field: &FieldKey, records: &Records) -> OdooResult<()> {
        let _ = (field, records);
        todo!("TODO(port): environments.py:492 (step 2)")
    }

    /// `env.cache_key(field)`: the cache key of the given ``field`` (a tuple
    /// of the values of the context keys the field depends on).
    pub fn cache_key(&self, field: &FieldDef) -> OdooResult<Vec<Value>> {
        let _ = field;
        todo!("TODO(port): environments.py:503 needs registry.field_depends_context and env.company (step 2)")
    }

    //
    // Query execution
    //

    /// `env.execute_query(query)`: execute the given query, fetch its result
    /// and return it as a list of tuples; flushes all the fields in the
    /// metadata of the query first.
    pub async fn execute_query(&self, query: &odoo_tools::sql::SQL) -> OdooResult<Vec<Vec<Value>>> {
        let _ = query;
        todo!("TODO(port): environments.py:550 needs the query metadata and cr.execute_sql (step 2)")
    }

    /// `env.execute_query_dict(query)`: the results as a list of dicts.
    pub async fn execute_query_dict(&self, query: &odoo_tools::sql::SQL) -> OdooResult<Vec<Object>> {
        let _ = query;
        todo!("TODO(port): environments.py:566 (step 2)")
    }
}

impl fmt::Debug for Environment {
    /// A debugging view: identity, uid, su, and the number of models.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Environment")
            .field("uid", &self.0.uid)
            .field("su", &self.0.su)
            .field("detached", &self.0.cr.is_none())
            .field("models", &self.0.registry.len())
            .finish()
    }
}

impl Transaction {
    /// The lock over the transaction data (the codebase idiom of `Cursor`).
    fn lock(&self) -> MutexGuard<'_, TransactionData> {
        self.0.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `Transaction(registry)` installed on ``cr`` as its cursor hooks
    /// (contract §7: "installs itself as the cursor's hooks").
    pub fn new(cr: &Cursor, registry: Arc<Registry>) -> Transaction {
        let transaction = Transaction::for_registry(registry);
        cr.set_transaction(Some(transaction.as_hooks()));
        transaction
    }

    /// `Transaction(registry)` (environments.py:608) without a cursor: the
    /// transaction of a detached environment, or a transaction built before
    /// the cursor that will adopt it.
    pub fn for_registry(registry: Arc<Registry>) -> Transaction {
        let registry_sequence = registry.registry_sequence;
        let inner = TransactionInner {
            data: Mutex::new(TransactionData {
                recent_envs: VecDeque::new(),
                weak_envs: Vec::new(),
                default_env: None,
                registry_invalidated: 0,
                registry_sequence,
                registry_caches: HashMap::new(),
                ormcaches: HashMap::new(),
                state_stack: Vec::new(),
                wrote: false,
                field_data: HashMap::new(),
                field_dirty: HashMap::new(),
                field_data_patches: HashMap::new(),
                protected: StackMap::new(),
                tocompute: HashMap::new(),
                access_read: HashMap::new(),
            }),
            registry,
        };
        let transaction = Transaction(Arc::new(inner));
        let mut transactions = TRANSACTIONS.lock().expect("transactions lock");
        transactions.retain(|weak| weak.upgrade().is_some());
        transactions.push(Arc::downgrade(&transaction.0));
        transaction
    }

    /// The transaction installed on the cursor (Python: `cr.transaction`),
    /// recognized by the identity of its cursor hooks; `None` when the cursor
    /// has no transaction yet.
    pub fn current(cr: &Cursor) -> Option<Transaction> {
        let hooks = cr.transaction()?;
        let hooks_ptr = Arc::as_ptr(&hooks) as *const u8 as usize;
        let transactions = TRANSACTIONS.lock().expect("transactions lock");
        transactions.iter().find_map(|weak| {
            let inner = weak.upgrade()?;
            let candidate: Arc<dyn CursorHooks> = inner.clone();
            (Arc::as_ptr(&candidate) as *const u8 as usize == hooks_ptr).then_some(Transaction(inner))
        })
    }

    /// The transaction as the cursor stores it (`Arc<dyn CursorHooks>`); the
    /// `Arc` is derived from the transaction's own allocation, which is how
    /// [`Transaction::current`] recognizes it.
    pub fn as_hooks(&self) -> Arc<dyn CursorHooks> {
        let hooks: Arc<dyn CursorHooks> = self.0.clone();
        hooks
    }

    /// The registry the transaction works with (`self.registry`).
    pub fn registry(&self) -> Arc<Registry> {
        Arc::clone(&self.0.registry)
    }

    /// The default environment, used for flushing (`self.default_env`).
    pub fn default_env(&self) -> Option<Environment> {
        let inner = self.lock();
        inner.default_env.as_ref().and_then(Weak::upgrade).map(Environment)
    }

    /// `transaction.envs`: all the environments still alive, in order of
    /// creation.
    pub fn envs(&self) -> Vec<Environment> {
        let inner = self.lock();
        inner.weak_envs.iter().filter_map(Weak::upgrade).map(Environment).collect()
    }

    /// `transaction.lookup_env(uid, context, su)` (environments.py:669):
    /// return the environment that matches the given parameters, or `None` if
    /// not found.
    ///
    /// Deviation from the contract §7, which types the result without
    /// `Option`: Python returns `None` when not found, and the callers of the
    /// port need that information.
    pub fn lookup_env(&self, uid: i64, su: bool, context: &Object) -> Option<Environment> {
        let mut inner = self.lock();
        // Look up in recently accessed environments first; move the match to
        // the front for faster access next time.
        for env_index in 0..inner.recent_envs.len() {
            if let Some(env) = inner.recent_envs[env_index].upgrade() {
                if env.uid == uid && env.su == su && context_eq(&env.context, context) {
                    if env_index > 0 {
                        let env_weak = inner.recent_envs.remove(env_index).expect("index in range");
                        inner.recent_envs.push_front(env_weak);
                    }
                    return Some(Environment(env));
                }
            }
        }

        if inner.weak_envs.len() <= inner.recent_envs.len() {
            return None;
        }

        // Check only the oldest environments, as they were probably created
        // by the original transaction, and we don't want to scan too many.
        for env_index in 0..inner.weak_envs.len() {
            if let Some(env) = inner.weak_envs[env_index].upgrade() {
                if env.uid == uid && env.su == su && context_eq(&env.context, context) {
                    let weak = Arc::downgrade(&env);
                    inner.recent_envs.push_front(weak);
                    if inner.recent_envs.len() > ENVS_SIZE * 2 {
                        compactify_envs_locked(&mut inner);
                    }
                    return Some(Environment(env));
                }
            }
            if env_index > ENVS_SIZE {
                break;
            }
        }

        None
    }

    /// `transaction.add_env(env)` (environments.py:701): add ``env`` to the
    /// environments known by the transaction; the first one with a valid uid
    /// becomes the default environment.
    pub fn add_env(&self, env: &Environment) {
        let mut inner = self.lock();
        let weak = env.downgrade();
        inner.recent_envs.push_front(weak.clone());
        inner.weak_envs.push(weak);
        // the default transaction's environment is the first one with a
        // valid uid
        if inner.default_env.is_none() && env.uid() != 0 {
            inner.default_env = Some(env.downgrade());
        }
        // avoid filling the system with environments
        if inner.recent_envs.len() > ENVS_SIZE * 2 {
            compactify_envs_locked(&mut inner);
        }
    }

    /// `transaction.compactify_envs()` (environments.py:712): deallocate
    /// environments to which nobody has a reference. Python also runs a
    /// generational GC pass between the size thresholds; Rust frees at
    /// drop time, so only the list compaction remains.
    pub fn compactify_envs(&self) {
        let mut inner = self.lock();
        compactify_envs_locked(&mut inner);
    }

    /// `transaction.flush()`: flush pending computations and updates in the
    /// transaction.
    pub async fn flush(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:743 needs env.flush_all (step 2)")
    }

    /// `transaction._check_signaling(cr)` (environments.py:754): check the
    /// sequences in the database and invalidate accordingly. Implemented for
    /// the not-ready case (copy the registry caches into the transaction's
    /// ormcache layers); the ready case needs `registry.get_sequences(cr)`.
    pub fn check_signaling(&self, cr: &Cursor) -> OdooResult<()> {
        let registry = Arc::clone(&self.0.registry);
        let mut inner = self.lock();
        debug_assert!(
            inner.registry_caches.is_empty(),
            "Cannot check in the middle of a transaction",
        );
        for (name, (seq, data)) in &registry.registry_caches {
            inner.registry_caches.insert(name.clone(), (*seq, Arc::clone(data)));
            inner.ormcaches.insert(name.clone(), CacheLayer::new(Some(CacheParent::RegistryData(Arc::clone(data)))));
        }
        if !registry.ready {
            log::debug!("Skip signaling check, registry not ready");
            return Ok(());
        }
        let _ = cr;
        todo!("TODO(port): environments.py:770 needs registry.get_sequences (unit orm-registry)")
    }

    /// `transaction.will_change_registry()`: invalidate the current registry.
    /// Note: registry changes are not thread-safe.
    pub fn will_change_registry(&self) {
        self.lock().registry_invalidated += 1;
    }

    /// `transaction._registry_invalidated`.
    pub fn registry_invalidated(&self) -> u64 {
        self.lock().registry_invalidated
    }

    /// `transaction._reset_registry_change()`: when the registry was
    /// invalidated, re-setup models.
    pub fn reset_registry_change(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:815 needs registry._setup_models__ (unit orm-registry)")
    }

    /// `transaction.invalidate_ormcache(cache_name='default')`: clear the
    /// caches associated to methods decorated with `api.ormcache` if the cache
    /// is in the ``cache_name`` subset.
    pub fn invalidate_ormcache(&self, cache_name: &str) {
        debug_assert!(!cache_name.contains('.'), "invalidate_ormcache takes a cache key");
        let mut inner = self.lock();
        for name in _CACHES_BY_KEY.get(cache_name).into_iter().flatten() {
            inner.ormcaches.insert((*name).to_string(), CacheLayer::new(None));
        }
    }

    /// `transaction.clear_access_cache(model_name='')` — deprecated in Python
    /// ("renamed to invalidate_access_cache").
    pub fn clear_access_cache(&self, model_name: &str) {
        self.invalidate_access_cache(model_name);
    }

    /// `transaction.invalidate_access_cache(model_name='')`: clear the access
    /// cache for record rule checks.
    pub fn invalidate_access_cache(&self, model_name: &str) {
        let mut inner = self.lock();
        for context_dict in inner.access_read.values_mut() {
            if model_name.is_empty() {
                context_dict.clear();
            } else {
                context_dict.remove(model_name);
            }
        }
        inner.wrote = true; // assume we wrote something
    }

    /// `transaction.invalidate_field_data()`: invalidate the cache of all the
    /// fields. Unsafe by default: invalidating a dirty field drops the value
    /// to be written in database.
    pub fn invalidate_field_data(&self) {
        let mut inner = self.lock();
        inner.field_data.clear();
        inner.wrote = true; // assume we wrote something
    }

    /// `transaction.clear()`: clear the caches and pending computations,
    /// access and updates in the transaction and linked environments.
    pub async fn clear(&self) {
        todo!("TODO(port): environments.py:880 needs reset_cached_properties on the envs (unit tools-*, step 2)")
    }

    /// `transaction.reset()`: reset the transaction, performed automatically
    /// after a commit or rollback; reassigns the registry on all its
    /// environments.
    pub async fn reset(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:900 (step 2)")
    }

    /// `with transaction.committing():` (environments.py:937): the body runs,
    /// then the changes are signaled and committed around it.
    pub async fn committing<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        let _ = body;
        todo!("TODO(port): environments.py:937 (step 2)")
    }

    /// `with transaction.rollbacking():` (environments.py:1009): the body
    /// runs, then the state is restored around it.
    pub async fn rollbacking<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        let _ = body;
        todo!("TODO(port): environments.py:1009 (step 2)")
    }

    /// `with cr.savepoint():` on the transaction (contract §7): the body runs
    /// inside a database savepoint; the transaction state is saved before and
    /// merged after, or restored on error.
    pub async fn savepoint<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        let _ = body;
        todo!("TODO(port): environments.py:1024 save_state/merge_state around cr.in_savepoint (step 2)")
    }

    /// `transaction.save_state()`: save the current state of the transaction
    /// for future restore.
    pub fn save_state(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:1024 (step 2)")
    }

    /// `transaction.merge_state()`: merge current state into the last saved
    /// state.
    pub fn merge_state(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:1039 (step 2)")
    }

    /// `transaction.restore_state()`: restore the previously saved state of
    /// the transaction after rollback execution.
    pub fn restore_state(&self) -> OdooResult<()> {
        todo!("TODO(port): environments.py:1052 (step 2)")
    }

    /// `transaction._free_resources()`: free resources used by the
    /// transaction.
    pub fn free_resources(&self) {
        todo!("TODO(port): environments.py:1017 (step 2)")
    }
}

impl fmt::Debug for Transaction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.lock();
        f.debug_struct("Transaction")
            .field("db_name", &self.0.registry.db_name)
            .field("envs", &inner.weak_envs.len())
            .field("registry_sequence", &inner.registry_sequence)
            .finish()
    }
}

/// The `compactify_envs` body, shared by the locked methods.
fn compactify_envs_locked(inner: &mut TransactionData) {
    while inner.recent_envs.len() > ENVS_SIZE {
        inner.recent_envs.pop_back();
    }
    if inner.weak_envs.len() <= ENVS_SIZE {
        return;
    }
    let kept: Vec<_> = inner.weak_envs.iter().filter(|weak| weak.upgrade().is_some()).cloned().collect();
    if kept.len() > ENVS_SIZE * 10 {
        log::debug!("Creating too many environments: {}", kept.len());
    }
    inner.weak_envs = kept;
}

/// Python compares two context dicts by content, ignoring the insertion
/// order; `IndexMap` equality is order-sensitive, so compare key by key.
fn context_eq(a: &Object, b: &Object) -> bool {
    a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|other| v.py_eq(other)))
}

/// `odoo.tools.clean_context(context)` (tools/misc.py:927): remove each
/// entry whose key starts with ``default_``. Local port — it belongs to
/// `odoo_tools::misc` (unit tools-*); move it there when available.
fn clean_context(context: &Object) -> Object {
    context
        .iter()
        .filter(|(key, _)| !key.starts_with("default_"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The `flush` / `save_state` / `restore_state` / `merge_state` hooks the
/// cursor calls around commits, rollbacks and savepoints
/// (`odoo::sql_db::CursorHooks`): the transaction drives them, exactly like
/// Python's `Cursor` calls back into the transaction. The hooks are
/// [`TransactionInner`] itself, whose `Arc` the cursor stores, which keeps
/// the identity [`Transaction::current`] matches.
impl CursorHooks for TransactionInner {
    fn flush(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            todo!("TODO(port): environments.py:743 Transaction.flush (step 2)")
        })
    }

    fn save_state(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            todo!("TODO(port): environments.py:1024 Transaction.save_state (step 2)")
        })
    }

    fn restore_state(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            todo!("TODO(port): environments.py:1052 Transaction.restore_state (step 2)")
        })
    }

    fn merge_state(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            todo!("TODO(port): environments.py:1039 Transaction.merge_state (step 2)")
        })
    }
}

/// Implementation of the cache of records (`Cache`, environments.py:1174): a
/// view over the transaction's `field_data`, partitioned by field then by
/// record. The bodies belong to step 2, which owns the field cache layout.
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

    /// `cache.contains(record, field)`: whether ``record`` has a value for
    /// ``field``.
    pub fn contains(&self, record: &Records, field: &FieldDef) -> OdooResult<bool> {
        let _ = (record, field);
        todo!("TODO(port): environments.py:1227 needs field._get_cache (step 2)")
    }

    /// `cache.contains_field(field)`: whether ``field`` has a value for at
    /// least one record.
    pub fn contains_field(&self, field: &FieldKey) -> bool {
        let inner = self.transaction.lock();
        match inner.field_data.get(field) {
            None => false,
            // 'cache' keys are tuples if 'field' is context-dependent, record
            // ids otherwise; Python checks `any(value for value in
            // cache.values())` for context-dependent fields
            Some(cache) => !cache.is_null(),
        }
    }

    /// `cache.get(record, field)`: the value of ``field`` for ``record``;
    /// Python raises `CacheMiss` when absent.
    pub fn get(&self, record: &Records, field: &FieldDef) -> OdooResult<Value> {
        let _ = (record, field);
        todo!("TODO(port): environments.py:1241 needs field._get_cache (step 2)")
    }

    /// `cache.get(record, field, default)`: the value, or ``default``.
    pub fn get_or(&self, record: &Records, field: &FieldDef, default: Value) -> OdooResult<Value> {
        let _ = (record, field, default);
        todo!("TODO(port): environments.py:1241 (step 2)")
    }

    /// `cache.set(record, field, value, dirty=False)`: set the value of
    /// ``field`` for ``record``.
    pub fn set(&self, record: &Records, field: &FieldDef, value: Value, dirty: bool) -> OdooResult<()> {
        let _ = (record, field, value, dirty);
        todo!("TODO(port): environments.py:1251 needs field._update_cache (step 2)")
    }

    /// `cache.update(records, field, values, dirty=False)`: set the values of
    /// ``field`` for several ``records``.
    pub fn update(&self, records: &Records, field: &FieldDef, values: Vec<Value>, dirty: bool) -> OdooResult<()> {
        let _ = (records, field, values, dirty);
        todo!("TODO(port): environments.py:1262 (step 2)")
    }

    /// `cache.update_raw(...)`: a variant of [`Cache::update`] without the
    /// logic for translated fields.
    pub fn update_raw(&self, records: &Records, field: &FieldDef, values: Vec<Value>, dirty: bool) -> OdooResult<()> {
        let _ = (records, field, values, dirty);
        todo!("TODO(port): environments.py:1274 (step 2)")
    }

    /// `cache.remove(record, field)`: remove the value of ``field`` for
    /// ``record``.
    pub fn remove(&self, record: &Records, field: &FieldDef) -> OdooResult<()> {
        let _ = (record, field);
        todo!("TODO(port): environments.py:1283 (step 2)")
    }

    /// `cache.get_values(records, field)`: the cached values of ``field`` for
    /// ``records``.
    pub fn get_values(&self, records: &Records, field: &FieldDef) -> OdooResult<Vec<Value>> {
        let _ = (records, field);
        todo!("TODO(port): environments.py:1292 (step 2)")
    }

    /// `cache.get_fields(record)`: the fields with a value for ``record``.
    pub fn get_fields(&self, record: &Records) -> OdooResult<Vec<FieldDef>> {
        let _ = record;
        todo!("TODO(port): environments.py:1301 (step 2)")
    }

    /// `cache.get_records(model, field, all_contexts=False)`: the records of
    /// ``model`` that have a value for ``field``.
    pub fn get_records(&self, model: &Records, field: &FieldDef, all_contexts: bool) -> OdooResult<Records> {
        let _ = (model, field, all_contexts);
        todo!("TODO(port): environments.py:1307 (step 2)")
    }

    /// `cache.get_missing_ids(records, field)`: the ids of ``records`` that
    /// have no value for ``field``.
    pub fn get_missing_ids(&self, records: &Records, field: &FieldDef) -> OdooResult<Vec<Id>> {
        let _ = (records, field);
        todo!("TODO(port): environments.py:1320 needs field._cache_missing_ids (step 2)")
    }

    /// `cache.invalidate(spec=None)`: invalidate the cache, partially or
    /// totally depending on ``spec`` (`[(field, ids), (field, None), ...]`).
    pub async fn invalidate(&self, spec: Option<InvalidateSpec>) -> OdooResult<()> {
        let _ = spec;
        todo!("TODO(port): environments.py:1324 needs field._invalidate_cache (step 2)")
    }

    /// `cache.clear()`: invalidate the cache and its dirty flags.
    pub fn clear(&self) {
        let mut inner = self.transaction.lock();
        inner.field_data.clear();
        inner.field_dirty.clear();
        inner.field_data_patches.clear();
    }

    /// `cache.check(env)`: check the consistency of the cache for the given
    /// environment (a debugging tool).
    pub async fn check(&self, env: &Environment) {
        let _ = env;
        todo!("TODO(port): environments.py:1351 (step 2)")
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::FieldDef;

    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = crate::model_class::ModelClass::new(
            "res.partner",
            crate::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.models.insert("res.partner".into(), Arc::new(class));
        Arc::new(registry)
    }

    #[test]
    fn test_environment_detached_accessors() {
        let registry = test_registry();
        let env = Environment::detached(Arc::clone(&registry));
        assert_eq!(env.uid(), SUPERUSER_ID);
        assert!(env.su());
        assert!(env.context().is_empty());
        assert!(Environment::ptr_eq(&env, &env));
        assert!(env.cr_opt().is_none());
        assert_eq!(env.registry().db_name, "test_db");
        // Mapping semantics
        assert!(env.contains_model("res.partner"));
        assert!(!env.contains_model("sale.order"));
        assert_eq!(env.len(), 1);
        assert_eq!(env.model_names().collect::<Vec<_>>(), vec!["res.partner"]);
        // env[name]: an empty recordset of the model
        let partners = env.model("res.partner");
        assert_eq!(partners.model_name(), "res.partner");
        assert!(partners.is_empty());
        // env.lang / technical_lang
        assert_eq!(env.lang(), None);
        let ctx_env = env.derived(None, Some(vals! {"lang": "fr_FR"}), None).unwrap();
        assert_eq!(ctx_env.lang().as_deref(), Some("fr_FR"));
        assert_eq!(ctx_env.technical_lang(), "fr_FR");
        let edit_env = ctx_env
            .derived(None, Some(vals! {"lang": "fr_FR", "edit_translations": true}), None)
            .unwrap();
        assert_eq!(edit_env.technical_lang(), "_fr_FR");
    }

    #[test]
    fn test_transaction_lookup_and_add_env() {
        let registry = test_registry();
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        let env1 = Environment::from_parts(None, 2, vals! {"lang": "en_US"}, false, Arc::clone(&registry), transaction.clone());
        let env2 = Environment::from_parts(None, 2, vals! {"lang": "fr_FR"}, false, Arc::clone(&registry), transaction.clone());
        let env3 = Environment::from_parts(None, 3, Object::new(), true, Arc::clone(&registry), transaction.clone());

        // lookup by (uid, su, context), ignoring the insertion order of keys
        let found = transaction
            .lookup_env(2, false, &vals! {"lang": "fr_FR"})
            .expect("env2 matches");
        assert!(Environment::ptr_eq(&found, &env2));
        // the whole context must match (Python: `env.context == context`)
        assert!(transaction.lookup_env(2, false, &vals! {"tz": "UTC", "lang": "en_US"}).is_none());
        let found = transaction.lookup_env(2, false, &vals! {"lang": "en_US"}).expect("env1 matches");
        assert!(Environment::ptr_eq(&found, &env1));
        let found = transaction.lookup_env(3, true, &Object::new()).expect("env3 matches");
        assert!(Environment::ptr_eq(&found, &env3));
        // no match
        assert!(transaction.lookup_env(42, false, &Object::new()).is_none());

        // the first environment with a valid uid is the default one
        let default = transaction.default_env().expect("a default env");
        assert!(Environment::ptr_eq(&default, &env1));

        // a uid of 0 is not a valid default
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        let env0 = Environment::from_parts(None, 0, Object::new(), false, Arc::clone(&registry), transaction.clone());
        let env1 = Environment::from_parts(None, 1, Object::new(), false, Arc::clone(&registry), transaction.clone());
        let default = transaction.default_env().expect("default skips uid 0");
        assert!(Environment::ptr_eq(&default, &env1));
        drop((env0, env1));
    }

    #[test]
    fn test_environment_new_reuses_transaction() {
        // Without a database, `Environment::new` cannot run; check the pieces
        // it is made of instead: the transaction bookkeeping around weak envs.
        let registry = test_registry();
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        let env = Environment::from_parts(None, 2, Object::new(), false, Arc::clone(&registry), transaction.clone());
        assert_eq!(transaction.envs().len(), 1);
        // compactify keeps envs somebody references
        transaction.compactify_envs();
        assert_eq!(transaction.envs().len(), 1);
        drop(env.clone());
        // dropping the last handle frees the environment (weak handles)
        drop(env);
        transaction.compactify_envs();
        assert_eq!(transaction.envs().len(), 0);
    }

    #[test]
    fn test_transaction_invalidate_and_will_change() {
        let registry = test_registry();
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        assert_eq!(transaction.registry_invalidated(), 0);
        transaction.will_change_registry();
        assert_eq!(transaction.registry_invalidated(), 1);

        // invalidate_access_cache clears one model or everything
        let mut ctx_cache = HashMap::new();
        ctx_cache.insert("res.partner".to_string(), {
            let mut m = HashMap::new();
            m.insert(Id::Db(1), true);
            m
        });
        let access_key = AccessContext::of(&v!((2,)));
        transaction.lock().access_read.insert(access_key.clone(), ctx_cache);
        transaction.invalidate_access_cache("res.partner");
        assert!(
            transaction
                .lock()
                .access_read
                .get(&access_key)
                .map(|m| m.is_empty())
                .unwrap_or(true)
        );
        // invalidate_field_data clears the field caches
        transaction
            .lock()
            .field_data
            .insert(("res.partner".into(), "name".into()), v!("x"));
        transaction.invalidate_field_data();
        assert!(transaction.lock().field_data.is_empty());
    }

    #[test]
    fn test_cache_layer() {
        let registry_data = Arc::new(CacheData::new(10));
        registry_data.insert(CacheKey::of(&v!(1)), v!("registry"));

        let mut layer = CacheLayer::new(Some(CacheParent::RegistryData(Arc::clone(&registry_data))));
        layer.set(CacheKey::of(&v!(2)), v!("local"));
        // reads go through the parent
        assert_eq!(layer.get(&CacheKey::of(&v!(1))).and_then(|v| v.as_str().map(str::to_string)), Some("registry".into()));
        assert_eq!(layer.get(&CacheKey::of(&v!(2))), Some(v!("local")));
        assert!(layer.contains(&CacheKey::of(&v!(1))));
        // keys: parent first (minus local), then local
        let keys = layer.keys();
        assert_eq!(keys, vec![CacheKey::of(&v!(1)), CacheKey::of(&v!(2))]);
        assert_eq!(layer.len(), 2);
        assert_eq!(layer.snapshot().len(), 2);

        // update_parent pushes the local data into the registry LRU
        layer.update_parent();
        assert_eq!(layer.data.len(), 0);
        assert_eq!(registry_data.get(&CacheKey::of(&v!(2))), Some(v!("local")));

        // layered cache layers (savepoints)
        let mut base = CacheLayer::new(None);
        base.set(CacheKey::of(&v!(3)), v!("base"));
        let mut child = CacheLayer::new(Some(CacheParent::Layer(Box::new(base))));
        child.set(CacheKey::of(&v!(4)), v!("child"));
        assert_eq!(child.keys().len(), 2);
        child.update_parent();
        assert_eq!(child.data.len(), 0);
        // the parent (boxed) now holds the child's data
        let CacheParent::Layer(parent) = child.parent.as_ref().unwrap() else { panic!() };
        assert_eq!(parent.get(&CacheKey::of(&v!(4))), Some(v!("child")));

        // clear clears the whole chain
        child.clear();
        assert!(child.get(&CacheKey::of(&v!(3))).is_none());
    }

    #[test]
    fn test_starred_display() {
        assert_eq!(format!("{}", Starred(v!(5))), "5*");
        assert_eq!(format!("{}", Starred(v!("x"))), "'x'*");
    }
}
