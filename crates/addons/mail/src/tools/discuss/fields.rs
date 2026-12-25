//! Port of the field-specification classes of
//! `odoo/addons/mail/tools/discuss.py`: `Store.FieldList` (lines 830-963),
//! `Store.Attr` (572-605), `Store.Relation` (607-709), `Store.One`
//! (711-746) and `Store.Many` (748-828), with the field-spec shapes the
//! `Store.add` methods accept.
//!
//! The Python callables (predicates, `value` functions, `fields` callables,
//! `dynamic_fields`) are async boxed closures in the port — a field read on
//! the records is async — and carry a stable id so `_deep_freeze` can hash
//! them the way Python hashes a function object through its `__code__`.
//!
//! The `Store.FieldList` crosses the dynamic calls as an object token
//! (`FieldList::to_value` / `FieldList::from_value`) over a shared
//! `Arc<std::sync::Mutex<FieldList>>` handle; its methods take `&self` and
//! lock the item list in short sections, so a `_store_*_fields` method may
//! run while the store that handed the list over keeps working.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use odoo::prelude::*;

use odoo_orm::records::Records;

use super::shared::{ids_of_value, recs_eq, ret_to_recs, ret_value};
use super::store::{deep_freeze_value, Frozen, Store, StoreShared, StoreSharedRef};

/// A boxed async function (the Python callables of the module).
pub type BoxedFuture<T> = Pin<Box<dyn Future<Output = OdooResult<T>> + Send>>;

/// A boxed future borrowing its inputs — the shape of the recursion entries
/// (`Store.add_on`, called back from the relations while it runs; an
/// `async fn`'s opaque type would make the recursion cycle at the type
/// level, a concrete `Pin<Box<dyn ...>>` return does not).
pub type BorrowedFuture<'a, T> = Pin<Box<dyn Future<Output = OdooResult<T>> + Send + 'a>>;

/// A callable with a stable identity, for `_deep_freeze` (Python freezes a
/// function object through the hash of its `__code__`).
pub struct Identified<T: ?Sized> {
    id: u64,
    f: Arc<T>,
}

impl<T: ?Sized> Clone for Identified<T> {
    fn clone(&self) -> Self {
        Identified { id: self.id, f: Arc::clone(&self.f) }
    }
}

impl<T: ?Sized> std::fmt::Debug for Identified<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<callable {}>", self.id)
    }
}

impl<T: ?Sized> Identified<T> {
    fn from_arc(f: Arc<T>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Identified { id: NEXT.fetch_add(1, Ordering::Relaxed), f }
    }

    /// The identity the freezing uses.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The wrapped callable.
    pub fn get(&self) -> &T {
        &self.f
    }
}

impl Predicate {
    /// A new predicate (a stable id stands for the Python function object).
    pub fn new(f: impl Fn(&Records) -> BoxedFuture<bool> + Send + Sync + 'static) -> Predicate {
        Identified::from_arc(Arc::new(f))
    }
}

impl ValueFn {
    /// A new `value` callable.
    pub fn new(
        f: impl Fn(Option<&Records>) -> BoxedFuture<Value> + Send + Sync + 'static,
    ) -> ValueFn {
        Identified::from_arc(Arc::new(f))
    }
}

impl FieldFn {
    /// A new `fields` callable.
    pub fn new(
        f: impl Fn(&Arc<FieldList>) -> BoxedFuture<()> + Send + Sync + 'static,
    ) -> FieldFn {
        Identified::from_arc(Arc::new(f))
    }
}

impl DynamicFieldsFn {
    /// A new `dynamic_fields` callable.
    pub fn new(
        f: impl Fn(&Arc<FieldList>, &Records) -> BoxedFuture<()> + Send + Sync + 'static,
    ) -> DynamicFieldsFn {
        Identified::from_arc(Arc::new(f))
    }
}

/// The `predicate` of `Store.Attr` (`predicate=lambda record: ...`): a bool
/// function of the record. The port's predicates are async, a predicate may
/// read fields.
pub type Predicate = Identified<dyn Fn(&Records) -> BoxedFuture<bool> + Send + Sync>;

/// The `value` callable of `Store.Attr` (`value=lambda record: ...`): called
/// without argument for the global values, with the record otherwise.
pub type ValueFn = Identified<dyn Fn(Option<&Records>) -> BoxedFuture<Value> + Send + Sync>;

/// The `fields` callable of `Store.add` (`fields=lambda res: ...`).
pub type FieldFn = Identified<dyn Fn(&Arc<FieldList>) -> BoxedFuture<()> + Send + Sync>;

/// The `dynamic_fields` callable of `Store.Relation` (`(res, record)`).
pub type DynamicFieldsFn =
    Identified<dyn Fn(&Arc<FieldList>, &Records) -> BoxedFuture<()> + Send + Sync>;

/// `NO_VALUE` (discuss.py:177) — the missing-value sentinel of `Store.Attr`.
/// The Python sentinel object is the `NoValue` variant here.
#[derive(Clone, Debug, Default)]
pub enum AttrValue {
    /// `value is NO_VALUE`.
    #[default]
    NoValue,
    /// A static value.
    Static(Value),
    /// A `Store.Relation` passed as the value (the record data the store
    /// feeds back through `_add_values`). The relation is boxed: an
    /// `AttrValue` lives inside the relation's `value`.
    Relation(Box<Relation>),
    /// A callable (`value=lambda ...`).
    Fn(ValueFn),
}

/// The kind of `Store.Relation` (the Python subclasses `Relation` / `One` /
/// `Many`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationKind {
    Relation,
    One,
    Many,
}

/// The `dynamic_fields` parameter of `Store.Relation`: a `_store_*_fields`
/// method name on the calling record, or a callable taking the field list
/// and the record.
#[derive(Clone, Debug)]
pub enum DynamicFields {
    Method(String),
    Fn(DynamicFieldsFn),
}

/// The first argument of `Store.One` / `Store.Many` / `Store.Relation`: a
/// field name or the records themselves (the Python
/// `records_or_field_name`).
#[derive(Clone)]
pub enum RelationTarget {
    FieldName(String),
    Records(Records),
    /// The falsy first argument, with an explicit `value`.
    Empty,
}

