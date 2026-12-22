//! Port of `odoo/orm/environments.py` (unit: orm-core).
//!
//! The `Environment` stores the contextual data the ORM works with: the
//! cursor, the user id, the context, the superuser flag, the transaction
//! (cache, recomputations, signaling) and the registry. A `Transaction` holds
//! the ORM data structures shared by all the environments of one cursor
//! transaction; its state is stacked by savepoints.
//!
//! Layout of the port:
//! - this file: `Environment`, `Transaction` / `TransactionInner` /
//!   `TransactionData` / `TransactionState`, the constructors and the
//!   environment-level methods;
//! - [`cache`] (environments/cache.rs): `Cache`, `CacheLayer`, `CacheKey`,
//!   `CacheData`, the per-field cache layout (`FieldCache`) and `Starred`
//!   (environments.py:1099-1407);
//! - [`transaction`] (environments/transaction.rs): the `Transaction`
//!   methods — signaling, savepoint state, committing/rollbacking
//!   (environments.py:581-1090) — and the `odoo::sql_db::CursorHooks` impl
//!   that installs the transaction on the cursor;
//! - [`http`] (environments/http.rs): the request-facing stand-ins of
//!   `odoo/http/requestlib.py` (docs/HTTP_DESIGN.md §2), `todo!()` until
//!   odoo-http exists.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, RwLock, Weak};

use chrono_tz::Tz;
use odoo::prelude::*;
use odoo::sql_db::Cursor;

use odoo_tools::misc::clean_context;
use odoo_tools::misc::OrderedSet;
use odoo_tools::misc::StackMap;
use odoo_tools::sql::CursorSqlExt;

use crate::fields::{FieldDef, FieldKey};
use crate::identifiers::Id;
use crate::method::Ret;
use crate::records::Records;
use crate::registry::Registry;
use crate::utils::SUPERUSER_ID;

#[path = "environments/cache.rs"]
pub mod cache;
#[path = "environments/http.rs"]
pub mod http;
#[path = "environments/transaction.rs"]
pub mod transaction;

pub use cache::{Cache, CacheData, CacheKey, CacheLayer, CacheParent, FieldCache, InvalidateSpec, Starred};

/// The maximum number of iterations of the recomputation/flushing fixpoints
/// (`environments.py:41`).
pub const MAX_FIXPOINT_ITERATIONS: usize = 10;

/// Used as a reference size in a transaction's environments
/// (`environments.py:42`).
pub const ENVS_SIZE: usize = 20;

/// The key of the access cache: the canonical form of
/// `(uid, *ir.access._get_access_context())` (Python: a hashable tuple; the
/// port canonicalizes it as the JSON of the tuple, like [`CacheKey`]).
pub type AccessContext = CacheKey;

/// The data of a `Transaction` (`Transaction.__init__`, environments.py:608),
/// guarded by the mutex of [`TransactionInner`]. The public fields are the
/// parts the other units work on.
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
    /// The current ormcache data for the transaction (`ormcaches__`). The
    /// layers are shared (`Arc<Mutex<..>>`): Python aliases them across the
    /// savepoint stack (see `CacheParent`).
    pub ormcaches: HashMap<String, Arc<Mutex<CacheLayer>>>,
    /// Transaction state manipulated by savepoints (`_state_stack__`).
    pub state_stack: Vec<TransactionState>,
    /// Whether updates were done in this transaction (`_wrote__`).
    pub wrote: bool,
    /// Cache data: `{field: cache}` (`field_data`, a defaultdict of per-field
    /// mappings in Python; see [`FieldCache`] for the layout).
    pub field_data: HashMap<FieldKey, FieldCache>,
    /// `{field: ids}` — fields and ids changed in the cache but not yet
    /// written in the database (`field_dirty`).
    pub field_dirty: HashMap<FieldKey, OrderedSet<Id>>,
    /// `{field: {record_id: ids}}` — record ids to be added to the values of
    /// x2many fields if they are not in cache yet (`field_data_patches`).
    pub field_data_patches: HashMap<FieldKey, HashMap<Id, Vec<Id>>>,
    /// Fields to protect `{field: ids}` (`protected`).
    pub protected: StackMap<FieldKey, OrderedSet<Id>>,
    /// Pending computations `{field: ids}` (`tocompute`).
    pub tocompute: HashMap<FieldKey, OrderedSet<Id>>,
    /// Permission cache for record access by user:
    /// `{access_context: {model_name: {record_id: bool}}}` (`access_read`).
    pub access_read: HashMap<AccessContext, HashMap<String, HashMap<Id, bool>>>,
}

/// The shared inner value of a [`Transaction`]: the registry it works on and
/// the guarded transaction data. This is the type the cursor stores as its
/// hooks ([`Transaction::as_hooks`]), and its identity is the transaction's.
pub struct TransactionInner {
    /// The registry the transaction works with (`self.registry`). Behind a
    /// lock because `_check_signaling` / `reset` may rebind the transaction to
    /// a new registry.
    pub registry: RwLock<Arc<Registry>>,
        /// The mutable ORM structures of the transaction.
    pub data: Mutex<TransactionData>,
}

/// An object holding ORM data structures for a transaction (`Transaction`,
/// environments.py:581). Cheap to clone; identity is the `Arc`.
#[derive(Clone)]
pub struct Transaction(Arc<TransactionInner>);

