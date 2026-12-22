//! Port of `odoo/orm/environments.py`, the `Transaction` part
//! (environments.py:581-1090): signaling against the registry, the savepoint
//! state stack, committing / rollbacking and the invalidations, plus the
//! `odoo::sql_db::CursorHooks` impl that installs the transaction on the
//! cursor.
//!
//! The method bodies live on [`TransactionInner`] (the cursor hooks receive
//! it); [`Transaction`] delegates to them.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex, RwLock, Weak};

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use odoo::prelude::*;
use odoo::sql_db::{BoxFuture, Cursor, CursorHooks};

use odoo_tools::lru::Lru;

use crate::environments::cache::{CacheData, CacheKey, CacheLayer, CacheParent};
use crate::environments::{Environment, ENVS_SIZE, Transaction, TransactionData, TransactionInner, TransactionState};
use crate::registry::{Registry, _CACHES_BY_KEY, _REGISTRY_CACHES};

impl TransactionInner {
    /// The lock over the transaction data (the codebase idiom of `Cursor`).
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, TransactionData> {
        self.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The read view of the registry.
    pub(crate) fn read_registry(&self) -> Arc<Registry> {
        self.registry.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Rebind the transaction to another registry (Python:
    /// `self.registry = registry = Registry.new(...)`).
    fn set_registry(&self, registry: Arc<Registry>) {
        *self.registry.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = registry;
    }

    /// `transaction._check_signaling(cr)` — the synchronous part
    /// (environments.py:754, up to the readiness check): copy the registry
    /// caches into the transaction's ormcache layers. Called by
    /// [`Environment::new`], which is synchronous per the contract.
    pub(crate) fn prime_registry_caches(&self) {
        let mut data = self.lock();
        if !data.registry_caches.is_empty() {
            return; // Python: assert not _registry_caches__ — already primed
        }
        let registry = self.read_registry();
        // Python takes `registry.registry_cache_lock` here; the port's
        // registry caches are behind their own mutex
        let caches = registry.registry_caches();
        for (name, (seq, cache)) in caches.iter() {
            data.registry_caches.insert(name.clone(), (*seq, Arc::clone(cache)));
            data.ormcaches.insert(
                name.clone(),
                Arc::new(Mutex::new(CacheLayer::new(Some(CacheParent::RegistryData(Arc::clone(cache)))))),
            );
        }
    }

    /// `transaction._check_signaling(cr)` (environments.py:754): check the
    /// sequences in the database and invalidate accordingly.
    ///
    /// When the registry changed, create a new registry and rebind to it.
    /// Otherwise, invalidate named caches and their dependencies. This is the
    /// async (database) part, awaited at the start of a request; the
    /// synchronous part is [`TransactionInner::prime_registry_caches`].
    pub(crate) async fn check_signaling(&self, cr: &Cursor) -> OdooResult<()> {
        if self.lock().registry_caches.is_empty() {
            self.prime_registry_caches();
        }
        let registry = self.read_registry();
        if !registry.ready {
            log::debug!("Skip signaling check, registry not ready");
            return Ok(());
        }

        let (db_registry_sequence, db_cache_sequences) = registry.get_sequences(cr).await?;
        let mut changes = String::new();
        // Check if the model registry must be reloaded
        let registry_sequence = registry.registry_sequence();
        if registry_sequence != db_registry_sequence {
            log::info!("Reloading the model registry after database signaling.");
            let db_name = registry.db_name.clone();
            let new_registry = Registry::new(db_name, Vec::new(), Vec::new(), Vec::new(), None, 15)?;
            self.set_registry(Arc::clone(&new_registry));
            let registry = new_registry;
            {
                let mut data = self.lock();
                let caches = registry.registry_caches();
                data.registry_caches = caches.iter().map(|(n, (s, c))| (n.clone(), (*s, Arc::clone(c)))).collect();
                for (name, (_seq, cache)) in caches.iter() {
                    data.ormcaches.insert(
                        name.clone(),
                        Arc::new(Mutex::new(CacheLayer::new(Some(CacheParent::RegistryData(Arc::clone(cache)))))),
                    );
                }
            }
            changes.push_str(&format!("[Registry - {registry_sequence} -> {db_registry_sequence}]"));
            // rebind all environments to the new registry
            self.clear_tx()?;
        } else {
            // Check if the model caches must be invalidated.
            let mut invalidated: Vec<String> = Vec::new();
            {
                let mut data = self.lock();
                let mut caches = registry.registry_caches();
                for (cache_name, expected_sequence) in &db_cache_sequences {
                    let cache_sequence = match data.registry_caches.get(cache_name) {
                        Some((cache_sequence, _)) => *cache_sequence,
                        None => continue,
                    };
                    if cache_sequence == *expected_sequence {
                        continue;
                    }
                    let entry = (
                        expected_sequence.to_owned(),
                        Arc::new(Lru::new(_REGISTRY_CACHES[cache_name.as_str()])),
                    );
                    caches.insert(cache_name.clone(), entry.clone());
                    data.registry_caches.insert(cache_name.clone(), entry);
                    data.ormcaches
                        .insert(cache_name.clone(), Arc::new(Mutex::new(CacheLayer::new(None))));
                    for name in _CACHES_BY_KEY.get(cache_name.as_str()).into_iter().flatten() {
                        if name.contains('.') {
                            let current_seq = data
                                .registry_caches
                                .get(*name)
                                .map(|(seq, _)| *seq)
                                .unwrap_or(0);
                            let entry = (current_seq + 1, Arc::new(Lru::new(_REGISTRY_CACHES[*name])));
                            caches.insert(name.to_string(), entry.clone());
                            data.registry_caches.insert(name.to_string(), entry);
                            data.ormcaches
                                .insert(name.to_string(), Arc::new(Mutex::new(CacheLayer::new(None))));
                        }
                        invalidated.push(name.to_string());
                    }
                    changes.push_str(&format!("[Cache {cache_name} - {cache_sequence} -> {expected_sequence}]"));
                }
            }
            if !invalidated.is_empty() {
                invalidated.sort();
                log::info!("Invalidating caches after database signaling: {:?}", invalidated);
            }
        }
        if !changes.is_empty() {
            log::debug!("Multiprocess signaling check: {changes}");
        }
        Ok(())
    }

    /// `transaction._reset_registry_change()` (environments.py:815): when the
    /// registry was invalidated, re-setup models.
    pub(crate) async fn reset_registry_change(&self) -> OdooResult<()> {
        {
            let data = self.lock();
            // Python: `assert not self.field_data, "Transaction must be cleared"`
            if !data.field_data.is_empty() {
                return Err(OdooError::internal("Transaction must be cleared"));
            }
        }
        let env = {
            let data = self.lock();
            data.default_env
                .as_ref()
                .and_then(Weak::upgrade)
                .map(Environment)
                .or_else(|| {
                    data.weak_envs.iter().filter_map(Weak::upgrade).next().map(Environment)
                })
        };
        let Some(env) = env else {
            return Err(OdooError::internal("resetting registry changes, but no cursor found!"));
        };
        let cr = env.cr().clone();
        let registry = self.read_registry();
        // retrieve the latest registry sequence to avoid recreating the
        // registry while checking signaling
        let (new_sequence, _caches) = registry.get_sequences(&cr).await?;
        // if we are executing post-rollback and the registry sequence changed,
        // skip resetup of the registry, a new one will be created
        if cr.is_closed() && registry.registry_sequence() != new_sequence {
            return Ok(());
        }
        registry.set_registry_sequence(new_sequence);
        self.lock().registry_sequence = new_sequence;
        // Python: `registry._setup_models__(cr)` re-runs the model setup on
        // the shared registry in place. The port's `Registry::setup_models`
        // (registry.rs) takes `&mut self` while the transaction only holds an
        // `Arc<Registry>` — the mutable setup state must become
        // interior-mutable (or the setup must take `self: &Arc<Self>`)
        // before this call can be made.
        todo!("TODO(port): environments.py:832 calls registry._setup_models__ — Registry::setup_models takes &mut self but the transaction holds Arc<Registry> (registry.rs needs an Arc-based setup entry)")
    }

    /// `transaction.clear()`: clear the caches and pending computations,
    /// access and updates in the transaction and linked environments
    /// (environments.py:880).
    ///
    /// Python also calls `reset_cached_properties(env)` on every environment
    /// (dropped in the port: cached values are explicit fields, see
    /// odoo-tools/func.rs).
    pub(crate) fn clear_tx(&self) -> OdooResult<()> {
        let mut data = self.lock();
        data.access_read.clear(); // faster invalidate_access_cache
        data.field_data.clear(); // invalidate_field_data()
        data.wrote = true;
        data.field_data_patches.clear();
        data.field_dirty.clear();
        data.tocompute.clear();
        data.recent_envs.clear();
        compactify_envs_locked(&mut data);
        drop(data);
        // all envs of the transaction share the same cursor
        if let Some(env) = self.envs().first() {
            env.cr().cache.lock().expect("cr cache lock").clear();
        }
        Ok(())
    }

    /// `transaction.reset()` (environments.py:900): reset the transaction,
    /// performed automatically after a commit or rollback; reassigns the
    /// registry on all its environments.
    pub(crate) async fn reset_tx(&self) -> OdooResult<()> {
        // get the registry and rebuild the stack of states
        let current = self.read_registry();
        let new_registry = Registry::get_or_new(&current.db_name)?;
        let registry_invalidated = self.lock().registry_invalidated;
        if Arc::ptr_eq(&current, &new_registry) {
            if registry_invalidated > 0 {
                self.clear_tx()?; // clear existing data if any
                self.reset_registry_change().await?;
            }
        } else {
            self.set_registry(Arc::clone(&new_registry));
            self.lock().registry_invalidated = 0;
        }
        let registry = self.read_registry();
        // the registry sequence can change during testing, always copy it
        let registry_sequence = registry.registry_sequence();
        {
            let mut data = self.lock();
            data.registry_sequence = registry_sequence;
            let invalidated = data.registry_invalidated;
            let rebuilt: Vec<TransactionState> = data
                .state_stack
                .iter()
                .map(|state| TransactionState {
                    default_env: state.default_env.clone(),
                    ormcaches: state.ormcaches.clone(),
                    registry_invalidated: invalidated,
                    registry_sequence,
                })
                .collect();
            data.state_stack = rebuilt;
        }

        self.clear_tx()?;

        // recheck signaling for the ormcache
        let env = {
            let data = self.lock();
            data.default_env
                .as_ref()
                .and_then(Weak::upgrade)
                .map(Environment)
                .or_else(|| data.weak_envs.iter().filter_map(Weak::upgrade).next().map(Environment))
        };
        if let Some(env) = env {
            // Python: `not env.cr._closing`; the port has no closing flag —
            // `is_closed()` stands in (see the status file, Deviations)
            if !env.cr().is_closed() {
                self.lock().registry_caches.clear();
                self.check_signaling(env.cr()).await?;
            }
        }
        Ok(())
    }

    /// `with transaction.committing():` (environments.py:936): context for
    /// committing the connection — the ``body`` does the actual
    /// `cr.commit()`; the transaction signals the cache changes before and
    /// propagates the ormcache layers into the registry after.
    pub(crate) async fn committing_tx<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce(Cursor) -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        {
            let data = self.lock();
            debug_assert!(
                data.state_stack.is_empty(),
                "Pending savepoints not released, cannot commit!"
            );
        }
        let registry = self.read_registry();
        let env = {
            let data = self.lock();
            data.default_env
                .as_ref()
                .and_then(Weak::upgrade)
                .map(Environment)
                .or_else(|| data.weak_envs.iter().filter_map(Weak::upgrade).next().map(Environment))
        };
        let Some(env) = env else {
            log::debug!("no cursor to flush signaling");
            self.flush_tx().await?;
            let result = body(Cursor::detached(&registry.db_name)).await;
            {
                let data = self.lock();
                for layer in data.ormcaches.values() {
                    layer.lock().expect("cache layer lock").update_parent();
                }
            }
            self.reset_tx().await?;
            return result;
        };
        let cr = env.cr().clone();
        cr.flush().await?; // flush remaining changes

        // Signal changes
        let mut push_caches: IndexMap<String, (i64, Arc<CacheData>)> = IndexMap::new();
        let mut names: Vec<String> = Vec::new();
        {
            let data = self.lock();
            if data.registry_invalidated > 0 {
                names.push("registry".to_string());
            }
            let cache_names: Vec<String> = data.registry_caches.keys().cloned().collect();
            for name in cache_names {
                let Some((seq, _registry_data)) = data.registry_caches.get(&name).cloned() else { continue };
                let Some(layer_arc) = data.ormcaches.get(&name).cloned() else { continue };
                let mut layer = layer_arc.lock().expect("cache layer lock");
                if layer.parent.is_some() {
                    let invalidated_in_setup = match layer.parent.as_ref() {
                        Some(CacheParent::RegistryData(cache)) => cache.contains(&CacheKey::raw("invalidated_in_setup")),
                        Some(CacheParent::Layer(parent)) => parent
                            .lock()
                            .expect("cache layer lock")
                            .contains(&CacheKey::raw("invalidated_in_setup")),
                        None => false,
                    };
                    if invalidated_in_setup {
                        let size = _REGISTRY_CACHES[name.as_str()];
                        push_caches.insert(name.clone(), (seq, Arc::new(Lru::new(size))));
                    }
                    continue; // not invalidated
                }
                if _CACHES_BY_KEY.contains_key(name.as_str()) {
                    names.push(name.clone());
                }
                let size = _REGISTRY_CACHES[name.as_str()];
                let parent = Arc::new(Lru::new(size));
                layer.parent = Some(CacheParent::RegistryData(Arc::clone(&parent)));
                push_caches.insert(name.clone(), (seq + 1, parent));
            }
        }

        // Propagate the cache to the registry after the commit. Python locks
        // the registry (or its cache lock) so that another transaction cannot
        // check signaling between the commit and the push of the caches; the
        // port holds the registry caches mutex (single-writer signaling).
        let result = {
            let mut caches = registry.registry_caches();
            // signal changes just before committing to consume the sequence as
            // late as possible
            registry.signal_changes(&cr, &names).await?;
            // commit — the body
            let result = body(cr.clone()).await;
            // Update caches
            for (name, entry) in &push_caches {
                caches.insert(name.clone(), entry.clone());
            }
            result
        };
        {
            let mut data = self.lock();
            for layer in data.ormcaches.values() {
                layer.lock().expect("cache layer lock").update_parent();
            }
            // Skip resetting the registry because the transaction should leave
            // the registry in a correct state.
            data.registry_invalidated = 0;
        }
        self.reset_tx().await?;
        self.lock().wrote = false;
        result
    }

    /// `with transaction.rollbacking():` (environments.py:1009): context for
    /// rollbacking the connection — the ``body`` does the actual
    /// `cr.rollback()`, then the transaction state is restored.
    pub(crate) async fn rollbacking_tx<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce(Cursor) -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        {
            let data = self.lock();
            debug_assert!(
                data.state_stack.is_empty(),
                "Pending savepoints not released, cannot rollback!"
            );
        }
        let env = {
            let data = self.lock();
            data.default_env
                .as_ref()
                .and_then(Weak::upgrade)
                .map(Environment)
                .or_else(|| data.weak_envs.iter().filter_map(Weak::upgrade).next().map(Environment))
        };
        let result = match env {
            Some(env) => body(env.cr().clone()).await,
            None => body(Cursor::detached(&self.read_registry().db_name)).await,
        };
        self.restore_state_tx().await?;
        self.lock().wrote = false;
        result
    }

    /// `transaction._free_resources()` (environments.py:1017): free resources
    /// used by the transaction. Python drops the maps entirely (`= None`);
    /// the port clears them.
    pub(crate) fn free_resources_tx(&self) {
        let mut data = self.lock();
        data.default_env = None; // break the cyclic reference
        data.recent_envs.clear();
        data.registry_caches = HashMap::new();
        data.ormcaches = HashMap::new();
    }

    /// `transaction.flush()`: flush pending computations and updates in the
    /// transaction (environments.py:743).
    pub(crate) async fn flush_tx(&self) -> OdooResult<()> {
        let default_env = {
            let data = self.lock();
            data.default_env.as_ref().and_then(Weak::upgrade).map(Environment)
        };
        if let Some(default_env) = default_env {
            return default_env.flush_all().await;
        }
        let registry = self.read_registry();
        let envs: Vec<Environment> = {
            let data = self.lock();
            data.weak_envs.iter().filter_map(Weak::upgrade).map(Environment).collect()
        };
        for env in envs {
            log::warn!("Missing default_env, flushing as public user");
            // Python: `Environment(env.cr, public_user.id, {}).flush_all()`
            let public_user = env.ref_("base.public_user", true).await?;
            let Some(public_user) = public_user else { break };
            let env = Environment::new(
                env.cr().clone(),
                public_user.id()?.as_i64().unwrap_or(0),
                Object::new(),
                false,
                Arc::clone(&registry),
            )?;
            return env.flush_all().await;
        }
        Ok(())
    }

    /// `transaction.save_state()` (environments.py:1024): save the current
    /// state of the transaction for future restore.
    pub(crate) async fn save_state_tx(&self) -> OdooResult<()> {
        self.flush_tx().await?;
        let mut data = self.lock();
        let state = TransactionState {
            default_env: data.default_env.clone(),
            ormcaches: data.ormcaches.clone(),
            registry_invalidated: data.registry_invalidated,
            registry_sequence: data.registry_sequence,
        };
        data.state_stack.push(state);
        // create a new layer for the cache; the saved layers become the
        // parents of the new ones (Python aliases both, see `CacheParent`)
        let new_layers: HashMap<String, Arc<Mutex<CacheLayer>>> = data
            .ormcaches
            .iter()
            .map(|(name, layer)| {
                (
                    name.clone(),
                    Arc::new(Mutex::new(CacheLayer::new(Some(CacheParent::Layer(Arc::clone(layer)))))),
                )
            })
            .collect();
        data.ormcaches = new_layers;
        Ok(())
    }

    /// `transaction.merge_state()` (environments.py:1039): merge current
    /// state into the last saved state.
    pub(crate) fn merge_state_tx(&self) -> OdooResult<()> {
        let mut data = self.lock();
        // Python: `assert self._state_stack__, "no state to pop"`
        let Some(state) = data.state_stack.pop() else {
            return Err(OdooError::internal("no state to pop"));
        };
        let mut state_layers = state.ormcaches;
        for (name, layer_arc) in data.ormcaches.iter() {
            let mut layer = layer_arc.lock().expect("cache layer lock");
            if layer.parent.is_none() {
                // now, the parent layer invalidates the cache; the shared
                // layer is both this layer's parent and the saved state's
                let shared = Arc::new(Mutex::new(CacheLayer::new(None)));
                layer.parent = Some(CacheParent::Layer(Arc::clone(&shared)));
                state_layers.insert(name.clone(), shared);
            }
            layer.update_parent();
        }
        data.ormcaches = state_layers;
        Ok(())
    }

    /// `transaction.restore_state()` (environments.py:1052): restore the
    /// previously saved state of the transaction after rollback execution
    /// (on savepoint or connection).
    pub(crate) async fn restore_state_tx(&self) -> OdooResult<()> {
        let (default_env, parent_ormcaches, registry_invalidated): (
            Option<Weak<crate::environments::EnvironmentInner>>,
            HashMap<String, Arc<Mutex<CacheLayer>>>,
            u64,
        ) = {
            let data = self.lock();
            match data.state_stack.last() {
                Some(state) => (
                    state.default_env.clone(),
                    state.ormcaches.clone(),
                    state.registry_invalidated,
                ),
                None => {
                    let registry = self.read_registry();
                    let caches = registry.registry_caches();
                    (
                        None,
                        caches
                            .iter()
                            .map(|(name, (_seq, cache))| {
                                (
                                    name.clone(),
                                    Arc::new(Mutex::new(CacheLayer::new(Some(CacheParent::RegistryData(Arc::clone(cache)))))),
                                )
                            })
                            .collect(),
                        0,
                    )
                }
            }
        };

        {
            let data = self.lock();
            if !data.wrote {
                // if we rollback on a transaction that did not write anything,
                // we can still push the cached values to the parent layer
                for layer in data.ormcaches.values() {
                    layer.lock().expect("cache layer lock").update_parent();
                }
            }
        }

        let env = {
            let data = self.lock();
            data.default_env
                .as_ref()
                .and_then(Weak::upgrade)
                .map(Environment)
                .or_else(|| data.weak_envs.iter().filter_map(Weak::upgrade).next().map(Environment))
        };
        // Python: `cr is None or not cr._closing or cr.postrollback` — the
        // port's Cursor has no closing/postrollback accessors; `is_closed()`
        // stands in (see the status file, Deviations)
        let cr_available = match &env {
            None => true,
            Some(env) => !env.cr().is_closed(),
        };
        let sequence_changed = {
            let data = self.lock();
            data.state_stack.is_empty() || self.read_registry().registry_sequence() != data.registry_sequence
        };
        if cr_available && sequence_changed {
            // registry changed or rollback, reset the transaction
            self.reset_tx().await?;
            self.lock().registry_invalidated = registry_invalidated;
            return Ok(());
        }

        self.clear_tx()?;
        let needs_registry_reset = {
            let mut data = self.lock();
            data.ormcaches = parent_ormcaches
                .iter()
                .map(|(name, layer)| {
                    (
                        name.clone(),
                        Arc::new(Mutex::new(CacheLayer::new(Some(CacheParent::Layer(Arc::clone(layer)))))),
                    )
                })
                .collect();
            let current_invalidated = data.registry_invalidated;
            if current_invalidated > 0 && current_invalidated != registry_invalidated {
                true
            } else {
                data.registry_invalidated = registry_invalidated;
                false
            }
        };
        if needs_registry_reset {
            self.reset_registry_change().await?;
        }
        if let Some(default_env) = default_env {
            self.lock().default_env = Some(default_env);
        }
        Ok(())
    }

    /// `transaction.invalidate_access_cache(model_name='')`: clear the access
    /// cache for record rule checks (environments.py:857).
    pub(crate) fn invalidate_access_cache(&self, model_name: &str) {
        let mut data = self.lock();
        for context_dict in data.access_read.values_mut() {
            if model_name.is_empty() {
                context_dict.clear();
            } else {
                context_dict.remove(model_name);
            }
        }
        data.wrote = true; // assume we wrote something
    }

    /// `transaction.invalidate_field_data()`: invalidate the cache of all the
    /// fields (environments.py:867). Unsafe by default: invalidating a dirty
    /// field drops the value to be written in database.
    pub(crate) fn invalidate_field_data(&self) {
        let mut data = self.lock();
        data.field_data.clear();
        data.wrote = true; // assume we wrote something
    }

    /// `transaction.invalidate_ormcache(cache_name='default')` (environments.py:835):
    /// clear the caches associated to methods decorated with `api.ormcache`
    /// if the cache is in the ``cache_name`` subset.
    pub(crate) fn invalidate_ormcache(&self, cache_name: &str) {
        debug_assert!(!cache_name.contains('.'), "invalidate_ormcache takes a cache key");
        let mut data = self.lock();
        for name in _CACHES_BY_KEY.get(cache_name).into_iter().flatten() {
            data.ormcaches
                .insert((*name).to_string(), Arc::new(Mutex::new(CacheLayer::new(None))));
        }
    }

    /// The environments still alive (for [`Transaction::envs`] and `clear`).
    pub(crate) fn envs(&self) -> Vec<Environment> {
        self.lock().weak_envs.iter().filter_map(Weak::upgrade).map(Environment).collect()
    }
}

impl Transaction {
    /// The lock over the transaction data (the codebase idiom of `Cursor`).
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, TransactionData> {
        self.0.lock()
    }