/// The keyword parameters of `Store.One` / `Store.Many` / `Store.Relation`
/// (`as_thread`, `dynamic_fields`, `fields_params`, `only_data`,
/// `predicate`, `sudo`, `value` — plus the `Many`-only `mode` / `sort` and
/// the `FieldList.append` `internal` flag).
#[derive(Clone, Default)]
pub struct RelationParams {
    /// `mode` of `Store.Many`: "REPLACE" (default), "ADD" or "DELETE".
    pub mode: Option<String>,
    /// `sort` of `Store.Many`.
    pub sort: Option<String>,
    pub as_thread: bool,
    pub dynamic_fields: Option<DynamicFields>,
    pub fields_params: Option<Object>,
    pub only_data: bool,
    pub predicate: Option<Predicate>,
    pub sudo: bool,
    pub value: AttrValue,
    /// The `internal` flag of the `FieldList.append` that registers the
    /// relation.
    pub internal: bool,
}

/// One record's data: the key/value pairs a record contributes to the store
/// (the Python dicts of `data_list`, whose values may be `Store.Relation`
/// objects).
#[derive(Clone, Debug, Default)]
pub struct RecordData(pub Vec<(String, StoreValue)>);

/// A value of a [`RecordData`]: a plain `Value` or a `Store.Relation`.
#[derive(Clone, Debug)]
pub enum StoreValue {
    Value(Value),
    Relation(Relation),
}

impl RecordData {
    pub fn new() -> RecordData {
        RecordData(Vec::new())
    }

    /// The plain-dict form (the Python `{"id": ..., "model": ...}` id data).
    pub fn from_object(object: Object) -> RecordData {
        RecordData(
            object
                .into_iter()
                .map(|(key, value)| (key, StoreValue::Value(value)))
                .collect(),
        )
    }

    /// The plain values as an `Object` (the relation entries are skipped).
    pub fn to_object(&self) -> Object {
        self.0
            .iter()
            .filter_map(|(key, value)| match value {
                StoreValue::Value(value) => Some((key.clone(), value.clone())),
                StoreValue::Relation(_) => None,
            })
            .collect()
    }

    pub fn push(&mut self, key: &str, value: StoreValue) {
        self.0.push((key.to_string(), value));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The frozen identity of the data (`_deep_freeze` of the Python dict).
    pub(super) fn freeze(&self) -> Frozen {
        Frozen::List(
            self.0
                .iter()
                .map(|(key, value)| {
                    let value = match value {
                        StoreValue::Value(value) => deep_freeze_value(value),
                        StoreValue::Relation(relation) => Frozen::Object(relation.object_id()),
                    };
                    Frozen::Tuple(vec![Frozen::Str(key.clone()), value])
                })
                .collect(),
        )
    }
}

/// The `fields` parameter of `Store.add` / `Store.add_model_values` / the
/// relations: a `_store_*_fields` method name, a callable, a list of field
/// names, a mapping of field names to static values, the pre-built data of a
/// record, or an already formatted `Store.FieldList`.
#[derive(Clone, Debug)]
pub enum Fields {
    Method(String),
    Fn(FieldFn),
    List(Vec<FieldItem>),
    Dict(Object),
    /// The per-record data the store passes back — the Python dicts carry
    /// relation objects as values, so they cross as [`RecordData`].
    Data(RecordData),
    FieldList(Arc<FieldList>),
}

impl Fields {
    /// `if not values` (discuss.py:296): a callable or method spec is truthy,
    /// the collection specs follow their length.
    pub fn is_empty(&self) -> bool {
        match self {
            Fields::Method(_) | Fields::Fn(_) => false,
            Fields::List(items) => items.is_empty(),
            Fields::Dict(object) => object.is_empty(),
            Fields::Data(data) => data.is_empty(),
            Fields::FieldList(field_list) => field_list.items_snapshot().is_empty(),
        }
    }

    /// The frozen identity of the spec (`_deep_freeze`).
    pub(super) fn identity(&self) -> OdooResult<Frozen> {
        match self {
            Fields::Method(name) => Ok(Frozen::Str(name.clone())),
            Fields::Fn(f) => Ok(Frozen::Code(f.id())),
            Fields::List(items) => Ok(Frozen::List(
                items.iter().map(freeze_field_item).collect::<OdooResult<Vec<_>>>()?,
            )),
            Fields::Dict(object) => Ok(deep_freeze_value(&Value::Object(object.clone()))),
            Fields::Data(data) => Ok(data.freeze()),
            Fields::FieldList(field_list) => field_list.identity(),
        }
    }
}

/// One item of a `Store.FieldList`: a plain field name, an `Attr`, a
/// relation (`Store.One` / `Store.Many`), or a raw dict appended by a field
/// callable.
#[derive(Clone, Debug)]
pub enum FieldItem {
    Name(String),
    Attr(Attr),
    Relation(Relation),
    Dict(Object),
}

impl FieldItem {
    /// `isinstance(field, (dict, Store.Attr))` (discuss.py:465) — the
    /// relation subclasses count as `Attr`.
    pub fn is_abstract(&self) -> bool {
        matches!(self, FieldItem::Attr(_) | FieldItem::Relation(_) | FieldItem::Dict(_))
    }

    /// The `field_name` the item contributes to the data entry
    /// (`{field.field_name: ...}`). A relation built from records has none —
    /// the Python `None` key is written as `"null"`, its JSON form.
    pub fn data_key(&self) -> String {
        match self {
            FieldItem::Name(name) => name.clone(),
            FieldItem::Attr(attr) => attr.field_name.clone().unwrap_or_else(|| "null".to_string()),
            FieldItem::Relation(relation) => {
                relation.field_name.clone().unwrap_or_else(|| "null".to_string())
            }
            FieldItem::Dict(_) => "null".to_string(),
        }
    }

    /// The `predicate` of the item, when it is an `Attr` or a relation.
    pub fn predicate(&self) -> Option<&Predicate> {
        match self {
            FieldItem::Attr(attr) => attr.predicate.as_ref(),
            FieldItem::Relation(relation) => relation.predicate.as_ref(),
            _ => None,
        }
    }