/// The state of the transaction that can be stacked for savepoint operations
/// (`TransactionState`, a NamedTuple in Python).
pub struct TransactionState {
    /// The default environment at the time of the save.
    pub default_env: Option<Weak<EnvironmentInner>>,
    /// The ormcache layers at the time of the save (`ormcaches__`), shared
    /// with the current layers that read through them.
    pub ormcaches: HashMap<String, Arc<Mutex<CacheLayer>>>,
    /// The registry invalidation counter (`registry_invalidated`).
    pub registry_invalidated: u64,
    /// The registry sequence at the time of the save (`registry_sequence`).
    pub registry_sequence: i64,
}

/// The data of an `Environment` (`Environment` of environments.py:45). All
/// the attributes are read-only once initialized (Python `__setattr__`
/// raises); the port keeps them private behind an `Arc`, with accessors.
pub struct EnvironmentInner {
    /// The current database cursor (`cr`).
    pub(crate) cr: Cursor,
    /// The current user id (`uid`).
    pub(crate) uid: i64,
    /// The current context (`context`, a frozendict in Python).
    pub(crate) context: Object,
    /// Whether in superuser mode (`su`).
    pub(crate) su: bool,
    /// The transaction this environment belongs to (`transaction`).
    pub(crate) transaction: Transaction,
    /// The cache object of the transaction (the `cache` cached property).
    pub(crate) cache: Cache,
    /// The registry (the `registry` cached property).
    pub(crate) registry: Arc<Registry>,
    /// `_field_access_memo`: the fields whose access was already checked on
    /// this environment (`model.has_field_access` memo).
    pub(crate) field_access_memo: Mutex<indexmap::IndexSet<FieldKey>>,
}

/// The environment of a recordset (contract §7). Cheap to clone; identity is
/// the `Arc` (Python compares environments by identity).
#[derive(Clone)]
pub struct Environment(pub(crate) Arc<EnvironmentInner>);

/// Python's `uid=None` (`Environment(cr, None, {})`, service/common.py:23):
/// the port's uid is an `i64`, and `0` is its falsy "no user" value —
/// `Transaction::add_env` makes the first environment with a uid the default
/// one, like Python's `if self.default_env is None and env.uid`.
pub const NO_USER_ID: i64 = 0;