    /// `Transaction(registry)` installed on ``cr`` as its cursor hooks
    /// (environments.py:608 + contract §7: "installs itself as the cursor's
    /// hooks").
    pub fn new(cr: &Cursor, registry: Arc<Registry>) -> Transaction {
        let transaction = Transaction::for_registry(registry);
        cr.set_transaction(Some(transaction.as_hooks()));
        transaction
    }

    /// `Transaction(registry)` (environments.py:608) without a cursor: the
    /// transaction of a detached environment, or a transaction built before
    /// the cursor that will adopt it.
    pub fn for_registry(registry: Arc<Registry>) -> Transaction {
        let registry_sequence = registry.registry_sequence();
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
                protected: odoo_tools::misc::StackMap::default(),
                tocompute: HashMap::new(),
                access_read: HashMap::new(),
            }),
            registry: RwLock::new(registry),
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
        self.0.read_registry()
    }

    /// The default environment, used for flushing (`self.default_env`).
    pub fn default_env(&self) -> Option<Environment> {
        self.lock().default_env.as_ref().and_then(Weak::upgrade).map(Environment)
    }

    /// `transaction.default_env = env` (service/model.py:100, service/common.py:29):
    /// force the environment flushing works with — the automatic rule of
    /// [`Transaction::add_env`] keeps the *first* environment with a uid.
    pub fn set_default_env(&self, env: &Environment) {
        self.lock().default_env = Some(env.downgrade());
    }

    /// `transaction.envs`: all the environments still alive, in order of
    /// creation (environments.py:663).
    pub fn envs(&self) -> Vec<Environment> {
        self.0.envs()
    }

    /// `transaction.lookup_env(uid, context, su)` (environments.py:669):
    /// return the environment that matches the given parameters, or `None` if
    /// not found.
    ///
    /// Deviation from the contract §7, which types the result without
    /// `Option`: Python returns `None` when not found, and the callers of the
    /// port need that information.
    pub fn lookup_env(&self, uid: i64, su: bool, context: &Object) -> Option<Environment> {
        let mut data = self.lock();
        // Look up in recently accessed environments first; move the match to
        // the front for faster access next time.
        for env_index in 0..data.recent_envs.len() {
            if let Some(env) = data.recent_envs[env_index].upgrade() {
                if env.uid == uid && env.su == su && context_eq(&env.context, context) {
                    if env_index > 0 {
                        let env_weak = data.recent_envs.remove(env_index).expect("index in range");
                        data.recent_envs.push_front(env_weak);
                    }
                    return Some(Environment(env));
                }
            }
        }

        if data.weak_envs.len() <= data.recent_envs.len() {
            return None;
        }

        // Check only the oldest environments, as they were probably created
        // by the original transaction, and we don't want to scan too many.
        for env_index in 0..data.weak_envs.len() {
            if let Some(env) = data.weak_envs[env_index].upgrade() {
                if env.uid == uid && env.su == su && context_eq(&env.context, context) {
                    let weak = Arc::downgrade(&env);
                    data.recent_envs.push_front(weak);
                    if data.recent_envs.len() > ENVS_SIZE * 2 {
                        compactify_envs_locked(&mut data);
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
        let mut data = self.lock();
        let weak = env.downgrade();
        data.recent_envs.push_front(weak.clone());
        data.weak_envs.push(weak);
        // the default transaction's environment is the first one with a
        // valid uid
        if data.default_env.is_none() && env.uid() != 0 {
            data.default_env = Some(env.downgrade());
        }
        // avoid filling the system with environments
        if data.recent_envs.len() > ENVS_SIZE * 2 {
            compactify_envs_locked(&mut data);
        }
    }

    /// `transaction.compactify_envs()` (environments.py:712): deallocate
    /// environments to which nobody has a reference. Python also runs a
    /// generational GC pass between the size thresholds; Rust frees at
    /// drop time, so only the list compaction remains.
    pub fn compactify_envs(&self) {
        let mut data = self.lock();
        compactify_envs_locked(&mut data);
    }

    /// `transaction.flush()`: flush pending computations and updates in the
    /// transaction (environments.py:743).
    pub async fn flush(&self) -> OdooResult<()> {
        self.0.flush_tx().await
    }

    /// `transaction._check_signaling(cr)` — the synchronous part
    /// (environments.py:754, up to the readiness check): copy the registry
    /// caches into the transaction's ormcache layers. Called by
    /// [`Environment::new`], which is synchronous per the contract.
    pub fn prime_registry_caches(&self) {
        self.0.prime_registry_caches()
    }

    /// `transaction._check_signaling(cr)` (environments.py:754): check the
    /// sequences in the database and invalidate accordingly — the async
    /// (database) part; see [`Transaction::prime_registry_caches`].
    pub async fn check_signaling(&self, cr: &Cursor) -> OdooResult<()> {
        self.0.check_signaling(cr).await
    }

    /// `transaction.will_change_registry()`: invalidate the current registry.
    /// Note: registry changes are not thread-safe (environments.py:808).
    pub fn will_change_registry(&self) {
        self.lock().registry_invalidated += 1;
    }

    /// `transaction._registry_invalidated`.
    pub fn registry_invalidated(&self) -> u64 {
        self.lock().registry_invalidated
    }

    /// `transaction._reset_registry_change()` (environments.py:815): when the
    /// registry was invalidated, re-setup models.
    pub async fn reset_registry_change(&self) -> OdooResult<()> {
        self.0.reset_registry_change().await
    }

    /// `transaction.invalidate_ormcache(cache_name='default')` (environments.py:835):
    /// clear the caches associated to methods decorated with `api.ormcache`
    /// if the cache is in the ``cache_name`` subset.
    pub fn invalidate_ormcache(&self, cache_name: &str) {
        self.0.invalidate_ormcache(cache_name)
    }

    /// `transaction.clear_access_cache(model_name='')` — deprecated in Python
    /// ("renamed to invalidate_access_cache").
    #[allow(dead_code)]
    pub fn clear_access_cache(&self, model_name: &str) {
        self.invalidate_access_cache(model_name);
    }

    /// `transaction.invalidate_access_cache(model_name='')`: clear the access
    /// cache for record rule checks (environments.py:857).
    pub fn invalidate_access_cache(&self, model_name: &str) {
        self.0.invalidate_access_cache(model_name)
    }

    /// `transaction.invalidate_field_data()`: invalidate the cache of all the
    /// fields (environments.py:867). Unsafe by default: invalidating a dirty
    /// field drops the value to be written in database.
    pub fn invalidate_field_data(&self) {
        self.0.invalidate_field_data()
    }

    /// `transaction.clear()`: clear the caches and pending computations,
    /// access and updates in the transaction and linked environments
    /// (environments.py:880).
    pub fn clear(&self) -> OdooResult<()> {
        self.0.clear_tx()
    }

    /// `transaction.reset()` (environments.py:900): reset the transaction,
    /// performed automatically after a commit or rollback; reassigns the
    /// registry on all its environments.
    pub async fn reset(&self) -> OdooResult<()> {
        self.0.reset_tx().await
    }

    /// `with transaction.committing():` (environments.py:936): context for
    /// committing the connection — the ``body`` does the actual
    /// `cr.commit()`; the transaction signals the cache changes before and
    /// propagates the ormcache layers into the registry after.
    pub async fn committing<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce(Cursor) -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        self.0.committing_tx(body).await
    }

    /// `with transaction.rollbacking():` (environments.py:1009): context for
    /// rollbacking the connection — the ``body`` does the actual
    /// `cr.rollback()`, then the transaction state is restored.
    pub async fn rollbacking<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce(Cursor) -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        self.0.rollbacking_tx(body).await
    }

    /// `with cr.savepoint():` on the transaction (contract §7): the body runs
    /// inside a database savepoint; the transaction state is saved before and
    /// merged after, or restored on error. The cursor drives the hooks
    /// (`save_state` / `merge_state` / `restore_state`).
    pub async fn savepoint<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce(Cursor) -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        let env = self.default_env().or_else(|| self.envs().into_iter().next());
        let Some(env) = env else {
            return Err(OdooError::internal("no cursor found for the savepoint"));
        };
        env.cr().in_savepoint(|cr| body(cr)).await
    }

    /// `transaction.save_state()`: save the current state of the transaction
    /// for future restore (environments.py:1024).
    pub async fn save_state(&self) -> OdooResult<()> {
        self.0.save_state_tx().await
    }

    /// `transaction.merge_state()`: merge current state into the last saved
    /// state (environments.py:1039).
    pub fn merge_state(&self) -> OdooResult<()> {
        self.0.merge_state_tx()
    }

    /// `transaction.restore_state()`: restore the previously saved state of
    /// the transaction after rollback execution (environments.py:1052).
    pub async fn restore_state(&self) -> OdooResult<()> {
        self.0.restore_state_tx().await
    }

    /// `transaction._free_resources()` (environments.py:1017): free resources
    /// used by the transaction.
    pub fn free_resources(&self) {
        self.0.free_resources_tx()
    }

    /// `transaction.invalidate_ormcache` on the inner value, for the ormcache
    /// machinery (`crate::cache`).
    #[allow(dead_code)]
    pub(crate) fn invalidate_ormcache_inner(&self, cache_name: &str) {
        self.0.invalidate_ormcache(cache_name)
    }
}

