//! Port of the `Store` class of `odoo/addons/mail/tools/discuss.py`
//! (lines 167-828) and its nested `Target` class (556-570), plus the
//! `_deep_freeze` identity machinery (502-521) and the `store_enqueue`
//! mechanism (180-192, realized as the enqueue prelude of the decorated
//! methods).
//!
//! Helper to build a dict of data for sending to web client. It supports
//! merging of data from multiple sources, either through list extend or dict
//! update. The keys of data are the name of models as defined in mail JS
//! code, and the values are any format supported by store.insert() method
//! (single dict or list of dict for each model name).
//!
//! The store instance is then transformed to a dictionnary to be sent either
//! by the HTTP or the bus stack. This dictionnary also includes information
//! about the data version, which will be used by the client to distinguish
//! stale from new data.
//!
//! If `bus_channel` is passed, the store will automatically be sent through
//! the bus.
//!
//! Locking: the `Store` crosses the dynamic calls as an object token over
//! the shared `Arc<Store>` handle ([`Store::to_value`] /
//! [`Store::from_value`]); its `&self` methods run straight on the handle,
//! because the mutable instance attributes live behind
//! [`StoreShared::state`] — an inner `Mutex` locked in short sections,
//! never across an `await`. The object graph re-enters itself (`res.one(...)`
//! inside a `_store_*_fields` method formats fields again; `_add_values`
//! nests `store.add` calls), so the re-entrant paths work on the shared
//! parts ([`Arc<StoreShared>`]) and never take an outer lock that a held
//! guard would deadlock on. (`std::sync::Mutex` has no `Deref`, so the
//! token is not the `Arc<Mutex<Store>>` shape — this is the
//! implementation-chosen handle the lead left open; see the status file.)

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use odoo::prelude::*;

use odoo_orm::environments::Environment;
use odoo_orm::records::Records;

use super::fields::{
    Attr, AttrValue, BoxedFuture, FieldItem, FieldList, Fields, RecordData, Relation, StoreValue,
};
use super::shared::ids_by_model;
use super::version::StoreVersion;

/// The handle a `Store` crosses the dynamic calls with
/// (`{"__odoo_token__": n}` over the shared `Arc<Store>` — the store's
/// mutable state lives behind [`StoreShared::state`], so `&self` methods run
/// straight on the handle without an outer lock).
pub type StoreHandle = Arc<Store>;

// ---------------------------------------------------------------------------
// `_deep_freeze` (discuss.py:502): the recursive immutable identity of the
// structures the `already_done` set compares.
// ---------------------------------------------------------------------------

/// The recursive immutable identity of a Python data structure: hashable and
/// comparable. The Python function returns the frozen shapes tagged
/// `__dict__` / `__list__` / `__code__`; the port distinguishes them by
/// enum variant.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Frozen {
    Null,
    Bool(bool),
    Int(i64),
    /// The bits of the float (Python hashes floats by value).
    FloatBits(u64),
    Str(String),
    /// Python `bytes`, frozen in its byte form.
    Bytes(Vec<u8>),
    Tuple(Vec<Frozen>),
    List(Vec<Frozen>),
    /// A Python dict: an order-insensitive set of key/value pairs.
    Dict(Vec<(Frozen, Frozen)>),
    /// A callable (the Python `("__code__", hash(obj.__code__))`).
    Code(u64),
    /// The identity of an environment (see [`frozen_env_identity`]).
    Env(EnvIdentity),
    /// The identity of a recordset (the Python hash: class, env, ids).
    Records(FrozenRecords),
    /// The identity of another hashable object (a `Store.Relation` value).
    Object(u64),
}

/// The identity of an environment: the registry pointer, uid, su and context.
/// The port interns the environments per transaction (`lookup_env`), so this
/// public data is equivalent to the Python object identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnvIdentity {
    registry: usize,
    uid: i64,
    su: bool,
    context: Box<Frozen>,
}

/// The identity of a recordset: the class pointer, the environment identity
/// and the ordered ids (the parts `Records::hash` builds on).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FrozenRecords {
    class: usize,
    env: EnvIdentity,
    ids: Vec<odoo_orm::identifiers::Id>,
}

/// The identity of an environment.
pub(crate) fn frozen_env_identity(env: &Environment) -> EnvIdentity {
    EnvIdentity {
        registry: Arc::as_ptr(env.registry()) as usize,
        uid: env.uid(),
        su: env.su(),
        context: Box::new(deep_freeze_value(&Value::Object(env.context().clone()))),
    }
}

/// `_deep_freeze(records.env)`.
pub(crate) fn frozen_env(env: &Environment) -> Frozen {
    Frozen::Env(frozen_env_identity(env))
}

/// `_deep_freeze(records)` — the recordset identity.
pub(crate) fn frozen_records(records: &Records) -> Frozen {
    Frozen::Records(FrozenRecords {
        class: Arc::as_ptr(records.class()) as usize,
        env: frozen_env_identity(records.env()),
        ids: records.ids().to_vec(),
    })
}

/// `_deep_freeze(obj)` for a plain `Value` (the dict / list / tuple / set /
/// leaf shapes of the Python function).
pub(crate) fn deep_freeze_value(value: &Value) -> Frozen {
    match value {
        Value::Null => Frozen::Null,
        Value::Bool(b) => Frozen::Bool(*b),
        Value::Int(i) => Frozen::Int(*i),
        Value::Float(f) => Frozen::FloatBits(f.to_bits()),
        Value::Str(s) => Frozen::Str(s.clone()),
        Value::Binary(bytes) => Frozen::Bytes(bytes.clone()),
        Value::Date(d) => Frozen::Str(d.to_string()),
        Value::Datetime(d) => Frozen::Str(d.to_string()),
        Value::Timedelta(d) => Frozen::Str(d.to_string()),
        Value::Array(items) => Frozen::List(items.iter().map(deep_freeze_value).collect()),
        Value::Tuple(items) => Frozen::Tuple(items.iter().map(deep_freeze_value).collect()),
        Value::Object(object) => {
            let mut pairs: Vec<(Frozen, Frozen)> = object
                .iter()
                .map(|(key, value)| (Frozen::Str(key.clone()), deep_freeze_value(value)))
                .collect();
            // the frozenset of pairs: order-insensitive
            pairs.sort();
            pairs.dedup();
            Frozen::Dict(pairs)
        }
    }
}

// ---------------------------------------------------------------------------
// The store data (`self.data` and the index keys of `_get_record_index`).
// ---------------------------------------------------------------------------

/// One key of the record index (the Python tuple values of
/// `_get_record_index`): the shapes the store actually indexes by.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum IndexKey {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Seq(Vec<IndexKey>),
}