    /// The identity of the item (`_deep_freeze`), the key
    /// `get_val_by_field_by_store_by_record` indexes the values by.
    pub fn identity(&self) -> OdooResult<Frozen> {
        freeze_field_item(self)
    }

    /// `field._get_value(record)` of the item.
    pub async fn get_value(&self, record: Option<&Records>) -> OdooResult<StoreValue> {
        match self {
            FieldItem::Attr(attr) => attr.get_value(record).await,
            FieldItem::Relation(relation) => relation.get_value(record).await,
            FieldItem::Name(_) | FieldItem::Dict(_) => Ok(StoreValue::Value(Value::Null)),
        }
    }
}

fn freeze_field_item(item: &FieldItem) -> OdooResult<Frozen> {
    match item {
        FieldItem::Name(name) => Ok(Frozen::Str(name.clone())),
        FieldItem::Attr(attr) => Ok(attr.identity()),
        FieldItem::Relation(relation) => relation.identity(),
        FieldItem::Dict(object) => Ok(deep_freeze_value(&Value::Object(object.clone()))),
    }
}

/// `Store.Attr` (discuss.py:572): attribute to be added for each record. The
/// value can be a static value or a function to compute the value, receiving
/// the record as argument.
///
/// Use case: to add a value when it does not come directly from a field.
/// Note: when a static value is given to a recordset, the same value is set
/// on all records.
#[derive(Clone, Debug)]
pub struct Attr {
    /// The store that owns the attr (`self.store`) — the Python attribute is
    /// kept for fidelity; the port's attr machinery reads the store through
    /// the field list instead.
    #[allow(dead_code)]
    pub(crate) store: StoreSharedRef,
    /// The field name (`self.field_name`).
    pub field_name: Option<String>,
    /// The predicate (`self.predicate`).
    pub predicate: Option<Predicate>,
    /// Whether the field is read in sudo (`self.sudo`).
    pub sudo: bool,
    /// The value (`self.value`).
    pub value: AttrValue,
    /// The object identity, for the `get_val_by_field_by_store_by_record`
    /// keys (the Python dict keys are the attr objects).
    id: u64,
}

impl Attr {
    pub fn new(
        shared: &Arc<StoreShared>,
        field_name: Option<String>,
        value: AttrValue,
        predicate: Option<Predicate>,
        sudo: bool,
    ) -> Attr {
        Attr {
            store: Arc::downgrade(shared),
            field_name,
            predicate,
            sudo,
            value,
            id: next_object_id(),
        }
    }

    /// The object id of the attr.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// `Attr._get_value(record)` (discuss.py:587).
    pub async fn get_value(&self, record: Option<&Records>) -> OdooResult<StoreValue> {
        if matches!(self.value, AttrValue::NoValue) {
            if let (Some(record), Some(field_name)) = (record, self.field_name.as_deref()) {
                // `self.field_name in record._fields`
                if record.class().get_field(field_name).is_ok() {
                    let target = if self.sudo { record.sudo(true) } else { record.clone() };
                    return Ok(StoreValue::Value(target.get(field_name).await?));
                }
            }
        }
        match &self.value {
            AttrValue::Fn(f) => Ok(StoreValue::Value(f.get()(record).await?)),
            AttrValue::NoValue => Ok(StoreValue::Value(Value::Null)),
            AttrValue::Static(value) => Ok(StoreValue::Value(value.clone())),
            AttrValue::Relation(relation) => Ok(StoreValue::Relation((**relation).clone())),
        }
    }

    /// `Attr._identity()` (discuss.py:598): the class name, the field name,
    /// the predicate, `sudo` and the value.
    pub fn identity(&self) -> Frozen {
        Frozen::Tuple(vec![
            Frozen::Str("Attr".to_string()),
            match &self.field_name {
                Some(name) => Frozen::Str(name.clone()),
                None => Frozen::Null,
            },
            match &self.predicate {
                Some(predicate) => Frozen::Code(predicate.id()),
                None => Frozen::Null,
            },
            Frozen::Bool(self.sudo),
            freeze_attr_value(&self.value),
        ])
    }
}

/// `_deep_freeze(self.value)` of an attr value.
pub(super) fn freeze_attr_value(value: &AttrValue) -> Frozen {
    match value {
        AttrValue::NoValue => Frozen::Null,
        AttrValue::Static(value) => deep_freeze_value(value),
        AttrValue::Relation(relation) => Frozen::Object(relation.object_id()),
        AttrValue::Fn(f) => Frozen::Code(f.id()),
    }
}

fn freeze_dynamic_fields(dynamic_fields: &Option<DynamicFields>) -> Frozen {
    match dynamic_fields {
        None => Frozen::Null,
        Some(DynamicFields::Method(name)) => Frozen::Str(name.clone()),
        Some(DynamicFields::Fn(f)) => Frozen::Code(f.id()),
    }
}

/// The intermediate `records` of `Relation._get_value` (the Python variable
/// holds `None`, a recordset, or any static value there).
pub enum RelationRecords {
    None,
    Value(Value),
    /// The Python value is a `Store.Relation` object (an unreachable shape in
    /// tree, carried for fidelity).
    Relation(Relation),
    Records(Records),
}

/// `Store.Relation` (discuss.py:607) and its subclasses `Store.One`
/// (discuss.py:711) and `Store.Many` (discuss.py:748): flags a record or
/// field name to be added to the store in a relation.
#[derive(Clone, Debug)]
pub struct Relation {
    /// The Python class (`Relation` / `One` / `Many`) — the identity and the
    /// `_add_to_store` dispatch follow it.
    pub kind: RelationKind,
    /// The store that owns the relation (`self.store`).
    pub(crate) store: StoreSharedRef,
    /// The field name, when the relation was built for a field
    /// (`records_or_field_name` being a string).
    pub field_name: Option<String>,
    /// The records of the relation, when it was built for records.
    pub records: Option<Records>,
    pub as_thread: bool,
    /// The dynamic fields (`self.dynamic_fields`).
    pub dynamic_fields: Option<DynamicFields>,
    /// The fields spec (`self.fields`), formatted early when built for
    /// records.
    pub fields: Fields,
    pub fields_params: Option<Object>,
    pub only_data: bool,
    pub predicate: Option<Predicate>,
    pub sudo: bool,
    pub value: AttrValue,
    /// `mode` of `Store.Many` ("REPLACE", "ADD" or "DELETE").
    pub mode: String,
    /// `sort` of `Store.Many` — reset once the records were sorted.
    pub sort: Option<String>,
    /// The object identity (the Python object hash).
    id: u64,
}

impl Relation {
    /// `Store.Relation.__init__` / `Store.One.__init__` / `Store.Many.__init__`.
    pub async fn new(
        shared: &Arc<StoreShared>,
        kind: RelationKind,
        target: RelationTarget,
        fields: Fields,
        params: &RelationParams,
    ) -> OdooResult<Relation> {
        let mut mode = params.mode.clone();
        let mut sort = params.sort.clone();
        if kind != RelationKind::Many {
            // `mode` / `sort` only exist on Store.Many
            mode = None;
            sort = None;
        }
        let relation = Relation::from_parts(
            Arc::clone(shared),
            kind,
            target,
            fields,
            RelationParams {
                mode,
                sort,
                as_thread: params.as_thread,
                dynamic_fields: params.dynamic_fields.clone(),
                fields_params: params.fields_params.clone(),
                only_data: params.only_data,
                predicate: params.predicate.clone(),
                sudo: params.sudo,
                value: params.value.clone(),
                internal: params.internal,
            },
        )
        .await?;
        if kind == RelationKind::One {
            // `assert not self.records or len(self.records) == 1`
            let len = relation.records.as_ref().map(Records::len).unwrap_or(0);
            if len > 1 {
                return Err(OdooError::internal(format!(
                    "One received {}",
                    relation.records.as_ref().expect("records above")
                )));
            }
        }
        Ok(relation)
    }