impl Environment {
    /// `Environment(cr, None, context)` (environments.py:64): the environment
    /// before the user is known (`service/common.py` `exp_authenticate`).
    pub fn without_user(cr: Cursor, context: Object, registry: Arc<Registry>) -> OdooResult<Environment> {
        Environment::new(cr, NO_USER_ID, context, false, registry)
    }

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
        // Python runs the full `transaction._check_signaling(cr)` here; the
        // database part needs an async context, so the port only copies the
        // registry caches into the transaction's ormcache layers. The async
        // `Transaction::check_signaling(cr)` must be awaited by the caller at
        // the start of a request (see the status file, Deviations).
        transaction.prime_registry_caches();
        if let Some(env) = transaction.lookup_env(uid, su, &context) {
            return Ok(env);
        }
        Ok(Environment::from_parts(cr, uid, context, su, Arc::clone(&registry), transaction))
    }

    /// An environment on a cursor without a connection
    /// (`odoo::sql_db::Cursor::detached`), for the ORM code paths that only
    /// work on the cache (new records, onchange) and for the unit tests of
    /// the port.
    pub fn detached(registry: Arc<Registry>) -> Environment {
        let db_name = registry.db_name.clone();
        Environment::new(Cursor::detached(db_name), SUPERUSER_ID, Object::new(), true, registry)
            .expect("detached environment")
    }

    /// [`Environment::detached`] with an explicit uid and superuser mode (a
    /// uid of `SUPERUSER_ID` forces su, as in Python).
    pub fn detached_as(registry: Arc<Registry>, uid: i64, su: bool) -> Environment {
        let db_name = registry.db_name.clone();
        Environment::new(Cursor::detached(db_name), uid, Object::new(), su, registry).expect("detached environment")
    }

    /// [`Environment::detached`] on an open connection-less cursor
    /// (`odoo::sql_db::Cursor::null`): every statement succeeds and selects
    /// nothing, for the test fixtures whose code paths go through savepoints,
    /// flushes and commits.
    pub fn null_cursor(registry: Arc<Registry>) -> Environment {
        let db_name = registry.db_name.clone();
        Environment::new(Cursor::null(db_name), SUPERUSER_ID, Object::new(), true, registry)
            .expect("null-cursor environment")
    }

    /// Build the environment from its parts and register it on the
    /// transaction (Python: `object.__new__` + `transaction.add_env(self)`).
    pub(crate) fn from_parts(
        cr: Cursor,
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
            field_access_memo: Mutex::new(indexmap::IndexSet::new()),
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
    /// belongs to the HTTP layer.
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
                    // Python: `clean_context(self.context)` — drops the
                    // `default_*` keys (odoo/tools/misc.py).
                    clean_context(&inner.context)
                } else {
                    inner.context.clone()
                }
            }
        };
        if let Some(env) = inner.transaction.lookup_env(uid, su, &context) {
            return Ok(env);
        }
        Ok(Environment::from_parts(
            inner.cr.clone(),
            uid,
            context,
            su,
            Arc::clone(&inner.registry),
            inner.transaction.clone(),
        ))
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

    /// `env.cr`: the current database cursor.
    pub fn cr(&self) -> &Cursor {
        &self.0.cr
    }

    /// The cursor as an `Option` (always `Some` in this port — a detached
    /// environment carries a connection-less cursor; kept for the callers of
    /// the step-1 API).
    pub fn cr_opt(&self) -> Option<&Cursor> {
        Some(&self.0.cr)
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
    pub async fn is_admin(&self) -> OdooResult<bool> {
        if self.su() {
            return Ok(true);
        }
        // Python: `self.user._is_admin()`
        match self.user().call("_is_admin", &[], &Object::new()).await? {
            Ret::Value(value) => Ok(value.to_bool()),
            _ => Err(OdooError::internal("_is_admin did not return a value")),
        }
    }

    /// `env.is_system()`: whether the current user has group "Settings", or is
    /// in superuser mode.
    pub async fn is_system(&self) -> OdooResult<bool> {
        if self.su() {
            return Ok(true);
        }
        // Python: `self.user._is_system()`
        match self.user().call("_is_system", &[], &Object::new()).await? {
            Ret::Value(value) => Ok(value.to_bool()),
            _ => Err(OdooError::internal("_is_system did not return a value")),
        }
    }

    /// `env.user`: the current user (as an instance), sudoed.
    pub fn user(&self) -> Records {
        let sudo_env = self.derived(None, None, Some(true)).expect("derived environment");
        sudo_env.model("res.users").browse(vec![self.0.uid])
    }

    /// `env.company`: the current company; falls back on the current user's
    /// main company when `allowed_company_ids` is not in the context
    /// (environments.py:238).
    pub async fn company(&self) -> OdooResult<Records> {
        let company_ids = self
            .context()
            .get("allowed_company_ids")
            .and_then(Value::to_ids)
            .unwrap_or_default();
        if !company_ids.is_empty() {
            if !self.su() {
                let user_company_ids = self.user_company_ids().await?;
                if company_ids.iter().any(|id| !user_company_ids.contains(id)) {
                    return Err(OdooError::access("Access to unauthorized or invalid companies."));
                }
            }
            return Ok(self.model("res.company").browse(vec![company_ids[0]]));
        }
        // Python: `self.user.company_id.with_env(self)`
        let company = self.user().recs("company_id").await?;
        Ok(company.with_env(self.clone()))
    }

    /// `env.companies`: a recordset of the enabled companies of the user
    /// (environments.py:268).
    pub async fn companies(&self) -> OdooResult<Records> {
        let company_ids = self
            .context()
            .get("allowed_company_ids")
            .and_then(Value::to_ids)
            .unwrap_or_default();
        let user_company_ids = self.user_company_ids().await?;
        if !company_ids.is_empty() {
            if !self.su() && company_ids.iter().any(|id| !user_company_ids.contains(id)) {
                return Err(OdooError::access("Access to unauthorized or invalid companies."));
            }
            return Ok(self.model("res.company").browse(company_ids));
        }
        // By setting the default companies to all user companies instead of
        // the main one we save a lot of potential trouble in all "out of
        // context" calls (see the Python comment).
        Ok(self.model("res.company").browse(user_company_ids))
    }

    /// `self.user._get_company_ids()`.
    async fn user_company_ids(&self) -> OdooResult<Vec<i64>> {
        match self.user().call("_get_company_ids", &[], &Object::new()).await? {
            Ret::Value(value) => {
                value.to_ids().ok_or_else(|| OdooError::internal("_get_company_ids did not return a list of ids"))
            }
            _ => Err(OdooError::internal("_get_company_ids did not return a value")),
        }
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

    /// `env.tz`: the current timezone info, defaults to UTC
    /// (environments.py:317).
    ///
    /// Only the context's `tz` is consulted; Python also falls back on
    /// `self.user.tz`, which is a field read (async in the port) — see
    /// [`Environment::tz_of_record`] for that half.
    pub fn tz(&self) -> Tz {
        if let Some(timezone) = self.context().get("tz").and_then(Value::as_str) {
            match timezone.parse::<Tz>() {
                Ok(tz) => return tz,
                Err(_) => log::debug!("Invalid timezone {timezone:?}"),
            }
        }
        // Python returns UTC (`datetime.UTC`) when no valid timezone is set;
        // the `user.tz` fallback belongs to [`Environment::tz_of_record`].
        chrono_tz::UTC
    }

    /// The `user.tz` half of `env.tz` (environments.py:319): the timezone of
    /// the current user, read through the ORM (async, like every field read
    /// in the port).
    pub async fn tz_of_record(&self) -> Tz {
        if let Ok(value) = self.user().get("tz").await {
            if let Some(timezone) = value.as_str() {
                match timezone.parse::<Tz>() {
                    Ok(tz) => return tz,
                    Err(_) => log::debug!("Invalid timezone {timezone:?}"),
                }
            }
        }
        chrono_tz::UTC
    }

    /// `env.lang`: the current language code, validated against `res.lang`
    /// (environments.py:328).
    pub async fn lang(&self) -> OdooResult<Option<String>> {
        let lang = self.context().get("lang").and_then(Value::as_str).map(str::to_string);
        match &lang {
            Some(lang) if lang != "en_US" => {
                // Python: `not self['res.lang']._lang_get(lang)` -> UserError
                let valid = match self.model("res.lang").call("_lang_get", &[Value::from(lang.as_str())], &Object::new()).await? {
                    Ret::Value(value) => value.is_truthy(),
                    Ret::Records(recs) => !recs.is_empty(),
                    Ret::None => false,
                };
                if !valid {
                    // cannot translate here because we do not have a valid language
                    return Err(OdooError::user(format!("Invalid language code: {lang}")));
                }
            }
            _ => {}
        }
        Ok(lang)
    }

    /// `env._lang`: the technical language code of the current context for
    /// **model_terms** translated fields (environments.py:336).
    pub async fn technical_lang(&self) -> OdooResult<String> {
        let context = self.context();
        let mut lang = self.lang().await?.unwrap_or_else(|| "en_US".to_string());
        if context.contains_key("edit_translations") || context.contains_key("check_translations") {
            lang = format!("_{lang}");
        }
        Ok(lang)
    }

    /// `env._(source, *args, **kwargs)`: translate the term using the current
    /// environment's language (environments.py:346).
    ///
    /// The translation machinery (`odoo/tools/translate.py`) belongs to the
    /// odoo-modules crate; until it lands this is a `todo!()`.
    pub async fn translate(&self, source: &str) -> OdooResult<String> {
        let _ = self.lang().await?;
        let _ = source;
        todo!("TODO(port): environments.py:346 needs odoo.tools.translate::get_translation (unit odoo-modules)")
    }

    /// `env.ref(xml_id, raise_if_not_found)` — the Python method is named
    /// `ref`, a Rust keyword; the port appends an underscore
    /// (environments.py:160).
    pub async fn ref_(&self, xml_id: &str, raise_if_not_found: bool) -> OdooResult<Option<Records>> {
        let mut kwargs = Object::new();
        kwargs.insert("raise_if_not_found".into(), Value::from(raise_if_not_found));
        let result = self
            .model("ir.model.data")
            .call("_xmlid_to_res_model_res_id", &[Value::from(xml_id)], &kwargs)
            .await?;
        let (res_model, res_id) = match result {
            Ret::Value(value) => {
                let parts = value
                    .as_slice()
                    .ok_or_else(|| OdooError::internal("_xmlid_to_res_model_res_id did not return a pair"))?;
                let res_model = parts.first().and_then(Value::as_str).unwrap_or("").to_string();
                let res_id = parts.get(1).and_then(Value::as_i64).unwrap_or(0);
                (res_model, res_id)
            }
            _ => return Err(OdooError::internal("_xmlid_to_res_model_res_id did not return a pair")),
        };
        if !res_model.is_empty() && res_id != 0 {
            let record = self.model(&res_model).browse(vec![res_id]);
            // Python: `record.exists()` — the ORM implements it (orm-search);
            // calling by name keeps the same behaviour.
            match record.call("exists", &[], &Object::new()).await? {
                Ret::Records(record) if !record.is_empty() => return Ok(Some(record)),
                Ret::Records(_) => {
                    if raise_if_not_found {
                        return Err(OdooError::internal(format!(
                            "No record found for unique ID {xml_id}. It may have been deleted."
                        )));
                    }
                    return Ok(None);
                }
                _ => return Err(OdooError::internal("exists did not return a recordset")),
            }
        }
        Ok(None)
    }

    //
    // Caches and recomputation management
    //

    /// `env.clear()` — deprecated in Python ("use transaction.clear or
    /// transaction.reset"). `reset_cached_properties` is dropped in the port
    /// (odoo-tools/func.rs), so this is the transaction clear.
    pub fn clear(&self) -> OdooResult<()> {
        self.transaction().clear()
    }

    /// `env.invalidate_all(flush=True)`: invalidate the cache of all records.
    pub async fn invalidate_all(&self, flush: bool) -> OdooResult<()> {
        if flush {
            self.flush_all().await?;
        }
        self.transaction().invalidate_field_data();
        Ok(())
    }

    /// `env._recompute_all()`: process all pending computations
    /// (environments.py:400).
    pub async fn recompute_all(&self) -> OdooResult<()> {
        for _ in 0..MAX_FIXPOINT_ITERATIONS {
            // fields to compute on real records (new records are not recomputed)
            let fields_to_recompute: Vec<FieldKey> = {
                let data = self.transaction().lock();
                data.tocompute
                    .iter()
                    .filter(|(_, ids)| !ids.is_empty())
                    .map(|(field, _)| field.clone())
                    .collect()
            };
            if fields_to_recompute.is_empty() {
                return Ok(());
            }
            for field in fields_to_recompute {
                // Python: `self[field.model_name]._recompute_field(field)` —
                // the port passes the field by name (see the status file,
                // coordination with unit orm-records).
                self.model(&field.0).call("_recompute_field", &[Value::from(field.1.as_str())], &Object::new()).await?;
            }
        }
        log::warn!("Too many iterations for recomputing fields!");
        Ok(())
    }

    /// `env.flush_all()`: flush all pending computations and updates to the
    /// database (environments.py:412).
    pub async fn flush_all(&self) -> OdooResult<()> {
        for _ in 0..MAX_FIXPOINT_ITERATIONS {
            self.recompute_all().await?;
            let model_names: Vec<String> = {
                let data = self.transaction().lock();
                use indexmap::IndexMap;
                let mut names = IndexMap::new();
                for field in data.field_dirty.keys() {
                    names.insert(field.0.clone(), ());
                }
                names.into_keys().collect()
            };
            if model_names.is_empty() {
                return Ok(());
            }
            for model_name in model_names {
                self.model(&model_name).call("flush_model", &[], &Object::new()).await?;
            }
        }
        log::warn!("Too many iterations for flushing fields!");
        Ok(())
    }

    /// `env._protected`: a snapshot of the protected map of the transaction
    /// (a cached property in Python). The live map is behind the transaction
    /// mutex; use [`Environment::is_protected`]/[`Environment::protected`] or
    /// `transaction().lock().protected` for it.
    pub fn protected_map_snapshot(&self) -> StackMap<FieldKey, OrderedSet<Id>> {
        self.transaction().lock().protected.clone()
    }

    /// `env.is_protected(field, record)`: whether `record` is protected
    /// against invalidation or recomputation for `field`
    /// (environments.py:424).
    pub fn is_protected(&self, field: &FieldKey, record: &Records) -> OdooResult<bool> {
        let id = record.id()?;
        let data = self.transaction().lock();
        Ok(data
            .protected
            .get(field)
            .is_some_and(|ids| ids.contains(&id)))
    }

    /// `env.protected(field)`: the recordset for which ``field`` should not be
    /// invalidated or recomputed (environments.py:430).
    pub fn protected(&self, field: &FieldKey) -> OdooResult<Records> {
        let ids: Vec<Id> = {
            let data = self.transaction().lock();
            data.protected
                .get(field)
                .map(|ids| ids.iter().cloned().collect())
                .unwrap_or_default()
        };
        Ok(self.model(&field.0).browse(ids))
    }

    /// `env.protecting(what, records)`: prevent the invalidation or
    /// recomputation of fields on records while ``body`` runs
    /// (environments.py:443). The parameters are pairs `(fields, records)`.
    pub async fn protecting<F, Fut, T>(&self, what: Vec<(Vec<FieldDef>, Records)>, body: F) -> OdooResult<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        {
            let mut data = self.transaction().lock();
            data.protected.pushmap(None);
            // Python: ids_by_field = defaultdict(list); extend per field
            let mut ids_by_field: Vec<(FieldKey, Vec<Id>)> = Vec::new();
            for (fields, records) in &what {
                for field in fields {
                    let key = crate::fields::field_key(&field.model_name, &field.name);
                    let entry = ids_by_field.iter_mut().find(|(k, _)| *k == key);
                    match entry {
                        Some((_, ids)) => ids.extend(records.ids().iter().cloned()),
                        None => ids_by_field.push((key, records.ids().to_vec())),
                    }
                }
            }
            for (field, rec_ids) in ids_by_field {
                let ids = data.protected.get(&field).cloned();
                let mut ids = ids.unwrap_or_else(OrderedSet::default);
                ids.update(rec_ids);
                data.protected.set(field, ids);
            }
        }
        let result = body().await;
        // finally: popmap
        self.transaction().lock().protected.popmap();
        result
    }

    /// `env.fields_to_compute()`: a view on the fields to compute
    /// (environments.py:467).
    pub fn fields_to_compute(&self) -> Vec<FieldKey> {
        self.transaction().lock().tocompute.keys().cloned().collect()
    }

    /// `env.records_to_compute(field)`: the records to compute for ``field``
    /// (environments.py:471).
    pub fn records_to_compute(&self, field: &FieldKey) -> OdooResult<Records> {
        let ids: Vec<Id> = {
            let data = self.transaction().lock();
            data.tocompute
                .get(field)
                .map(|ids| ids.iter().cloned().collect())
                .unwrap_or_default()
        };
        Ok(self.model(&field.0).browse(ids))
    }

    /// `env.is_to_compute(field, record)`: whether ``field`` must be computed
    /// on ``record`` (environments.py:476).
    pub fn is_to_compute(&self, field: &FieldKey, record: &Records) -> OdooResult<bool> {
        let id = record.id()?;
        let data = self.transaction().lock();
        Ok(data.tocompute.get(field).is_some_and(|ids| ids.contains(&id)))
    }

    /// `env.not_to_compute(field, records)`: the subset of ``records`` for
    /// which ``field`` must not be computed (environments.py:480).
    pub fn not_to_compute(&self, field: &FieldKey, records: &Records) -> OdooResult<Records> {
        let ids: Vec<Id> = {
            let data = self.transaction().lock();
            let to_compute = data.tocompute.get(field);
            records
                .ids()
                .iter()
                .filter(|id| !to_compute.is_some_and(|ids| ids.contains(id)))
                .cloned()
                .collect()
        };
        Ok(records.browse(ids))
    }

    /// `env.add_to_compute(field, records)`: mark ``field`` to be computed on
    /// ``records`` (environments.py:485).
    pub fn add_to_compute(&self, field: &FieldKey, records: &Records) -> OdooResult<()> {
        if records.is_empty() {
            return Ok(());
        }
        let class_field = {
            let class = self.registry().get_model(&field.0)?;
            class.get_field(&field.1)?.clone()
        };
        if class_field.store != Some(true) || class_field.compute.is_none() {
            // Python: assert field.store and field.compute
            return Err(OdooError::internal(
                "Cannot add to recompute no-store or no-computed field",
            ));
        }
        let mut data = self.transaction().lock();
        data.tocompute
            .entry(field.clone())
            .or_insert_with(OrderedSet::default)
            .update(records.ids().iter().cloned());
        Ok(())
    }

    /// `env.remove_to_compute(field, records)`: mark ``field`` as computed on
    /// ``records`` (environments.py:492).
    pub fn remove_to_compute(&self, field: &FieldKey, records: &Records) -> OdooResult<()> {
        if records.is_empty() {
            return Ok(());
        }
        let mut data = self.transaction().lock();
        let mut remove = false;
        if let Some(ids) = data.tocompute.get_mut(field) {
            ids.difference_update(records.ids().iter().cloned());
            remove = ids.is_empty();
        }
        if remove {
            data.tocompute.remove(field);
        }
        Ok(())
    }

    /// `env.cache_key(field)`: the cache key of the given ``field`` — the
    /// values of the context keys the field depends on (environments.py:503).
    pub async fn cache_key(&self, field: &FieldDef) -> OdooResult<Vec<Value>> {
        let keys: Vec<String> = self
            .registry()
            .field_depends_context
            .get(&crate::fields::field_key(&field.model_name, &field.name))
            .cloned()
            .unwrap_or_default();
        let mut key = Vec::with_capacity(keys.len());
        for context_key in &keys {
            key.push(self.cache_key_component(field, context_key).await?);
        }
        Ok(key)
    }

    /// One component of [`Environment::cache_key`] (the local `get()` of
    /// environments.py:505).
    async fn cache_key_component(&self, field: &FieldDef, key: &str) -> OdooResult<Value> {
        match key {
            "company" => {
                let company = self.company().await?;
                Ok(company.id()?.to_value())
            }
            "uid" => {
                if field.compute_sudo == Some(true) {
                    Ok(Value::from(self.uid()))
                } else {
                    Ok(v!((self.uid(), self.su())))
                }
            }
            "lang" => Ok(self.context().get("lang").cloned().unwrap_or(null)),
            "active_test" => {
                let field_context = match &field.args {
                    crate::fields::FieldArgs::Many2one { context, .. }
                    | crate::fields::FieldArgs::One2many { context, .. }
                    | crate::fields::FieldArgs::Many2many { context, .. } => context.clone().unwrap_or_default(),
                    _ => Object::new(),
                };
                Ok(field_context.get("active_test").cloned().unwrap_or(v!(true)))
            }
            _ => {
                let value = self.context().get(key).cloned().unwrap_or(null);
                if matches!(value, Value::Array(_)) {
                    // Python converts lists to tuples for hashability
                    return Ok(Value::Tuple(value.as_slice().map(<[Value]>::to_vec).unwrap_or_default()));
                }
                // Python raises TypeError for unhashable values; the port
                // canonicalizes the key as JSON, which accepts anything
                // JSON-serializable and rejects the rest.
                serde_json::to_string(&value.to_json()).map_err(|_| {
                    OdooError::internal(format!(
                        "Can only create cache keys from hashable values, got non-hashable value {} at context key {:?} (dependency of field {})",
                        value.py_repr(),
                        key,
                        field.display_name(),
                    ))
                })?;
                Ok(value)
            }
        }
    }

    /// `env._field_cache_memo`: the port looks the per-field cache up in the
    /// transaction each time (see [`FieldCache`]); the Python memo has no
    /// equivalent to expose. Use [`Cache::get_field_cache`] instead.
    ///
    /// `env._field_access_memo`: the fields whose access was already checked
    /// on this environment (`model.has_field_access` memo, environments.py:536).
    pub fn is_field_access_memoized(&self, field: &FieldKey) -> bool {
        self.0.field_access_memo.lock().expect("field access memo").contains(field)
    }

    /// Add a field to [`Environment::is_field_access_memoized`].
    pub fn memoize_field_access(&self, field: FieldKey) {
        self.0.field_access_memo.lock().expect("field access memo").insert(field);
    }

    /// `env._field_dirty`: a snapshot of the map fields -> dirty ids of the
    /// transaction (environments.py:541). The live map is behind the
    /// transaction mutex (`transaction().lock().field_dirty`).
    pub fn field_dirty(&self) -> HashMap<FieldKey, OrderedSet<Id>> {
        self.transaction().lock().field_dirty.clone()
    }

    /// The snapshot form of [`Environment::field_dirty`] (the name the unit
    /// tests and the flush bookkeeping give it); both return an owned copy.
    pub fn field_dirty_snapshot(&self) -> HashMap<FieldKey, OrderedSet<Id>> {
        self.field_dirty()
    }

    /// `env._field_depends_context`: the registry's context-dependency table
    /// (environments.py:546).
    pub fn field_depends_context(&self) -> &indexmap::IndexMap<FieldKey, Vec<String>> {
        &self.registry().field_depends_context
    }

    //
    // Query execution
    //

    /// `env.execute_query(query)`: execute the given query, fetch its result
    /// and return it as a list of tuples (environments.py:550).
    ///
    /// Python flushes the fields of the query metadata
    /// (`query._sql_tuple[2]`); the port's `odoo_tools::sql::SQL` carries no
    /// flush metadata, so the caller is responsible for flushing (see the
    /// status file).
    pub async fn execute_query(&self, query: &odoo_tools::sql::SQL) -> OdooResult<Vec<Vec<Value>>> {
        self.cr().execute_sql(query).await?;
        if self.cr().description().await.is_empty() {
            Ok(Vec::new())
        } else {
            self.cr().fetchall_sql(query).await
        }
    }

    /// `env.execute_query_dict(query)`: the results as a list of dicts
    /// (environments.py:566).
    pub async fn execute_query_dict(&self, query: &odoo_tools::sql::SQL) -> OdooResult<Vec<Object>> {
        self.execute_query(query).await?;
        let description = self.cr().description().await;
        if description.is_empty() {
            return Err(OdooError::internal(
                "No cr.description, the executed query does not return a table.",
            ));
        }
        let rows = self.cr().fetchall().await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                description
                    .iter()
                    .zip(row)
                    .map(|((name, _), value)| (name.clone(), value))
                    .collect()
            })
            .collect())
    }
}