impl IndexKey {
    fn from_value(value: &Value) -> OdooResult<IndexKey> {
        if let Some(new_id) = odoo_orm::identifiers::NewId::from_value(value) {
            // a `NewId` object key (hashable in Python; the port keys by its
            // Python string form)
            return Ok(IndexKey::Str(new_id.py_str()));
        }
        Ok(match value {
            Value::Null => IndexKey::Null,
            Value::Bool(b) => IndexKey::Bool(*b),
            Value::Int(i) => IndexKey::Int(*i),
            Value::Str(s) => IndexKey::Str(s.clone()),
            items @ (Value::Array(_) | Value::Tuple(_)) => IndexKey::Seq(
                items
                    .as_slice()
                    .unwrap_or(&[])
                    .iter()
                    .map(IndexKey::from_value)
                    .collect::<OdooResult<Vec<_>>>()?,
            ),
            other => {
                return Err(OdooError::internal(format!(
                    "the store index key must be hashable, got {other:?}"
                )))
            }
        })
    }
}

/// The index of a record inside a model of the store data: the tuple of the
/// identifying values (`_get_record_index`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StoreIndex(Vec<IndexKey>);

impl StoreIndex {
    /// The empty index of the singleton models (`()`).
    pub(crate) fn empty() -> StoreIndex {
        StoreIndex(Vec::new())
    }
}

/// A postponed `Store` method (`store_enqueue`, discuss.py:180): the queue
/// of `_build_result` runs them.
pub(crate) type StoreOperation = Box<dyn FnOnce() -> BoxedFuture<()> + Send>;

/// The mutable state of a [`Store`] (the instance attributes), guarded by
/// [`StoreShared::state`].
pub struct StoreState {
    /// `add_depth` (discuss.py:217).
    pub add_depth: usize,
    /// `already_done` (discuss.py:218).
    pub already_done: HashSet<Frozen>,
    /// `data` (discuss.py:219): `{model_name: {index: record}}`, insertion
    /// ordered like the Python defaultdict-of-dicts.
    pub data: Vec<(String, Vec<(StoreIndex, Object)>)>,
    /// `data_id` (discuss.py:220).
    pub data_id: Value,
    /// `is_executing_operation_queue` (discuss.py:221).
    pub is_executing_operation_queue: bool,
    /// `operation_queue` (discuss.py:222).
    pub operation_queue: Vec<StoreOperation>,
    /// `__version` (discuss.py:225).
    pub version: Option<super::version::SharedStoreVersion>,
    /// `_auto_send` (discuss.py:226).
    pub auto_send: bool,
}

/// `Store.Target` (discuss.py:556): target of the current store. Useful when
/// information have to be added contextually depending on who is going to
/// receive it.
#[derive(Clone, Debug)]
pub struct Target {
    /// The bus channel record (`self.channel`) — `None` when the store was
    /// built without a bus channel at all.
    pub channel: Option<Records>,
    /// The bus subchannel (`self.subchannel`).
    pub subchannel: Option<String>,
}

impl Target {
    /// `Store.Target(channel, subchannel)` (discuss.py:560).
    pub async fn new(channel: Option<&Records>, subchannel: Option<&str>) -> OdooResult<Target> {
        // `assert channel is None or isinstance(channel, models.Model)` — the
        // port's parameter is typed.
        let channel = match channel {
            None => None,
            Some(channel) => {
                let channels = match channel.call("_bus_channels", &[], &Object::new()).await? {
                    odoo_orm::method::Ret::Records(channels) => channels,
                    _ => {
                        return Err(OdooError::internal(
                            "_bus_channels must return a recordset (Ret::Records) for Store.Target",
                        ))
                    }
                };
                // `assert channel is None or len(channel) <= 1`
                if channels.len() > 1 {
                    return Err(OdooError::internal(format!(
                        "channel should be empty or should be a single record: {channels}",
                    )));
                }
                Some(channels)
            }
        };
        Ok(Target { channel, subchannel: subchannel.map(str::to_string) })
    }
}

/// The parts of a `Store` the re-entrant paths (the field items, the field
/// lists) work on: the target, the internal store, the weak self handle and
/// the guarded mutable state. Everything here is shared by the whole object
/// graph of one store.
#[derive(Debug)]
pub struct StoreShared {
    /// `self.target`.
    pub target: Target,
    /// `self._internal_store`, set once at the end of `Store::new`.
    pub internal_store: Mutex<Option<StoreHandle>>,
    /// The weak self handle the `store_enqueue` wrapper and the public
    /// results return (`Store.handle()`).
    pub self_weak: OnceLock<Weak<Store>>,
    /// The mutable instance attributes, locked in short sections (never
    /// across an `await`).
    pub state: Mutex<StoreState>,
}

impl StoreShared {
    /// The state lock (poison-tolerant, like the rest of the port).
    pub fn lock_state(&self) -> MutexGuard<'_, StoreState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The shared handle of the owning store (`self`), for the methods that
    /// return the store and for the tokens.
    pub fn handle(&self) -> OdooResult<StoreHandle> {
        self.self_weak
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| OdooError::internal("the Store handle is gone (dropped Arc)"))
    }

    /// `self._internal_store`, when set.
    pub fn internal_store(&self) -> Option<StoreHandle> {
        self.internal_store.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The back-reference the field items and field lists hold (a weak handle on
/// the shared parts: they do not keep the store alive).
pub(crate) type StoreSharedRef = Weak<StoreShared>;

/// The `Store` itself. The Python object crosses the dynamic calls as a
/// token over [`StoreHandle`] (`Arc<Store>` — the mutable attributes live
/// behind [`StoreShared::state`], so the handle needs no outer lock; see the
/// module documentation); the re-entrant paths work on [`Arc<StoreShared>`]
/// instead.
pub struct Store {
    /// The shared parts (`self.target`, `self._internal_store`, the mutable
    /// attributes behind the state lock).
    pub(crate) shared: Arc<StoreShared>,
}

impl std::fmt::Debug for StoreState {
    /// The state without the queued operations (they carry no Debug).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreState")
            .field("add_depth", &self.add_depth)
            .field("already_done", &self.already_done.len())
            .field("data", &self.data)
            .field("data_id", &self.data_id)
            .field("is_executing_operation_queue", &self.is_executing_operation_queue)
            .field("pending_operations", &self.operation_queue.len())
            .field("auto_send", &self.auto_send)
            .finish()
    }
}

impl std::fmt::Debug for Store {
    /// A debugging view: the target and the data shape.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.shared.lock_state();
        f.debug_struct("Store")
            .field("target", &self.shared.target)
            .field("models", &state.data.len())
            .field("pending_operations", &state.operation_queue.len())
            .finish()
    }
}