    /// The shared body of the relation constructors (discuss.py:610-649).
    async fn from_parts(
        shared: Arc<StoreShared>,
        kind: RelationKind,
        target: RelationTarget,
        fields: Fields,
        params: RelationParams,
    ) -> OdooResult<Relation> {
        let (field_name, records) = match target {
            RelationTarget::FieldName(name) => (Some(name), None),
            RelationTarget::Records(records) => (None, Some(records)),
            RelationTarget::Empty => (None, None),
        };
        let mut relation = Relation {
            kind,
            store: Arc::downgrade(&shared),
            field_name,
            records: records.clone(),
            as_thread: params.as_thread,
            dynamic_fields: params.dynamic_fields.clone(),
            fields: fields.clone(),
            fields_params: params.fields_params.clone(),
            only_data: params.only_data,
            predicate: params.predicate.clone(),
            sudo: params.sudo,
            value: params.value.clone(),
            mode: params.mode.clone().unwrap_or_else(|| "REPLACE".to_string()),
            sort: params.sort.clone(),
            id: next_object_id(),
        };
        // `assert self.records is None or dynamic_fields is None`
        if relation.records.is_some() && relation.dynamic_fields.is_some() {
            return Err(OdooError::internal(format!(
                "dynamic_fields can only be set when field name is provided, not records. \
                 Records: {}, dynamic_fields: {:?}",
                relation.records.as_ref().expect("records above"),
                relation.dynamic_fields
            )));
        }
        // format fields early to ensure the final shape is used for identity
        // whenever possible (`if self.records:` — a non-empty recordset)
        if let Some(records) = relation.records.as_ref().filter(|records| !records.is_empty()) {
            let formatted =
                Store::format_fields(&shared, relation.fields.clone(), Some(records), relation.fields_params.as_ref())
                    .await?;
            relation.fields = Fields::FieldList(formatted);
            relation.fields_params = None;
        }
        Ok(relation)
    }

    /// The object id of the relation.
    pub fn object_id(&self) -> u64 {
        self.id
    }

    /// The Python class name of the relation.
    pub fn class_name(&self) -> &'static str {
        match self.kind {
            RelationKind::Relation => "Relation",
            RelationKind::One => "One",
            RelationKind::Many => "Many",
        }
    }

    fn store_handle(&self) -> OdooResult<Arc<StoreShared>> {
        self.store.upgrade().ok_or_else(|| {
            OdooError::internal("the store of the relation is gone (dropped handle)")
        })
    }

    /// The `Attr` part of the value machinery, with the relational field
    /// values rebuilt as recordsets on their comodel (the Python field read
    /// returns a recordset there).
    async fn attr_value_raw(&self, record: Option<&Records>) -> OdooResult<RelationRecords> {
        if matches!(self.value, AttrValue::NoValue) {
            if let (Some(record), Some(field_name)) = (record, self.field_name.as_deref()) {
                if let Ok(field) = record.class().get_field(field_name) {
                    let target = if self.sudo { record.sudo(true) } else { record.clone() };
                    let value = target.get(field_name).await?;
                    if let Some(comodel) = field.comodel() {
                        let ids = ids_of_value(&value)?;
                        return Ok(RelationRecords::Records(
                            record.env().model(comodel).browse(ids),
                        ));
                    }
                    return Ok(RelationRecords::Value(value));
                }
            }
        }
        match &self.value {
            AttrValue::Fn(f) => Ok(RelationRecords::Value(f.get()(record).await?)),
            AttrValue::NoValue => Ok(RelationRecords::None),
            AttrValue::Static(value) => Ok(RelationRecords::Value(value.clone())),
            AttrValue::Relation(relation) => {
                Ok(RelationRecords::Relation((**relation).clone()))
            }
        }
    }

    /// `Relation._get_value(record)` (discuss.py:651).
    pub async fn get_value(&self, record: Option<&Records>) -> OdooResult<StoreValue> {
        let mut records = self.attr_value_raw(record).await?;
        // `if records is None and self.value is NO_VALUE:` — the thread
        // fallback of the record
        let needs_thread_fallback = matches!(records, RelationRecords::None)
            && matches!(self.value, AttrValue::NoValue)
            && self.field_name.as_deref() == Some("thread");
        if needs_thread_fallback {
            let Some(record) = record else {
                // Python: `record._fields` on `None` — an AttributeError
                return Err(OdooError::internal(
                    "'NoneType' object has no attribute '_fields' (thread fallback of Relation._get_value)",
                ));
            };
            // `self.field_name == "thread" and "thread" not in record._fields:`
            if record.class().get_field("thread").is_err() {
                let res_model_field = if record.class().get_field("res_model").is_ok() {
                    "res_model"
                } else {
                    "model"
                };
                let res_model = record.get(res_model_field).await?;
                if res_model.is_truthy() {
                    let res_id = record.get("res_id").await?;
                    if res_id.is_truthy() {
                        let model = res_model.as_str().ok_or_else(|| {
                            OdooError::internal(format!(
                                "the {res_model_field} of {record} is not a model name: {res_model}",
                            ))
                        })?;
                        let ids = ids_of_value(&res_id)?;
                        records = RelationRecords::Records(record.env().model(model).browse(ids));
                    }
                }
            }
        }
        let copied = self.copy_with_records(records, record).await?;
        Ok(StoreValue::Relation(copied))
    }