/// The live transactions, so that [`Transaction::current`] can find the
/// transaction installed on a cursor (Python: `cr.transaction`). Pruned of
/// dead entries on each insertion.
static TRANSACTIONS: Lazy<Mutex<Vec<Weak<TransactionInner>>>> = Lazy::new(|| Mutex::new(Vec::new()));

/// Python compares two context dicts by content, ignoring the insertion
/// order; `IndexMap` equality is order-sensitive, so compare key by key.
fn context_eq(a: &Object, b: &Object) -> bool {
    a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|other| v.py_eq(other)))
}

/// The `compactify_envs` body, shared by the locked methods.
fn compactify_envs_locked(data: &mut TransactionData) {
    while data.recent_envs.len() > ENVS_SIZE {
        data.recent_envs.pop_back();
    }
    if data.weak_envs.len() <= ENVS_SIZE {
        return;
    }
    let kept: Vec<_> = data.weak_envs.iter().filter(|weak| weak.upgrade().is_some()).cloned().collect();
    if kept.len() > ENVS_SIZE * 10 {
        log::debug!("Creating too many environments: {}", kept.len());
    }
    data.weak_envs = kept;
}

/// The `flush` / `save_state` / `restore_state` / `merge_state` hooks the
/// cursor calls around commits, rollbacks and savepoints
/// (`odoo::sql_db::CursorHooks`): the transaction drives them, exactly like
/// Python's `Cursor` calls back into the transaction. The hooks are
/// [`TransactionInner`] itself, whose `Arc` the cursor stores, which keeps
/// the identity [`Transaction::current`] matches. Errors are logged (the
/// hook signatures return `()`).
impl CursorHooks for TransactionInner {
    fn flush(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if let Err(err) = self.flush_tx().await {
                log::error!("Transaction.flush failed: {err}");
            }
        })
    }

    fn save_state(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if let Err(err) = self.save_state_tx().await {
                log::error!("Transaction.save_state failed: {err}");
            }
        })
    }

    fn restore_state(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if let Err(err) = self.restore_state_tx().await {
                log::error!("Transaction.restore_state failed: {err}");
            }
        })
    }

    fn merge_state(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if let Err(err) = self.merge_state_tx() {
                log::error!("Transaction.merge_state failed: {err}");
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::cache::Starred;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::identifiers::Id;
    use crate::model_class::{ModelClass, ModelMeta};

    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.models.insert("res.partner".into(), Arc::new(class));
        Arc::new(registry)
    }

    #[test]
    fn test_transaction_lookup_and_add_env() {
        let registry = test_registry();
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        // environments bound to that transaction (Python: they all share the
        // cursor's transaction)
        let env1 = Environment::from_parts(
            Cursor::detached("test_db"),
            2,
            vals! {"lang": "en_US"},
            false,
            Arc::clone(&registry),
            transaction.clone(),
        );
        let env2 = Environment::from_parts(
            Cursor::detached("test_db"),
            2,
            vals! {"lang": "fr_FR"},
            false,
            Arc::clone(&registry),
            transaction.clone(),
        );
        let env3 = Environment::from_parts(
            Cursor::detached("test_db"),
            3,
            Object::new(),
            true,
            Arc::clone(&registry),
            transaction.clone(),
        );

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
    }

    #[test]
    fn test_environment_new_reuses_transaction() {
        // check the weak-environment bookkeeping around compactify
        let registry = test_registry();
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        let env = Environment::from_parts(
            Cursor::detached("test_db"),
            2,
            Object::new(),
            false,
            Arc::clone(&registry),
            transaction.clone(),
        );
        assert_eq!(transaction.envs().len(), 1);
        // compactify keeps envs somebody references
        transaction.compactify_envs();
        assert_eq!(transaction.envs().len(), 1);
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
        let access_key = crate::environments::AccessContext::of(&v!((2,)));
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
        let field_key = crate::fields::field_key("res.partner", "name");
        transaction
            .lock()
            .field_data
            .insert(field_key.clone(), crate::environments::FieldCache::empty(false));
        transaction.invalidate_field_data();
        assert!(transaction.lock().field_data.is_empty());
        // invalidate_ormcache rebuilds the layers of the cache subset
        transaction.prime_registry_caches();
        transaction.invalidate_ormcache("default");
        for name in _CACHES_BY_KEY["default"].iter() {
            assert!(transaction.lock().ormcaches.contains_key(*name));
        }
    }

    #[tokio::test]
    async fn test_savepoint_state_stack() {
        // the savepoint state stack, without a database: save / merge /
        // restore drive the ormcache layers like Python
        let registry = test_registry();
        // a seeded registry cache, as `setup_signaling` would create
        registry.registry_caches().insert(
            "default".to_string(),
            (0, Arc::new(CacheData::new(8192))),
        );
        let transaction = Transaction::for_registry(Arc::clone(&registry));
        let env = Environment::detached(Arc::clone(&registry));
        let _ = env;

        // prime one ormcache layer and put a value in it
        transaction.prime_registry_caches();
        let layer = transaction.lock().ormcaches.get("default").cloned().expect("default layer");
        layer.lock().unwrap().set(CacheKey::of(&v!("k")), v!("v1"));
        assert_eq!(layer.lock().unwrap().get(&CacheKey::of(&v!("k"))), Some(v!("v1")));

        // save_state pushes a new layer reading through the saved one
        transaction.save_state().await.unwrap();
        let layer2 = transaction.lock().ormcaches.get("default").cloned().unwrap();
        assert!(!Arc::ptr_eq(&layer, &layer2));
        // reads go through the saved layer
        assert_eq!(layer2.lock().unwrap().get(&CacheKey::of(&v!("k"))), Some(v!("v1")));
        // a write in the new layer is not visible in the saved one
        layer2.lock().unwrap().set(CacheKey::of(&v!("k")), v!("v2"));
        assert_eq!(layer.lock().unwrap().get(&CacheKey::of(&v!("k"))), Some(v!("v1")));

        // merge_state pushes the new data into the saved layer
        transaction.merge_state().unwrap();
        let merged = transaction.lock().ormcaches.get("default").cloned().unwrap();
        assert!(Arc::ptr_eq(&merged, &layer));
        assert_eq!(layer.lock().unwrap().get(&CacheKey::of(&v!("k"))), Some(v!("v2")));

        // restore_state with a saved state wraps the saved layer again; since
        // `_wrote__` is false, restore first pushes the inner layer's data
        // (v3) into the saved parent — the visible value is v3. The saved
        // state stays on the stack (restore peeks, it does not pop).
        transaction.save_state().await.unwrap();
        layer.lock().unwrap().set(CacheKey::of(&v!("k")), v!("v3"));
        transaction.restore_state().await.unwrap();
        let current = transaction.lock().ormcaches.get("default").cloned().unwrap();
        assert_eq!(
            current.lock().unwrap().get(&CacheKey::of(&v!("k"))),
            Some(v!("v3"))
        );

        // merge_state merges (and pops) the remaining saved state; without a
        // saved state it is an error
        transaction.merge_state().unwrap();
        assert!(transaction.merge_state().is_err());
        // free_resources clears everything
        transaction.free_resources();
        assert!(transaction.lock().ormcaches.is_empty());
        assert!(transaction.default_env().is_none());
    }

    #[test]
    fn test_starred_display() {
        assert_eq!(format!("{}", Starred(v!(5))), "5*");
    }

    /// `transaction.default_env = env` (service/model.py:100) forces the
    /// default environment, which `add_env` otherwise keeps as the first
    /// environment with a uid.
    #[test]
    fn test_set_default_env() {
        let registry = Arc::new(crate::registry::Registry::init("tx_default_env_db", Vec::new()));
        let cr = odoo::sql_db::Cursor::detached(registry.db_name.clone());
        let first = Environment::new(cr.clone(), 2, Object::new(), false, Arc::clone(&registry)).unwrap();
        let transaction = first.transaction().clone();
        assert_eq!(transaction.default_env().map(|env| env.uid()), Some(2));
        let forced = Environment::new(cr, 3, Object::new(), false, registry).unwrap();
        assert_eq!(transaction.default_env().map(|env| env.uid()), Some(2));
        transaction.set_default_env(&forced);
        assert_eq!(transaction.default_env().map(|env| env.uid()), Some(3));
        transaction.free_resources();
    }
}