impl Store {
    /// `Store.__init__(bus_channel=None, bus_subchannel=None, *,
    /// notification_type=None, notification_payload=None)` (discuss.py:209).
    /// Returns the shared handle (`self`).
    pub async fn new(
        bus_channel: Option<&Records>,
        bus_subchannel: Option<&str>,
        notification_type: Option<&str>,
        notification_payload: Option<Object>,
    ) -> OdooResult<StoreHandle> {
        let target = Target::new(bus_channel, bus_subchannel).await?;
        let store: StoreHandle = Arc::new(Store {
            shared: Arc::new(StoreShared {
                target,
                internal_store: Mutex::new(None),
                self_weak: OnceLock::new(),
                state: Mutex::new(StoreState {
                    add_depth: 0,
                    already_done: HashSet::new(),
                    data: Vec::new(),
                    data_id: Value::Null,
                    is_executing_operation_queue: false,
                    operation_queue: Vec::new(),
                    version: None,
                    auto_send: true,
                }),
            }),
        });
        let shared = store.shared.clone();
        let _ = shared.self_weak.set(Arc::downgrade(&store));
        // `self.__try_update_version_from_records(bus_channel)`
        if let Some(records) = bus_channel {
            let version = StoreVersion::ensure_version(records.env())?;
            shared.lock_state().version = Some(version);
        }
        // `assert bus_channel is not None or not (notification_payload or notification_type)`
        if bus_channel.is_none()
            && (notification_type.is_some()
                || notification_payload.as_ref().is_some_and(|payload| !payload.is_empty()))
        {
            return Err(OdooError::internal(
                "Notification parameters only make sense when a bus channel is passed.",
            ));
        }
        if let Some(channel) = bus_channel {
            let type_ = notification_type.unwrap_or("mail.record/insert");
            let store_value = Store::to_value(&store);
            let payload = match notification_payload {
                None => {
                    let mut payload = Object::new();
                    payload.insert("store_data".into(), store_value);
                    Value::Object(payload)
                }
                Some(mut payload) => {
                    payload.insert("store_data".into(), store_value);
                    Value::Object(payload)
                }
            };
            let mut kwargs = Object::new();
            kwargs
                .insert("subchannel".into(), bus_subchannel.map(Value::from).unwrap_or(Value::Null));
            channel.call("_bus_send", &[Value::from(type_), payload], &kwargs).await?;
            if channel.model_name() == "discuss.channel"
                && bus_subchannel != Some("internal_users")
            {
                let internal =
                    Box::pin(Store::new(Some(channel), Some("internal_users"), None, None)).await?;
                *shared.internal_store.lock().unwrap_or_else(|e| e.into_inner()) = Some(internal);
            }
        }
        Ok(store)
    }

    /// `Store::to_value(&store)`: the object token a dynamic call carries
    /// instead of the Python `Store` object (`{"__odoo_token__": n}` over
    /// the shared handle).
    pub fn to_value(store: &StoreHandle) -> Value {
        odoo::tokens::to_token_shared(store.clone())
    }

    /// `Store::from_value(value)`: the store handle of a token value, `None`
    /// when the value is no token, its object was swept, or it is no `Store`.
    pub fn from_value(value: &Value) -> Option<StoreHandle> {
        odoo::tokens::from_token::<Store>(value)
    }

    /// The shared parts of a store handle, for the async calls: take the
    /// `Arc<StoreShared>` and call the `*_on` entry (`Store::add_on`, ...).
    pub fn shared_of(store: &StoreHandle) -> Arc<StoreShared> {
        Arc::clone(&store.shared)
    }

    /// The shared handle of this store (`self`), for the methods that return
    /// the store and for the tokens.
    pub fn handle(&self) -> OdooResult<StoreHandle> {
        self.shared.handle()
    }

    //
    // The instance attributes the callers read or write (discuss.py:217-226).
    //

    /// `store.data_id`.
    pub fn data_id(&self) -> Value {
        self.shared.lock_state().data_id.clone()
    }

    /// `store.data_id = ...` (store_handler.py:48).
    pub fn set_data_id(&self, data_id: Value) {
        self.shared.lock_state().data_id = data_id;
    }

    /// `store.target`.
    pub fn target(&self) -> Target {
        self.shared.target.clone()
    }

    /// `store._auto_send` (read by the bus plumbing).
    pub fn auto_send(&self) -> bool {
        self.shared.lock_state().auto_send
    }

    //
    // store_enqueue (discuss.py:180): wraps a Store method to postpone its
    // execution until `Store._build_result()`.
    //

    fn is_executing_operation_queue(shared: &Arc<StoreShared>) -> bool {
        shared.lock_state().is_executing_operation_queue
    }

    fn enqueue_operation(shared: &Arc<StoreShared>, operation: StoreOperation) {
        shared.lock_state().operation_queue.push(operation);
    }

    //
    // The store methods. The `*_on` forms take the shared parts and are what
    // the re-entrant paths (the relations, the field lists) call; the public
    // `&self` methods delegate to them.
    //

    /// `Store.add(records, fields, *, as_thread=False, fields_params=None,
    /// ignore_empty=False)` (discuss.py:248, wrapped by `store_enqueue`):
    /// add records to the store.
    ///
    /// Fields can be defined in multiple ways:
    ///
    /// - as a string: the name of a method on the records that will be
    ///   called with a Store.FieldList as first argument, and optional
    ///   fields_params as other arguments.
    /// - as a callable: a function that will be called with a Store.FieldList
    ///   as first argument.
    /// - as a list: list of field names. Data for fields are coming from
    ///   _read_format().
    /// - as a dict: mapping of field names to static values.
    ///
    /// Relations are defined with StoreField.one() or StoreField.many()
    /// instead of a field name as string. Non-relation fields can also be
    /// defined with StoreField.attr() rather than simple string to provide
    /// extra parameters.
    ///
    /// Use case: to add records and their fields to store. This is the
    /// preferred method.
    pub async fn add(
        &self,
        records: Option<&Records>,
        fields: Fields,
        as_thread: bool,
        fields_params: Option<Object>,
        ignore_empty: bool,
    ) -> OdooResult<StoreHandle> {
        Store::add_on(&self.shared, records, fields, as_thread, fields_params, ignore_empty).await
    }