    /// `Relation._copy_with_records(records, calling_record)` (discuss.py:660):
    /// returns a new relation with the given records instead of the field
    /// name.
    pub async fn copy_with_records(
        &self,
        records: RelationRecords,
        calling_record: Option<&Records>,
    ) -> OdooResult<Relation> {
        // `assert self.field_name and self.records is None`
        if self.field_name.is_none() || self.records.is_some() {
            return Err(OdooError::internal(format!(
                "_copy_with_records expects a field-name relation, got {}",
                self.class_name(),
            )));
        }
        // `assert not self.dynamic_fields or calling_record`
        if self.dynamic_fields.is_some() && calling_record.is_none() {
            return Err(OdooError::internal(
                "_copy_with_records needs the calling record for dynamic_fields",
            ));
        }
        // `is_fake_field = self.value is not NO_VALUE and not isinstance(records, models.Model)`
        let is_fake_field =
            !matches!(self.value, AttrValue::NoValue) && !matches!(records, RelationRecords::Records(_));
        // `if not is_fake_field and records:` — a non-empty recordset formats
        // its fields; anything else avoids calling field methods (which
        // potentially does queries): `field_list = []`
        let fields = match (&records, is_fake_field) {
            (RelationRecords::Records(target), false) if !target.is_empty() => {
                let shared = self.store_handle()?;
                let field_list =
                    Store::format_fields(&shared, self.fields.clone(), Some(target), self.fields_params.as_ref()).await?;
                if let Some(dynamic_fields) = &self.dynamic_fields {
                    let calling_record = calling_record.expect("checked above");
                    match dynamic_fields {
                        DynamicFields::Method(method_name)
                            if Store::_get_fields_method(Some(calling_record), method_name) =>
                        {
                            // getattr: only allowed on recordsets for methods
                            // starting with _store_ and ending with _fields
                            let token = FieldList::to_value(&field_list);
                            calling_record.call(method_name, &[token], &Object::new()).await?;
                        }
                        DynamicFields::Fn(f) => {
                            f.get()(&field_list, calling_record).await?;
                        }
                        other => {
                            return Err(OdooError::internal(format!(
                                "unexpected dynamic_fields format: '{other:?}'"
                            )))
                        }
                    }
                }
                Fields::FieldList(field_list)
            }
            _ => Fields::List(Vec::new()),
        };
        let value = if is_fake_field {
            match &records {
                RelationRecords::Value(value) => AttrValue::Static(value.clone()),
                RelationRecords::Relation(relation) => {
                    AttrValue::Relation(Box::new(relation.clone()))
                }
                _ => AttrValue::NoValue,
            }
        } else {
            AttrValue::NoValue
        };
        let target = match (&records, is_fake_field) {
            (RelationRecords::Records(target), false) => RelationTarget::Records(target.clone()),
            _ => RelationTarget::Empty,
        };
        Relation::from_parts(
            self.store_handle()?,
            self.kind,
            target,
            fields,
            RelationParams {
                mode: Some(self.mode.clone()),
                sort: self.sort.clone(),
                as_thread: self.as_thread,
                dynamic_fields: None, // consumed above
                fields_params: self.fields_params.clone(),
                only_data: self.only_data,
                predicate: self.predicate.clone(),
                sudo: self.sudo,
                value,
                internal: false,
            },
        )
        .await
    }

    /// `Relation._add_to_store(store, target, key)` (discuss.py:690): add the
    /// current relation to the given store at `target[key]`.
    ///
    /// Don't explicitly add the target records to the store if there are no
    /// fields to add for them to avoid top-level records with only ids. This
    /// prevents duplication as the ids are already sent through the relation
    /// itself if necessary.
    pub async fn add_to_store(
        &self,
        shared: &Arc<StoreShared>,
        target: &mut Object,
        key: &str,
    ) -> OdooResult<()> {
        match self.kind {
            RelationKind::Relation => self.relation_add_to_store(shared, target, key).await,
            RelationKind::One => self.one_add_to_store(shared, target, key).await,
            RelationKind::Many => self.many_add_to_store(shared, target, key).await,
        }
    }

    /// The `Relation._add_to_store` body.
    async fn relation_add_to_store(
        &self,
        shared: &Arc<StoreShared>,
        _target: &mut Object,
        _key: &str,
    ) -> OdooResult<()> {
        // The relation re-enters the store (`store.add(...)`); `add_on`
        // returns a concrete boxed future, so the recursion does not cycle at
        // the type level.
        Store::add_on(shared, self.records.as_ref(), self.fields.clone(), self.as_thread, None, true)
            .await?;
        Ok(())
    }

    /// `One._add_to_store` (discuss.py:743).
    async fn one_add_to_store(
        &self,
        shared: &Arc<StoreShared>,
        target: &mut Object,
        key: &str,
    ) -> OdooResult<()> {
        self.relation_add_to_store(shared, target, key).await?;
        if !self.only_data {
            target.insert(key.to_string(), Store::_get_one_id(self.records.as_ref(), self.as_thread)?);
        }
        Ok(())
    }