impl fmt::Debug for Environment {
    /// A debugging view: identity, uid, su, and the number of models.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Environment")
            .field("uid", &self.0.uid)
            .field("su", &self.0.su)
            .field("models", &self.0.registry.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::FieldDef;
    use crate::method::Method;
    use crate::model_class::MethodChain;

    /// `_lang_get(self, code)` stand-in: any language is valid.
    fn lang_get_ok<'a>(
        _recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut crate::method::MethodCtx,
    ) -> crate::method::BoxedMethod<'a> {
        Box::pin(async { Ok(Ret::Value(v!(true))) })
    }

    /// Install the BaseModel method chain on a model class, so `call` reaches
    /// `flush_model` and friends (Python: every registry class inherits
    /// BaseModel).
    fn install_base_methods(class: &mut crate::model_class::ModelClass) {
        let mut by_name: indexmap::IndexMap<&'static str, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            by_name.entry(method.name).or_default().push(method);
        }
        for (name, methods) in by_name {
            class
                .methods
                .insert(name.to_string(), Arc::new(MethodChain::from_methods(methods)));
        }
    }

    pub(crate) fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = crate::model_class::ModelClass::new(
            "res.partner",
            crate::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.models.insert("res.partner".into(), Arc::new(class));
        // env.user() needs res.users; env.lang() validates through res.lang
        registry
            .models
            .insert("res.users".into(), Arc::new(crate::model_class::ModelClass::new(
                "res.users",
                crate::model_class::ModelMeta::new("res.users"),
            )));
        // env.website() needs website
        registry
            .models
            .insert("website".into(), Arc::new(crate::model_class::ModelClass::new(
                "website",
                crate::model_class::ModelMeta::new("website"),
            )));
        let mut langs = crate::model_class::ModelClass::new(
            "res.lang",
            crate::model_class::ModelMeta::new("res.lang"),
        );
        langs.methods.insert(
            "_lang_get".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_lang_get", lang_get_ok)])),
        );
        registry.models.insert("res.lang".into(), Arc::new(langs));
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
        // a detached environment still has a cursor (without connection)
        assert_eq!(env.cr().dbname(), "test_db");
        assert_eq!(env.registry().db_name, "test_db");
        // Mapping semantics
        assert!(env.contains_model("res.partner"));
        assert!(!env.contains_model("sale.order"));
        assert_eq!(env.len(), 4);
        let mut names = env.model_names().collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, vec!["res.lang", "res.partner", "res.users", "website"]);
        // env[name]: an empty recordset of the model
        let partners = env.model("res.partner");
        assert_eq!(partners.model_name(), "res.partner");
        assert!(partners.is_empty());
        assert!(env.try_model("sale.order").is_err());
        // the field access memo
        let key = crate::fields::field_key("res.partner", "name");
        assert!(!env.is_field_access_memoized(&key));
        env.memoize_field_access(key.clone());
        assert!(env.is_field_access_memoized(&key));
        // _field_depends_context is the registry's table
        assert!(env.field_depends_context().is_empty());
    }

    #[tokio::test]
    async fn test_environment_context_derivation() {
        let registry = test_registry();
        // a non-superuser base, so that a su escalation exercises the
        // `clean_context` path (Python: `clean_context(self.context)` when
        // `su and not self.su`)
        let env = Environment::detached_as(Arc::clone(&registry), 2, false);
        // env.lang / technical_lang (validated through res.lang)
        assert_eq!(env.lang().await.unwrap(), None);
        let ctx_env = env.derived(None, Some(vals! {"lang": "fr_FR"}), None).unwrap();
        assert_eq!(ctx_env.lang().await.unwrap().as_deref(), Some("fr_FR"));
        assert_eq!(ctx_env.technical_lang().await.unwrap(), "fr_FR");
        let edit_env = ctx_env
            .derived(None, Some(vals! {"lang": "fr_FR", "edit_translations": true}), None)
            .unwrap();
        assert_eq!(edit_env.technical_lang().await.unwrap(), "_fr_FR");
        // derived with su escalation drops the default_* keys
        let with_defaults = ctx_env.derived(None, Some(vals! {"default_name": "x", "lang": "fr_FR"}), None).unwrap();
        let escalated = with_defaults.derived(None, None, Some(true)).unwrap();
        assert!(escalated.context().contains_key("lang"));
        assert!(!escalated.context().contains_key("default_name"));
        // user() is sudoed
        assert!(env.user().env().su());
        assert_eq!(env.user().model_name(), "res.users");
        // website: browsed from the context
        let web_env = env.derived(None, Some(vals! {"website_id": 3}), None).unwrap();
        assert_eq!(web_env.website().ids(), &[Id::Db(3)]);
        // tz: the context wins, then UTC
        assert_eq!(env.tz(), chrono_tz::UTC);
        let tz_env = env.derived(None, Some(vals! {"tz": "Europe/Paris"}), None).unwrap();
        assert_eq!(tz_env.tz().to_string(), "Europe/Paris");
    }

    #[tokio::test]
    async fn test_to_compute_bookkeeping() {
        // give res.partner a stored computed field for add_to_compute
        let mut registry_owned = Registry::init("test_db", Vec::new());
        let mut class = crate::model_class::ModelClass::new(
            "res.partner",
            crate::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".into(), FieldDef::id());
        let mut size = FieldDef::integer("size").compute("_compute_size").store(true);
        size.setup_attrs("res.partner", "size");
        class.fields.insert("size".into(), size);
        registry_owned.models.insert("res.partner".into(), Arc::new(class));
        let registry = Arc::new(registry_owned);

        let env = Environment::detached(Arc::clone(&registry));
        let recs = env.model("res.partner").browse(vec![Id::Db(1), Id::Db(2)]);
        let field = crate::fields::field_key("res.partner", "size");
        assert!(env.fields_to_compute().is_empty());
        env.add_to_compute(&field, &recs).unwrap();
        assert_eq!(env.fields_to_compute(), vec![field.clone()]);
        // is_to_compute takes a single record (Python: `record.id`)
        assert!(env.is_to_compute(&field, &recs.browse(1)).unwrap());
        assert!(env.is_to_compute(&field, &recs.browse(2)).unwrap());
        // browse the records to compute
        let to_compute = env.records_to_compute(&field).unwrap();
        assert_eq!(to_compute.ids(), recs.ids());
        // remove_to_compute shrinks; not_to_compute filters what is left
        let partial = recs.browse(vec![Id::Db(1)]);
        env.remove_to_compute(&field, &partial).unwrap();
        assert!(!env.is_to_compute(&field, &partial).unwrap());
        let rest = env.not_to_compute(&field, &recs).unwrap();
        assert_eq!(rest.ids(), vec![Id::Db(1)]);
        assert!(!env.is_to_compute(&field, &rest).unwrap());
        assert!(env.is_to_compute(&field, &recs.browse(2)).unwrap());
        env.remove_to_compute(&field, &recs).unwrap();
        assert!(env.fields_to_compute().is_empty());
        // add_to_compute refuses non-stored or non-computed fields
        let name = crate::fields::field_key("res.partner", "name");
        assert!(env.add_to_compute(&name, &recs).is_err());
        // protecting scopes the protected set
        let size_def = registry.get_model("res.partner").unwrap().get_field("size").unwrap().clone();
        let inside = env
            .protecting(vec![(vec![size_def.clone()], recs.clone())], || async {
                env.is_protected(&field, &recs.browse(1))
            })
            .await
            .unwrap();
        assert!(inside);
        assert!(!env.is_protected(&field, &recs.browse(1)).unwrap());
        // the recordset to protect
        let protected = env
            .protecting(vec![(vec![size_def], recs.clone())], || async { env.protected(&field) })
            .await
            .unwrap();
        assert_eq!(protected.ids(), recs.ids());
    }

    #[tokio::test]
    async fn test_invalidate_all_and_field_dirty_view() {
        let registry = test_registry();
        let env = Environment::detached(Arc::clone(&registry));
        // field_dirty exposes the transaction's map
        let field = crate::fields::field_key("res.partner", "name");
        env.transaction()
            .lock()
            .field_dirty
            .entry(field.clone())
            .or_insert_with(OrderedSet::default)
            .add(Id::Db(1));
        assert!(env.field_dirty().contains_key(&field));
        // invalidate_all(flush=False) keeps the dirty map (Python empties it
        // through the flush, not through the invalidation)
        env.invalidate_all(false).await.unwrap();
        assert!(env.field_dirty().contains_key(&field));
        // the transaction clear drops it
        env.transaction().clear().unwrap();
        assert!(!env.field_dirty().contains_key(&field));
    }

    /// `invalidate_all(flush=True)` empties `_field_dirty` through
    /// `flush_all` → `flush_model` → `_flush`, which needs the base method
    /// chain (installed below) and `Records::_flush` (unit orm-write).
    #[tokio::test]
    #[ignore = "TODO(port): needs unit orm-records/orm-write: Records::_flush (models.py:5870) is still todo!()"]
    async fn test_invalidate_all_flush_pops_dirty() {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = crate::model_class::ModelClass::new(
            "res.partner",
            crate::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        install_base_methods(&mut class);
        registry.models.insert("res.partner".into(), Arc::new(class));
        registry
            .models
            .insert("res.users".into(), Arc::new(crate::model_class::ModelClass::new(
                "res.users",
                crate::model_class::ModelMeta::new("res.users"),
            )));
        let registry = Arc::new(registry);

        let env = Environment::detached(Arc::clone(&registry));
        let field = crate::fields::field_key("res.partner", "name");
        env.transaction()
            .lock()
            .field_dirty
            .entry(field.clone())
            .or_insert_with(OrderedSet::default)
            .add(Id::Db(1));
        env.invalidate_all(true).await.unwrap();
        assert!(!env.field_dirty().contains_key(&field));
    }
}