    /// The `add` entry over the shared parts (the relations call this one
    /// while the add runs — the recursion of `add → _add_values →
    /// _add_to_store → add`). Not an `async fn`: the return type is the
    /// concrete boxed future, so the recursion does not cycle at the type
    /// level (the `async_recursion` shape).
    pub(crate) fn add_on<'a>(
        shared: &'a Arc<StoreShared>,
        records: Option<&'a Records>,
        fields: Fields,
        as_thread: bool,
        fields_params: Option<Object>,
        ignore_empty: bool,
    ) -> super::fields::BorrowedFuture<'a, StoreHandle> {
        Box::pin(async move {
            if !Store::is_executing_operation_queue(shared) {
                // store_enqueue: postpone the execution until `_build_result`
                let handle = shared.handle()?;
                let op_shared = Arc::clone(shared);
                let op_records = records.cloned();
                let op_fields = fields.clone();
                let op_params = fields_params.clone();
                Store::enqueue_operation(
                    shared,
                    Box::new(move || {
                        let op_shared = op_shared.clone();
                        Box::pin(async move {
                            Store::add_execute(
                                &op_shared,
                                op_records.as_ref(),
                                op_fields,
                                as_thread,
                                op_params,
                                ignore_empty,
                            )
                            .await
                            .map(|_| ())
                        })
                    }),
                );
                return Ok(handle);
            }
            Store::add_execute(shared, records, fields, as_thread, fields_params, ignore_empty)
                .await
        })
    }

    /// The `add` body.
    async fn add_execute(
        shared: &Arc<StoreShared>,
        records: Option<&Records>,
        fields: Fields,
        as_thread: bool,
        fields_params: Option<Object>,
        ignore_empty: bool,
    ) -> OdooResult<StoreHandle> {
        let Some(records) = records.filter(|records| !records.is_empty()) else {
            return Ok(shared.handle()?); // `if not records: return self`
        };
        Store::try_update_version_from_records(shared, Some(records))?;
        // call _format_fields before checking identifier to always compare
        // the final shape
        let field_list =
            Store::format_fields(shared, fields, Some(records), fields_params.as_ref()).await?;
        let identifier = Frozen::Tuple(vec![
            frozen_env(records.env()),
            frozen_records(records),
            field_list.identity()?,
            Frozen::Bool(as_thread),
        ]);
        {
            let mut state = shared.lock_state();
            if state.already_done.contains(&identifier) {
                return Ok(shared.handle()?);
            }
            state.already_done.insert(identifier);
            state.add_depth += 1;
        }
        let result = Store::add_field_list(shared, &field_list, as_thread, ignore_empty).await;
        // finally: add_depth -= 1, clear the identifiers of the top-level add
        {
            let mut state = shared.lock_state();
            state.add_depth -= 1;
            if state.add_depth == 0 {
                state.already_done.clear();
            }
        }
        result?;
        Ok(shared.handle()?)
    }

    /// `Store.add_global_values(field_fn=None, /, **values)` (discuss.py:284,
    /// wrapped by `store_enqueue`): add global values to the store. Global
    /// values are stored in the Store singleton (mail.store service) in the
    /// client side.
    ///
    /// Use case: to add global values.
    pub async fn add_global_values(
        &self,
        field_fn: Option<Fields>,
        values: Object,
    ) -> OdooResult<StoreHandle> {
        Store::add_global_values_on(&self.shared, field_fn, values).await
    }

    async fn add_global_values_on(
        shared: &Arc<StoreShared>,
        field_fn: Option<Fields>,
        values: Object,
    ) -> OdooResult<StoreHandle> {
        // `assert not field_fn or not values`
        if field_fn.is_some() && !values.is_empty() {
            return Err(OdooError::internal("assert not field_fn or not values"));
        }
        if !Store::is_executing_operation_queue(shared) {
            let handle = shared.handle()?;
            let op_shared = Arc::clone(shared);
            let op_fn = field_fn.clone();
            Store::enqueue_operation(
                shared,
                Box::new(move || {
                    let op_shared = op_shared.clone();
                    Box::pin(async move {
                        Store::add_global_values_execute(&op_shared, op_fn, values.clone())
                            .await
                            .map(|_| ())
                    })
                }),
            );
            return Ok(handle);
        }
        Store::add_global_values_execute(shared, field_fn, values).await
    }

    async fn add_global_values_execute(
        shared: &Arc<StoreShared>,
        field_fn: Option<Fields>,
        values: Object,
    ) -> OdooResult<StoreHandle> {
        // `self.add_model_values("Store", field_fn or values)`
        let spec = field_fn.unwrap_or_else(|| Fields::Dict(values));
        Store::add_model_values_execute(shared, "Store", spec, None, false).await?;
        Ok(shared.handle()?)
    }

    /// `Store.add_model_values(model_name, values, *, id_data=None,
    /// ignore_empty=False)` (discuss.py:294, wrapped by `store_enqueue`):
    /// add values to a model in the store.
    ///
    /// Use case: to add values to JS records that don't have a corresponding
    /// Python record. Note: for python records adding model values is
    /// discouraged in favor of using Store.add().
    pub async fn add_model_values(
        &self,
        model_name: &str,
        values: Fields,
        id_data: Option<Object>,
        ignore_empty: bool,
    ) -> OdooResult<StoreHandle> {
        Store::add_model_values_on(&self.shared, model_name, values, id_data, ignore_empty).await
    }

    pub(crate) async fn add_model_values_on(
        shared: &Arc<StoreShared>,
        model_name: &str,
        values: Fields,
        id_data: Option<Object>,
        ignore_empty: bool,
    ) -> OdooResult<StoreHandle> {
        if !Store::is_executing_operation_queue(shared) {
            let handle = shared.handle()?;
            let op_shared = Arc::clone(shared);
            let op_model = model_name.to_string();
            let op_values = values.clone();
            let op_id_data = id_data.clone();
            Store::enqueue_operation(
                shared,
                Box::new(move || {
                    let op_shared = op_shared.clone();
                    Box::pin(async move {
                        Store::add_model_values_execute(
                            &op_shared,
                            &op_model,
                            op_values,
                            op_id_data,
                            ignore_empty,
                        )
                        .await
                        .map(|_| ())
                    })
                }),
            );
            return Ok(handle);
        }
        Store::add_model_values_execute(shared, model_name, values, id_data, ignore_empty).await?;
        Ok(shared.handle()?)
    }

    /// The `add_model_values` body.
    async fn add_model_values_execute(
        shared: &Arc<StoreShared>,
        model_name: &str,
        values: Fields,
        id_data: Option<Object>,
        ignore_empty: bool,
    ) -> OdooResult<()> {
        if values.is_empty() {
            return Ok(()); // `if not values: return self`
        }
        let field_list = Store::format_fields(shared, values, None, None).await?;
        let mut data_list: Vec<RecordData> = Vec::new();
        Store::add_abstract_fields_value_of(shared, &field_list, &mut data_list, None).await?;
        // `[id_data or {}] + data_list` — the identifying values
        let mut index_inputs: Vec<RecordData> =
            vec![RecordData::from_object(id_data.clone().unwrap_or_default())];
        index_inputs.extend(data_list.iter().cloned());
        let index = Store::record_index(shared, model_name, &index_inputs)?;
        for data in &data_list {
            add_values(shared, data.clone(), model_name, &index).await?;
        }
        if let Some(id_data) = id_data.filter(|id_data| !id_data.is_empty()) {
            // `if id_data and (self.data[model_name][index] or not ignore_empty):`
            let target = or_insert_data_entry(shared, model_name, &index);
            if !target.is_empty() || !ignore_empty {
                add_values(shared, RecordData::from_object(id_data), model_name, &index).await?;
            }
        }
        // `if "_DELETE" in self.data[model_name][index]: del ...`
        remove_data_key(shared, model_name, &index, "_DELETE");
        Ok(())
    }

    /// `_add_field_list(field_list, *, as_thread=False, ignore_empty)`
    /// (discuss.py:314): add the given field list to the store. This is an
    /// internal implementation method. In business code, Store.add() should
    /// be called instead.
    ///
    /// Not an `async fn`: the method recurses through itself (the internal
    /// store's own field list), and the recursion needs the `async_recursion`
    /// shape — a concrete `Pin<Box<dyn ... + Send>>` return type, so the
    /// recursive call awaits a dyn value whose `Send` is asserted by the type
    /// instead of re-proven through the recursive body.
    fn add_field_list<'a>(
        shared: &'a Arc<StoreShared>,
        field_list: &'a Arc<FieldList>,
        as_thread: bool,
        ignore_empty: bool,
    ) -> super::fields::BorrowedFuture<'a, ()> {
        Box::pin(async move {
            let (records, internal_field_list) =
                (field_list.records.clone(), field_list.internal_field_list.clone());
            Store::try_update_version_from_records(shared, records.as_ref())?;
            if let Some(_records) = records.filter(|records| !records.is_empty()) {
                for (record, record_data_list) in
                    Store::records_data_list(shared, field_list, ignore_empty).await?
                {
                    for record_data in record_data_list {
                        let mut model_name = record.model_name().to_string();
                        let mut id_data = Object::new();
                        id_data.insert("id".into(), record.id()?.to_value());
                        if as_thread {
                            model_name = "mail.thread".to_string();
                            id_data.insert("model".into(), Value::from(record.model_name()));
                        }
                        Store::add_model_values_execute(
                            shared,
                            &model_name,
                            Fields::Data(record_data),
                            Some(id_data),
                            ignore_empty,
                        )
                        .await?;
                    }
                }
            }
            if let Some(internal_field_list) = internal_field_list {
                // `self._internal_store._add_field_list(...)` — the body, not
                // the enqueued method; the recursive call's type is the
                // concrete box, whose `Send` is asserted
                let internal = shared
                    .internal_store()
                    .ok_or_else(|| OdooError::internal("no internal store on this Store"))?;
                let internal_shared = internal.shared.clone();
                let recursive = Store::add_field_list(
                    &internal_shared,
                    &internal_field_list,
                    as_thread,
                    ignore_empty,
                );
                recursive.await?;
            }
            Ok(())
        })
    }

    /// `Store.delete(records, as_thread=False)` (discuss.py:344, wrapped by
    /// `store_enqueue`): delete records from the store.
    pub async fn delete(&self, records: Option<&Records>, as_thread: bool) -> OdooResult<StoreHandle> {
        Store::delete_on(&self.shared, records, as_thread).await
    }

    pub(crate) async fn delete_on(
        shared: &Arc<StoreShared>,
        records: Option<&Records>,
        as_thread: bool,
    ) -> OdooResult<StoreHandle> {
        if !Store::is_executing_operation_queue(shared) {
            let handle = shared.handle()?;
            let op_shared = Arc::clone(shared);
            let op_records = records.cloned();
            Store::enqueue_operation(
                shared,
                Box::new(move || {
                    let op_shared = op_shared.clone();
                    Box::pin(async move {
                        Store::delete_execute(&op_shared, op_records.as_ref(), as_thread)
                            .await
                            .map(|_| ())
                    })
                }),
            );
            return Ok(handle);
        }
        Store::delete_execute(shared, records, as_thread).await
    }

    async fn delete_execute(
        shared: &Arc<StoreShared>,
        records: Option<&Records>,
        as_thread: bool,
    ) -> OdooResult<StoreHandle> {
        let Some(records) = records.filter(|records| !records.is_empty()) else {
            return Ok(shared.handle()?);
        };
        Store::try_update_version_from_records(shared, Some(records))?;
        let model_name = if as_thread {
            "mail.thread".to_string()
        } else {
            records.model_name().to_string()
        };
        for record in records.iter() {
            let mut values = Object::new();
            values.insert("id".into(), record.id()?.to_value());
            if as_thread {
                values.insert("model".into(), Value::from(record.model_name()));
            }
            let values_data = RecordData::from_object(values);
            let index = Store::record_index(shared, &model_name, std::slice::from_ref(&values_data))?;
            add_values(shared, values_data, &model_name, &index).await?;
            // `self.data[model_name][index]["_DELETE"] = True`
            set_data_key(shared, &model_name, &index, "_DELETE", Value::Bool(true));
        }
        Ok(shared.handle()?)
    }

    /// `Store.get_client_action(next_action=None)` (discuss.py:360): gets
    /// client action to insert this store in the client.
    pub fn get_client_action(&self, next_action: Option<Value>) -> OdooResult<Value> {
        let handle = self.handle()?;
        let mut params = Object::new();
        params.insert("store_values".into(), Store::to_value(&handle));
        params.insert("next_action".into(), next_action.unwrap_or(Value::Null));
        let mut action = Object::new();
        action.insert("params".into(), Value::Object(params));
        action.insert("tag".into(), Value::from("mail.store_insert"));
        action.insert("type".into(), Value::from("ir.actions.client"));
        Ok(Value::Object(action))
    }

    /// `Store.as_dict()` (discuss.py:371): hook for JSON serialization used
    /// by the `json_default` method. Do not call directly. Returns a
    /// dictionary representing the aggregated result of all store commands,
    /// versioned.
    pub async fn as_dict(&self) -> OdooResult<Value> {
        let mut result = Store::build_result(&self.shared, false).await?;
        let version = self.shared.lock_state().version.clone();
        if !result.is_empty() {
            if let Some(version) = version {
                let formatted = version
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_formatted_version()
                    .await?;
                if let Value::Object(object) = &mut result {
                    object.insert("__store_version__".into(), formatted);
                }
            }
        }
        Ok(result)
    }

    /// `Store._build_result(disable_auto_send=True)` (discuss.py:381): do not
    /// call directly. Executes pending operations and returns the aggregated
    /// result, automatically invoked by `as_dict()`.
    pub async fn _build_result(&self, disable_auto_send: bool) -> OdooResult<Value> {
        Store::build_result(&self.shared, disable_auto_send).await
    }

    async fn build_result(shared: &Arc<StoreShared>, disable_auto_send: bool) -> OdooResult<Value> {
        if disable_auto_send {
            // Disable auto send, as the result was built manually. Assuming
            // that the caller doesn't want to send it.
            shared.lock_state().auto_send = false;
            if let Some(internal) = shared.internal_store() {
                internal.shared.lock_state().auto_send = false;
            }
        }
        shared.lock_state().is_executing_operation_queue = true;
        let result = Store::run_operation_queue(shared).await;
        shared.lock_state().is_executing_operation_queue = false;
        result?;
        // the aggregated result, model by model, in the sorted model order
        let state = shared.lock_state();
        let mut model_names: Vec<&String> = state.data.iter().map(|(name, _)| name).collect();
        model_names.sort();
        let mut res = Object::new();
        for model_name in model_names {
            let entries = &state
                .data
                .iter()
                .find(|(name, _)| name == model_name)
                .expect("the model entry exists")
                .1;
            let ids = ids_by_model(model_name);
            if ids.is_empty() {
                // singleton have a single item (the empty tuple), the
                // wrapping list can be omitted
                let index = StoreIndex::empty();
                let object = entries
                    .iter()
                    .find(|(entry_index, _)| *entry_index == index)
                    .map(|(_, object)| object)
                    .ok_or_else(|| {
                        OdooError::internal(format!(
                            "missing () entry for the singleton {model_name} (a KeyError in Python)"
                        ))
                    })?;
                res.insert(model_name.clone(), Value::Object(sorted_object(object)));
            } else {
                // skip empty records and empty models
                let mut vals = Vec::new();
                for (_, record) in entries {
                    if !record.is_empty() {
                        vals.push(Value::Object(sorted_object(record)));
                    }
                }
                if !vals.is_empty() {
                    res.insert(model_name.clone(), Value::from_vec(vals));
                }
            }
        }
        Ok(Value::Object(res))
    }

    /// The `for func in self.operation_queue: func()` of `_build_result`.
    async fn run_operation_queue(shared: &Arc<StoreShared>) -> OdooResult<()> {
        let operations: Vec<StoreOperation> =
            std::mem::take(&mut shared.lock_state().operation_queue);
        for operation in operations {
            operation().await?;
        }
        // `self.operation_queue.clear()` — the queue was taken, nothing left
        Ok(())
    }

    /// `Store.resolve_data_request(values=None, *, data_id=None)`
    /// (discuss.py:407, wrapped by `store_enqueue`): add values to the store
    /// for the current data request.
    ///
    /// Use case: resolve a specific data request from a client.
    pub async fn resolve_data_request(
        &self,
        values: Option<Fields>,
        data_id: Option<Value>,
    ) -> OdooResult<StoreHandle> {
        Store::resolve_data_request_on(&self.shared, values, data_id).await
    }

    async fn resolve_data_request_on(
        shared: &Arc<StoreShared>,
        values: Option<Fields>,
        data_id: Option<Value>,
    ) -> OdooResult<StoreHandle> {
        if !Store::is_executing_operation_queue(shared) {
            let handle = shared.handle()?;
            // `if func.__name__ == "resolve_data_request" and "data_id" not
            // in kwargs: kwargs["data_id"] = store.data_id`
            let data_id = data_id.or_else(|| Some(shared.lock_state().data_id.clone()));
            let op_shared = Arc::clone(shared);
            let op_values = values.clone();
            Store::enqueue_operation(
                shared,
                Box::new(move || {
                    let op_shared = op_shared.clone();
                    Box::pin(async move {
                        Store::resolve_data_request_execute(&op_shared, op_values, data_id)
                            .await
                            .map(|_| ())
                    })
                }),
            );
            return Ok(handle);
        }
        Store::resolve_data_request_execute(shared, values, data_id).await
    }

    async fn resolve_data_request_execute(
        shared: &Arc<StoreShared>,
        values: Option<Fields>,
        data_id: Option<Value>,
    ) -> OdooResult<StoreHandle> {
        let Some(data_id) = data_id.filter(|data_id| data_id.is_truthy()) else {
            return Ok(shared.handle()?); // `if not data_id: return self`
        };
        // `self._format_fields(values or [{}])` — a falsy spec (None or an
        // empty one) is one empty dict
        let values = match values {
            Some(values) if !values.is_empty() => values,
            _ => Fields::List(vec![FieldItem::Dict(Object::new())]),
        };
        let field_list = Store::format_fields(shared, values, None, None).await?;
        let mut data_list: Vec<RecordData> = Vec::new();
        Store::add_abstract_fields_value_of(shared, &field_list, &mut data_list, None).await?;
        for data in data_list {
            let mut merged = RecordData::new();
            merged.push("id", StoreValue::Value(data_id.clone()));
            merged.push("_resolve", StoreValue::Value(Value::Bool(true)));
            merged.0.extend(data.0);
            Store::add_model_values_execute(shared, "DataResponse", Fields::Data(merged), None, false)
                .await?;
        }
        Ok(shared.handle()?)
    }

    //
    // The internal helpers.
    //

    /// `__try_update_version_from_records(records)` (discuss.py:242). The
    /// Python `assert not records or is_recordset` is the port's `Option`.
    fn try_update_version_from_records(
        shared: &Arc<StoreShared>,
        records: Option<&Records>,
    ) -> OdooResult<()> {
        if let Some(records) = records {
            if shared.lock_state().version.is_none() {
                let version = StoreVersion::ensure_version(records.env())?;
                shared.lock_state().version = Some(version);
            }
        }
        Ok(())
    }

    /// `_format_fields(fields, records=None, fields_params=None)`
    /// (discuss.py:436), over the shared parts (the re-entrant entry).
    pub(crate) async fn format_fields(
        shared: &Arc<StoreShared>,
        fields: Fields,
        records: Option<&Records>,
        fields_params: Option<&Object>,
    ) -> OdooResult<Arc<FieldList>> {
        let field_list = FieldList::new(shared, records);
        match fields {
            Fields::Method(method_name) => {
                if !Store::_get_fields_method(records, &method_name) {
                    // the Python string form falls through every branch and
                    // raises the TypeError
                    return Err(OdooError::internal(format!(
                        "unexpected fields format: '{method_name}' for records: '{}'",
                        super::fields::display_records(&records.cloned()),
                    )));
                }
                let records = records.expect("a method spec requires records");
                let kwargs = fields_params.cloned().unwrap_or_default();
                let token = FieldList::to_value(&field_list);
                records.call(&method_name, &[token], &kwargs).await?;
            }
            Fields::Fn(f) => {
                f.get()(&field_list).await?;
            }
            Fields::Dict(object) => {
                for (key, value) in &object {
                    field_list.push_item_now(FieldItem::Attr(Attr::new(
                        shared,
                        Some(key.clone()),
                        AttrValue::Static(value.clone()),
                        None,
                        false,
                    )));
                }
            }
            Fields::Data(data) => {
                for (key, value) in &data.0 {
                    let attr_value = match value {
                        StoreValue::Value(value) => AttrValue::Static(value.clone()),
                        StoreValue::Relation(relation) => {
                            AttrValue::Relation(Box::new(relation.clone()))
                        }
                    };
                    field_list.push_item_now(FieldItem::Attr(Attr::new(
                        shared,
                        Some(key.clone()),
                        attr_value,
                        None,
                        false,
                    )));
                }
            }
            Fields::List(items) => {
                // prevent mutation of original list
                field_list.extend(items, false).await?;
            }
            Fields::FieldList(existing) => {
                let items = existing.items_snapshot();
                field_list.extend(items, false).await?;
                let internal = existing.internal_field_list.clone();
                if let Some(internal) = internal {
                    let internal_items = internal.items_snapshot();
                    field_list.extend(internal_items, true).await?;
                }
            }
        }
        Ok(field_list)
    }

    /// The `&self` form of [`Store::format_fields`].
    pub async fn _format_fields(
        &self,
        fields: Fields,
        records: Option<&Records>,
        fields_params: Option<&Object>,
    ) -> OdooResult<Arc<FieldList>> {
        Store::format_fields(&self.shared, fields, records, fields_params).await
    }

    /// `Store._get_fields_method(records, method_name)` (discuss.py:452):
    /// whether the records have the method — the only methods `getattr` may
    /// reach (`_store_*_fields`).
    pub fn _get_fields_method(records: Option<&Records>, method_name: &str) -> bool {
        if let Some(records) = records {
            if method_name.starts_with("_store_")
                && method_name.ends_with("_fields")
                && records.class().method_chain(method_name).is_some()
            {
                return true;
            }
        }
        false
    }

    /// `_get_records_data_list(field_list, *, ignore_empty)` (discuss.py:464).
    async fn records_data_list(
        shared: &Arc<StoreShared>,
        field_list: &Arc<FieldList>,
        ignore_empty: bool,
    ) -> OdooResult<Vec<(Records, Vec<RecordData>)>> {
        let (abstract_fields, standard_fields, records) = {
            let items = field_list.items_snapshot();
            let abstract_fields: Vec<FieldItem> =
                items.iter().filter(|field| field.is_abstract()).cloned().collect();
            let standard_fields: Vec<String> = items
                .iter()
                .filter_map(|field| match field {
                    FieldItem::Name(name) => Some(name.clone()),
                    _ => None,
                })
                .collect();
            (abstract_fields, standard_fields, field_list.records.clone())
        };
        let Some(records) = records else {
            return Err(OdooError::internal("the field list has no records"));
        };
        let mut records_data_list: Vec<(Records, Vec<RecordData>)> =
            records.iter().map(|record| (record, Vec::new())).collect();
        if !standard_fields.is_empty() || !ignore_empty {
            let names: Vec<&str> = standard_fields.iter().map(String::as_str).collect();
            // `field_list.records._read_format(standard_fields, load=False)`
            let rows = records._read_format(&names, "").await?;
            for ((_, data_list), data) in records_data_list.iter_mut().zip(rows) {
                data_list.push(RecordData::from_object(data));
            }
        }
        for (record, record_data_list) in records_data_list.iter_mut() {
            Store::add_abstract_fields_value_into(shared, &abstract_fields, record_data_list, Some(record))
                .await?;
        }
        Ok(records_data_list)
    }

    /// `_add_abstract_fields_value(abstract_fields, data_list, record=None)`
    /// (discuss.py:478) on a formatted field list.
    pub(crate) async fn add_abstract_fields_value_of(
        shared: &Arc<StoreShared>,
        field_list: &Arc<FieldList>,
        data_list: &mut Vec<RecordData>,
        record: Option<&Records>,
    ) -> OdooResult<()> {
        let abstract_fields: Vec<FieldItem> = field_list
            .items_snapshot()
            .into_iter()
            .filter(|field| field.is_abstract())
            .collect();
        Store::add_abstract_fields_value_into(shared, &abstract_fields, data_list, record).await
    }

    /// The body of `_add_abstract_fields_value` over materialized abstract
    /// fields.
    async fn add_abstract_fields_value_into(
        _shared: &Arc<StoreShared>,
        abstract_fields: &[FieldItem],
        data_list: &mut Vec<RecordData>,
        record: Option<&Records>,
    ) -> OdooResult<()> {
        for field in abstract_fields {
            // `with suppress(MissingError):`
            let outcome = Store::abstract_field_entry(field, record).await;
            match outcome {
                Ok(Some(AbstractEntry::Dict(object))) => {
                    data_list.push(RecordData::from_object(object));
                }
                Ok(Some(AbstractEntry::Field { key, value })) => {
                    let mut data = RecordData::new();
                    data.push(&key, value);
                    data_list.push(data);
                }
                Ok(None) => {}
                Err(err) if matches!(err, OdooError::MissingError(_)) => {}
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }

    /// One entry of `_add_abstract_fields_value`: the dict items are appended
    /// as they are (`data_list.append(field)`), the other fields as a
    /// `{field.field_name: field._get_value(record)}` entry — `None` when the
    /// predicate filtered the field out.
    async fn abstract_field_entry(
        field: &FieldItem,
        record: Option<&Records>,
    ) -> OdooResult<Option<AbstractEntry>> {
        if let FieldItem::Dict(object) = field {
            return Ok(Some(AbstractEntry::Dict(object.clone())));
        }
        // `if not field.predicate or field.predicate(record):`
        if let Some(predicate) = field.predicate() {
            let Some(record) = record else {
                return Err(OdooError::internal(
                    "a field predicate needs a record (predicate(None) in Python)",
                ));
            };
            if !predicate.get()(record).await? {
                return Ok(None);
            }
        }
        let value = field.get_value(record).await?;
        Ok(Some(AbstractEntry::Field { key: field.data_key(), value }))
    }

    /// `_get_record_index(model_name, data_list)` (discuss.py:486).
    fn record_index(
        shared: &Arc<StoreShared>,
        model_name: &str,
        data_list: &[RecordData],
    ) -> OdooResult<StoreIndex> {
        let _ = shared;
        // regroup indentifying fields into values as they might be spread
        // accross data_list entries
        let mut values = Object::new();
        for data in data_list {
            for (key, value) in &data.0 {
                if let StoreValue::Value(value) = value {
                    values.insert(key.clone(), value.clone());
                }
            }
        }
        let mut index = Vec::new();
        for i in ids_by_model(model_name) {
            // `assert values.get(i), f"missing id {i} in {model_name}: {values}"`
            let value = values.get(*i).filter(|value| value.is_truthy()).ok_or_else(|| {
                OdooError::internal(format!(
                    "missing id {i} in {model_name}: {}",
                    Value::Object(values.clone())
                ))
            })?;
            index.push(IndexKey::from_value(value)?);
        }
        Ok(StoreIndex(index))
    }

    /// `Store._get_one_id(record, as_thread)` (discuss.py:494).
    pub fn _get_one_id(record: Option<&Records>, as_thread: bool) -> OdooResult<Value> {
        let Some(record) = record.filter(|record| !record.is_empty()) else {
            return Ok(Value::Bool(false)); // `if not record: return False`
        };
        if as_thread {
            let mut id_data = Object::new();
            id_data.insert("id".into(), record.id()?.to_value());
            id_data.insert("model".into(), Value::from(record.model_name()));
            Ok(Value::Object(id_data))
        } else {
            Ok(record.id()?.to_value())
        }
    }
}

/// One entry of `_add_abstract_fields_value`.
enum AbstractEntry {
    Dict(Object),
    Field { key: String, value: StoreValue },
}

/// `_add_values(values, model_name, index)` (discuss.py:420): adds values to
/// the store for a given model name and index.
async fn add_values(
    shared: &Arc<StoreShared>,
    values: RecordData,
    model_name: &str,
    index: &StoreIndex,
) -> OdooResult<()> {
    // `assert key != "_DELETE", f"invalid key {key} in {model_name}: {values}"`
    if values.0.iter().any(|(key, _)| key == "_DELETE") {
        return Err(OdooError::internal(format!(
            "invalid key _DELETE in {model_name}: {values:?}"
        )));
    }
    let mut target = or_insert_data_entry(shared, model_name, index);
    let mut relations: Vec<(String, Relation)> = Vec::new();
    for (key, value) in values.0 {
        match value {
            StoreValue::Relation(relation) => relations.push((key, relation)),
            StoreValue::Value(value) => {
                let converted = match &value {
                    // `odoo.fields.Datetime.to_string(val)`
                    Value::Datetime(_) => {
                        Some(odoo_orm::fields_temporal::datetime_to_string(&value)?)
                    }
                    // `odoo.fields.Date.to_string(val)`
                    Value::Date(_) => Some(odoo_orm::fields_temporal::date_to_string(&value)?),
                    _ => None,
                };
                target.insert(key, converted.unwrap_or(value));
            }
        }
    }
    for (key, relation) in relations {
        relation.add_to_store(shared, &mut target, &key).await?;
    }
    put_data_entry(shared, model_name, index, target);
    Ok(())
}

/// The entry list of a model in the store data, created when missing
/// (the `defaultdict` of `self.data`).
fn data_model_entries<'a>(
    data: &'a mut Vec<(String, Vec<(StoreIndex, Object)>)>,
    model_name: &str,
) -> &'a mut Vec<(StoreIndex, Object)> {
    if let Some(position) = data.iter().position(|(name, _)| name == model_name) {
        return &mut data[position].1;
    }
    data.push((model_name.to_string(), Vec::new()));
    let last = data.len() - 1;
    &mut data[last].1
}