    /// `Many._add_to_store` (discuss.py:792).
    async fn many_add_to_store(
        &self,
        shared: &Arc<StoreShared>,
        target: &mut Object,
        key: &str,
    ) -> OdooResult<()> {
        // `_sort_records` mutates the relation in Python; the port sorts a
        // copy (the relation added to the data is a per-operation copy).
        let mut this = self.clone();
        this.sort_records().await?;
        this.relation_add_to_store(shared, target, key).await?;
        // `self.value is not NO_VALUE or self.records or self.mode == "REPLACE"`
        let has_something_to_write = !matches!(this.value, AttrValue::NoValue)
            || this.records.as_ref().is_some_and(|records| !records.is_empty())
            || this.mode == "REPLACE";
        if !this.only_data && has_something_to_write {
            let rel_val = this.get_id().await?;
            if this.mode == "REPLACE" || !target.contains_key(key) {
                target.insert(key.to_string(), rel_val);
                return Ok(());
            }
            let existing = target.get(key).cloned().unwrap_or(Value::Null);
            // `if target[key] and not isinstance(target[key][0], tuple):
            //     target[key] = [("REPLACE", target[key])]`
            // `target[key] += rel_val` — the list concatenation
            let mut combined: Vec<Value> = if existing.is_truthy() {
                match existing.as_slice() {
                    Some(items) => {
                        let first_is_tuple = items
                            .first()
                            .is_some_and(|first| matches!(first, Value::Tuple(_)));
                        if first_is_tuple {
                            items.to_vec()
                        } else {
                            vec![Value::Tuple(vec![Value::from("REPLACE"), existing.clone()])]
                        }
                    }
                    // Python: `target[key][0]` on a non-list — a TypeError
                    None => {
                        return Err(OdooError::internal(
                            "'int' object is not subscriptable (target[key] of Many._add_to_store)",
                        ))
                    }
                }
            } else {
                // Python: `target[key] += rel_val` on a falsy value — a
                // TypeError as well
                return Err(OdooError::internal(
                    "unsupported operand type(s) for += (target[key] of Many._add_to_store)",
                ));
            };
            combined.extend(
                rel_val.as_slice().ok_or_else(|| {
                    OdooError::internal(
                        "unsupported operand type(s) for += (rel_val of Many._add_to_store)",
                    )
                })?
                .iter()
                .cloned(),
            );
            target.insert(key.to_string(), Value::Array(combined));
        }
        Ok(())
    }

    /// `Many._get_id()`: return the ids that can be used to insert the
    /// current relation in the store.
    async fn get_id(&mut self) -> OdooResult<Value> {
        match &self.value {
            AttrValue::Static(value) => return Ok(self.prepend_mode(value.clone())),
            AttrValue::Relation(_) | AttrValue::Fn(_) => {
                return Err(OdooError::internal(
                    "a Store.Many value must be a static value (the Python object would not serialize)",
                ))
            }
            AttrValue::NoValue => {}
        }
        self.sort_records().await?;
        let Some(records) = &self.records else {
            // Python: `for record in self.records` on `None` — a TypeError
            return Err(OdooError::internal(
                "'NoneType' object is not iterable (records of Many._get_id)",
            ));
        };
        let mut res = Vec::with_capacity(records.len());
        for record in records.iter() {
            res.push(Store::_get_one_id(Some(&record), self.as_thread)?);
        }
        Ok(self.prepend_mode(Value::from_vec(res)))
    }

    /// `Many._prepend_mode(res)`: wrap the ids for the ADD / DELETE modes.
    fn prepend_mode(&self, res: Value) -> Value {
        match self.mode.as_str() {
            "ADD" => Value::Array(vec![Value::Tuple(vec![Value::from("ADD"), res])]),
            "DELETE" => Value::Array(vec![Value::Tuple(vec![Value::from("DELETE"), res])]),
            _ => res,
        }
    }

    /// `Many._sort_records()` (discuss.py:822).
    async fn sort_records(&mut self) -> OdooResult<()> {
        if let Some(sort) = self.sort.clone() {
            let Some(records) = &self.records else {
                // Python: `self.records.sorted(...)` on `None`
                return Err(OdooError::internal(
                    "'NoneType' object has no attribute 'sorted' (records of Many._sort_records)",
                ));
            };
            self.records = Some(records.sorted(Some(&sort), false).await?);
            self.sort = None;
        }
        Ok(())
    }

    /// `Relation._identity()` / `Many._identity()` (discuss.py:699, 827).
    pub fn identity(&self) -> OdooResult<Frozen> {
        let mut parts = vec![
            Frozen::Str(self.class_name().to_string()),
            match &self.field_name {
                Some(name) => Frozen::Str(name.clone()),
                None => Frozen::Null,
            },
            match &self.predicate {
                Some(predicate) => Frozen::Code(predicate.id()),
                None => Frozen::Null,
            },
            Frozen::Bool(self.sudo),
            freeze_attr_value(&self.value),
            // `self.records.env if self.records else None`
            match &self.records {
                Some(records) => super::store::frozen_env(records.env()),
                None => Frozen::Null,
            },
            match &self.records {
                Some(records) => super::store::frozen_records(records),
                None => Frozen::Null,
            },
            Frozen::Bool(self.as_thread),
            freeze_dynamic_fields(&self.dynamic_fields),
            self.fields.identity()?,
            match &self.fields_params {
                Some(params) => deep_freeze_value(&Value::Object(params.clone())),
                None => Frozen::Null,
            },
            Frozen::Bool(self.only_data),
        ];
        if self.kind == RelationKind::Many {
            parts.push(Frozen::Str(self.mode.clone()));
            parts.push(match &self.sort {
                Some(sort) => Frozen::Str(sort.clone()),
                None => Frozen::Null,
            });
        }
        Ok(Frozen::Tuple(parts))
    }
}

fn next_object_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// `Store.FieldList` (discuss.py:830): helper to provide short syntax for
/// building a list of field definitions for a specific store.add call (with
/// given records and target).
pub struct FieldList {
    /// The store the field list applies to (`self.store`, a weak handle on
    /// the shared parts).
    pub(crate) store: StoreSharedRef,
    /// Records for which the field list will apply. Useful to pre-compute
    /// values in batch (`self.records`).
    pub records: Option<Records>,
    /// The items (`UserList.data`).
    items: Mutex<Vec<FieldItem>>,
    /// The field list of the internal store (`self._internal_field_list`).
    pub internal_field_list: Option<Arc<FieldList>>,
}

impl FieldList {
    /// `Store.FieldList(store, records)` (discuss.py:834).
    pub fn new(shared: &Arc<StoreShared>, records: Option<&Records>) -> Arc<FieldList> {
        let internal_field_list = shared.internal_store().map(|internal| {
            let internal_shared = internal.shared.clone();
            FieldList::new(&internal_shared, records)
        });
        Arc::new(FieldList {
            store: Arc::downgrade(shared),
            records: records.cloned(),
            items: Mutex::new(Vec::new()),
            internal_field_list,
        })
    }

    /// The shared parts of the owning store.
    pub(crate) fn shared_handle(&self) -> OdooResult<Arc<StoreShared>> {
        self.store.upgrade().ok_or_else(|| {
            OdooError::internal("the store of the field list is gone (dropped handle)")
        })
    }

    /// The identity pointer of the owning store — the Python dict keys the
    /// `get_val_by_field_by_store_by_record` result indexes the values by
    /// are the `Store` objects.
    pub(crate) fn store_handle_ptr(&self) -> OdooResult<usize> {
        Ok(Arc::as_ptr(&self.shared_handle()?) as usize)
    }

    /// `FieldList::to_value(field_list)`: the object token a dynamic call
    /// carries instead of the Python `Store.FieldList` object.
    pub fn to_value(field_list: &Arc<FieldList>) -> Value {
        odoo::tokens::to_token_shared(field_list.clone())
    }

    /// `FieldList::from_value(value)`: the field list of a token value,
    /// `None` when the value is no token, its object was swept, or it is no
    /// `FieldList`.
    pub fn from_value(value: &Value) -> Option<Arc<FieldList>> {
        odoo::tokens::from_token::<FieldList>(value)
    }