/// The record object of an index in a model entry, created when missing.
fn data_index_entry<'a>(
    entries: &'a mut Vec<(StoreIndex, Object)>,
    index: &StoreIndex,
) -> &'a mut Object {
    if let Some(position) = entries.iter().position(|(entry_index, _)| entry_index == index) {
        return &mut entries[position].1;
    }
    entries.push((index.clone(), Object::new()));
    let last = entries.len() - 1;
    &mut entries[last].1
}

/// `self.data[model_name][index]` — get or create the entry, returning a
/// snapshot of it.
fn or_insert_data_entry(shared: &Arc<StoreShared>, model_name: &str, index: &StoreIndex) -> Object {
    let mut state = shared.lock_state();
    let entries = data_model_entries(&mut state.data, model_name);
    data_index_entry(entries, index).clone()
}

/// Write the entry back (`self.data[model_name][index] = ...`).
fn put_data_entry(shared: &Arc<StoreShared>, model_name: &str, index: &StoreIndex, object: Object) {
    let mut state = shared.lock_state();
    let entries = data_model_entries(&mut state.data, model_name);
    *data_index_entry(entries, index) = object;
}

/// `self.data[model_name][index][key] = value` (the `_DELETE` flag).
fn set_data_key(shared: &Arc<StoreShared>, model_name: &str, index: &StoreIndex, key: &str, value: Value) {
    let mut state = shared.lock_state();
    let entries = data_model_entries(&mut state.data, model_name);
    data_index_entry(entries, index).insert(key.to_string(), value);
}

/// `del self.data[model_name][index][key]`, when present.
fn remove_data_key(shared: &Arc<StoreShared>, model_name: &str, index: &StoreIndex, key: &str) {
    let mut state = shared.lock_state();
    let entries = data_model_entries(&mut state.data, model_name);
    if let Some((_, object)) = entries.iter_mut().find(|(entry_index, _)| entry_index == index) {
        object.shift_remove(key);
    }
}

/// `dict(sorted(record.items()))` — the record object with its keys sorted.
fn sorted_object(object: &Object) -> Object {
    let mut keys: Vec<&String> = object.keys().collect();
    keys.sort();
    keys.into_iter()
        .filter_map(|key| object.get(key).map(|value| (key.clone(), value.clone())))
        .collect()
}

#[cfg(test)]
#[path = "store/tests.rs"]
mod tests;