    /// The items of the field list (a snapshot).
    pub(crate) fn items_snapshot(&self) -> Vec<FieldItem> {
        self.items.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// `target` (discuss.py:843): Store.Target of the field list. Useful to
    /// adapt fields depending on the receivers.
    pub fn target(&self) -> OdooResult<super::store::Target> {
        Ok(self.shared_handle()?.target.clone())
    }

    /// Push an item directly (the `internal=False` side of `append`, used by
    /// `Store._format_fields`).
    pub fn push_item_now(&self, field: FieldItem) {
        self.items.lock().unwrap_or_else(|e| e.into_inner()).push(field);
    }

    /// `append(field, *, internal=False)` (discuss.py:848).
    pub async fn append(&self, field: FieldItem, internal: bool) -> OdooResult<()> {
        if !internal || self.is_for_internal_users().await? {
            self.push_item_now(field);
        } else if let Some(internal_field_list) = &self.internal_field_list {
            // the recursion into the internal field list needs boxing
            Box::pin(internal_field_list.append(field, internal)).await?;
        }
        Ok(())
    }

    /// `extend(fields, *, internal=False)` (discuss.py:854).
    pub async fn extend(&self, fields: impl IntoIterator<Item = FieldItem>, internal: bool) -> OdooResult<()> {
        for field in fields {
            self.append(field, internal).await?;
        }
        Ok(())
    }

    /// `attr(field_name, value=NO_VALUE, *, predicate=None, sudo=False,
    /// internal=False)` (discuss.py:860): add an attribute to the field list.
    pub async fn attr(
        &self,
        field_name: &str,
        value: AttrValue,
        predicate: Option<Predicate>,
        sudo: bool,
        internal: bool,
    ) -> OdooResult<()> {
        if self.records.is_some()
            && matches!(value, AttrValue::NoValue)
            && predicate.is_none()
            && !sudo
        {
            self.append(FieldItem::Name(field_name.to_string()), internal).await?;
        } else {
            let shared = self.shared_handle()?;
            self.append(
                FieldItem::Attr(Attr::new(&shared, Some(field_name.to_string()), value, predicate, sudo)),
                internal,
            )
            .await?;
        }
        Ok(())
    }

    /// `from_method(method_name, *, internal=False, **fields_params)`
    /// (discuss.py:870): add fields coming from a method on the records to
    /// the field list. Takes the handle: the method receives the field list
    /// as a token.
    pub async fn from_method(
        field_list: &Arc<FieldList>,
        method_name: &str,
        internal: bool,
        fields_params: Object,
    ) -> OdooResult<()> {
        if !Store::_get_fields_method(field_list.records.as_ref(), method_name) {
            return Err(OdooError::internal(format!(
                "unexpected method name format: '{method_name}' for records: '{}'",
                display_records(&field_list.records),
            )));
        }
        let records = field_list.records.clone();
        let target = if !internal || self_is_for_internal_users(field_list).await? {
            Some(field_list.clone())
        } else {
            field_list.internal_field_list.clone()
        };
        if let Some(target) = target {
            let records = records.expect("a method name requires records");
            let token = FieldList::to_value(&target);
            records.call(method_name, &[token], &fields_params).await?;
        }
        Ok(())
    }

    /// `one(record_or_field_name, fields, /, *args, internal=False,
    /// **kwargs)` (discuss.py:882): add a x2one relation to the field list.
    /// The `*args` of the Python signature have no call in tree; the keyword
    /// arguments are the [`RelationParams`].
    pub async fn one(
        &self,
        record_or_field_name: RelationTarget,
        fields: Fields,
        params: RelationParams,
    ) -> OdooResult<()> {
        let shared = self.shared_handle()?;
        let relation =
            Relation::new(&shared, RelationKind::One, record_or_field_name, fields, &params).await?;
        self.append(FieldItem::Relation(relation), params.internal).await
    }

    /// `many(records_or_field_name, fields, /, *args, internal=False,
    /// **kwargs)` (discuss.py:889): add a x2many relation to the field list.
    pub async fn many(
        &self,
        records_or_field_name: RelationTarget,
        fields: Fields,
        params: RelationParams,
    ) -> OdooResult<()> {
        let shared = self.shared_handle()?;
        let relation = Relation::new(
            &shared,
            RelationKind::Many,
            records_or_field_name,
            fields,
            &params,
        )
        .await?;
        self.append(FieldItem::Relation(relation), params.internal).await
    }

    /// The environment of the records (the Python `self.records.env`).
    fn records_env(&self) -> OdooResult<odoo_orm::environments::Environment> {
        self.records
            .as_ref()
            .map(|records| records.env().clone())
            .ok_or_else(|| {
                OdooError::internal("the field list has no records (self.records.env)")
            })
    }

    /// `is_for_current_user()` (discuss.py:896): return whether the current
    /// target is the current user or guest of the given env. If there is no
    /// target at all, this is always True.
    pub async fn is_for_current_user(&self) -> OdooResult<bool> {
        let target = self.target()?;
        if target.channel.is_none() && target.subchannel.is_none() {
            return Ok(true);
        }
        let env = self.records_env()?;
        let user = self.target_user().await?;
        let guest = self.target_guest().await?;
        let env_user = env.user();
        let is_public = ret_value(
            env_user.call("_is_public", &[], &Object::new()).await?,
            "_is_public",
        )?
        .is_truthy();
        let context_guest = ret_to_recs(
            env.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
            &env,
            "mail.guest",
        )?;
        Ok(target.subchannel.is_none()
            && ((!user.is_empty() && recs_eq(&user, &env_user) && !is_public)
                || (!guest.is_empty() && recs_eq(&guest, &context_guest))))
    }

    /// `is_for_internal_users()` (discuss.py:909): return whether the current
    /// target implies the information will only be sent to internal users.
    /// If there is no target at all, the check is based on the current user
    /// of the env.
    pub async fn is_for_internal_users(&self) -> OdooResult<bool> {
        let env = self.records_env()?;
        let target = self.target()?;
        let mut bus_record = target.channel.clone();
        if bus_record.is_none() && target.subchannel.is_none() {
            bus_record = Some(env.user());
        }
        let Some(bus_record) = bus_record else {
            // Python: `bus_record` stays `None`, no isinstance branch matches
            return Ok(false);
        };
        if bus_record.model_name() == "res.users" {
            if target.subchannel.is_none()
                && ret_value(bus_record.call("_is_internal", &[], &Object::new()).await?, "_is_internal")?
                    .is_truthy()
            {
                return Ok(true);
            }
        }
        if bus_record.model_name() == "discuss.channel" {
            if target.subchannel.as_deref() == Some("internal_users") {
                return Ok(true);
            }
            let channel_type = bus_record.get("channel_type").await?;
            if channel_type.as_str() == Some("channel")
                && group_user_in(bus_record.env(), &bus_record, Some("group_public_id")).await?
            {
                return Ok(true);
            }
        }
        if bus_record.model_name() == "res.groups"
            && group_user_in(bus_record.env(), &bus_record, None).await?
        {
            return Ok(true);
        }
        Ok(false)
    }

    /// `target_guest()` (discuss.py:935): return target guest (if any).
    /// Target guest is either the current bus target if the bus is actually
    /// targetting a guest, or the current guest from env if there is no bus
    /// target at all but there is a guest in the env.
    pub async fn target_guest(&self) -> OdooResult<Records> {
        let env = self.records_env()?;
        let target = self.target()?;
        let mut records = target.channel.clone();
        if target.channel.is_none() && target.subchannel.is_none() {
            records = Some(ret_to_recs(
                env.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
                &env,
                "mail.guest",
            )?);
        }
        Ok(match records {
            Some(records) if records.model_name() == "mail.guest" => records,
            _ => env.model("mail.guest"),
        })
    }

    /// `target_user()` (discuss.py:946): return target user (if any). Target
    /// user is either the current bus target if the bus is actually
    /// targetting a user, or the current user from env if there is no bus
    /// target at all but there is a user in the env.
    pub async fn target_user(&self) -> OdooResult<Records> {
        let env = self.records_env()?;
        let target = self.target()?;
        let mut records = target.channel.clone();
        if target.channel.is_none() && target.subchannel.is_none() {
            records = Some(env.user());
        }
        Ok(match records {
            Some(records) if records.model_name() == "res.users" => records,
            _ => env.model("res.users"),
        })
    }

    /// `FieldList._identity()` (discuss.py:956).
    pub fn identity(&self) -> OdooResult<Frozen> {
        let mut parts = vec![
            Frozen::Str("FieldList".to_string()),
            match &self.records {
                Some(records) => super::store::frozen_env(records.env()),
                None => Frozen::Null,
            },
            match &self.records {
                Some(records) => super::store::frozen_records(records),
                None => Frozen::Null,
            },
            Frozen::Tuple(
                self.items_snapshot()
                    .iter()
                    .map(freeze_field_item)
                    .collect::<OdooResult<Vec<_>>>()?,
            ),
        ];
        if let Some(internal) = &self.internal_field_list {
            parts.push(internal.identity()?);
        }
        Ok(Frozen::Tuple(parts))
    }
}

/// `self.is_for_internal_users()` for a handle (the [`FieldList::from_method`]
/// shape).
async fn self_is_for_internal_users(field_list: &Arc<FieldList>) -> OdooResult<bool> {
    field_list.is_for_internal_users().await
}

/// `env.ref("base.group_user") in <record>.<field>.all_implied_ids` — the
/// group membership tests of `is_for_internal_users`. `field` is `None` for
/// the `bus_record.all_implied_ids` shape.
async fn group_user_in(
    env: &odoo_orm::environments::Environment,
    record: &Records,
    field: Option<&str>,
) -> OdooResult<bool> {
    let group_user = env.ref_("base.group_user", true).await?.ok_or_else(|| {
        OdooError::internal("base.group_user is missing (env.ref raised in Python)")
    })?;
    let groups = match field {
        Some(field) => record.recs(field).await?,
        None => record.clone(),
    };
    let implied = groups.recs("all_implied_ids").await?;
    let contains = implied.iter().any(|group| recs_eq(&group, &group_user));
    Ok(contains)
}

/// The `records` of an optional recordset for error messages (the Python
/// f-string of a recordset is its repr, `None` stays `None`).
pub(crate) fn display_records(records: &Option<Records>) -> String {
    match records {
        Some(records) => format!("{records}"),
        None => "None".to_string(),
    }
}

impl std::fmt::Debug for FieldList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        f.debug_struct("FieldList")
            .field("records", &self.records)
            .field("items", &items.len())
            .field("internal_field_list", &self.internal_field_list.is_some())
            .finish()
    }
}

#[cfg(test)]
#[path = "fields/tests.rs"]
mod tests;
