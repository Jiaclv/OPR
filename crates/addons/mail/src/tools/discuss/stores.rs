//! Port of `Store.LazyValue` (discuss.py:523-534), `Store.Stores`
//! (discuss.py:536-554) and `Store.FieldListManager` (discuss.py:965-1024)
//! of `odoo/addons/mail/tools/discuss.py`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use odoo::prelude::*;

use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

use super::fields::{
    AttrValue, BoxedFuture, FieldItem, Fields, Predicate, RelationParams, RelationTarget,
    StoreValue,
};
use super::shared::rec_ids_value;
use super::store::{Store, StoreHandle};

/// `Store.LazyValue` (discuss.py:523): helper to lazily compute a recordset,
/// shared across multiple consumers (e.g., stores) while avoiding redundant
/// queries.
///
/// The `fn` of the Python constructor is an async boxed closure in the port
/// (a field read is async).
pub struct LazyValue {
    f: Arc<dyn Fn() -> BoxedFuture<Records> + Send + Sync>,
    /// `self._value`.
    value: Mutex<Option<Records>>,
}

/// The `fn` argument of `Store.LazyValue`.
pub type LazyValueFn = Arc<dyn Fn() -> BoxedFuture<Records> + Send + Sync>;

impl LazyValue {
    /// `Store.LazyValue(fn)` (discuss.py:524).
    pub fn new(f: LazyValueFn) -> LazyValue {
        LazyValue { f, value: Mutex::new(None) }
    }

    /// `get(env)` (discuss.py:531): compute the recordset once, return it on
    /// ``env``.
    pub async fn get(&self, env: &Environment) -> OdooResult<Records> {
        {
            let value = self.value.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(records) = value.as_ref() {
                return Ok(records.with_env(env.clone()));
            }
        }
        let computed = (self.f)().await?;
        let mut value = self.value.lock().unwrap_or_else(|e| e.into_inner());
        // `if self._value is None` — a concurrent computation is not expected
        // (the Python attribute write has the same race)
        if value.is_none() {
            *value = Some(computed);
        }
        Ok(value.as_ref().expect("the value was just stored").with_env(env.clone()))
    }
}

/// The key of a store in `Store.Stores`: the Python dict keys are the bus
/// channel record, or a `(bus_channel, bus_subchannel)` tuple; a recordset
/// key is its model and ids.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StoresKey {
    model: String,
    ids: Vec<Id>,
    subchannel: Option<String>,
}

/// A `Store.Stores` key as the callers write it: the bus channel record,
/// optionally with its subchannel (`__missing__` unpacks the tuple form).
#[derive(Clone)]
pub enum StoresTarget {
    Channel(Records),
    ChannelSubchannel { channel: Records, subchannel: Option<String> },
}

impl StoresTarget {
    fn key(&self) -> StoresKey {
        let (channel, subchannel) = match self {
            StoresTarget::Channel(channel) => (channel.clone(), None),
            StoresTarget::ChannelSubchannel { channel, subchannel } => {
                (channel.clone(), subchannel.clone())
            }
        };
        StoresKey {
            model: channel.model_name().to_string(),
            ids: channel.ids().to_vec(),
            subchannel,
        }
    }

    /// The `(bus_channel, bus_subchannel)` pair `__missing__` unpacks.
    fn channel_and_subchannel(&self) -> (Records, Option<String>) {
        match self {
            StoresTarget::Channel(channel) => (channel.clone(), None),
            StoresTarget::ChannelSubchannel { channel, subchannel } => {
                (channel.clone(), subchannel.clone())
            }
        }
    }
}

/// `Store.Stores` (discuss.py:536): lazy mapping to manage a list of Store
/// indexed by bus target. Store methods are forwarded to all contained Store
/// instances.
///
/// The Python `__getattr__` forwards `add` and `delete`; the port gives the
/// mapping the two methods directly (an unknown attribute name is a compile
/// error in Rust, so the `AttributeError` whitelist is not needed).
pub struct Stores {
    map: Mutex<HashMap<StoresKey, StoreHandle>>,
}

impl Stores {
    /// `Store.Stores()` / `Store.Stores({...})`.
    pub fn new() -> Stores {
        Stores { map: Mutex::new(HashMap::new()) }
    }

    /// `__missing__(target)` / `__getitem__(target)`: the store of the bus
    /// target, created when missing.
    pub async fn get_or_create(&self, target: &StoresTarget) -> OdooResult<StoreHandle> {
        let key = target.key();
        if let Some(existing) = self.map.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(existing.clone());
        }
        let (bus_channel, bus_subchannel) = target.channel_and_subchannel();
        let store = Store::new(Some(&bus_channel), bus_subchannel.as_deref(), None, None).await?;
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key)
            .or_insert_with(|| store.clone());
        Ok(store)
    }

    /// The values of the mapping (`self.values()`).
    pub fn values(&self) -> Vec<StoreHandle> {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect()
    }

    /// The `stores.add(...)` forward (`stores_forward`): call the method on
    /// every contained store.
    pub async fn add(
        &self,
        records: Option<&Records>,
        fields: Fields,
        as_thread: bool,
        fields_params: Option<Object>,
        ignore_empty: bool,
    ) -> OdooResult<()> {
        for store in self.values() {
            // `getattr(store, name)(*args, **kwargs)` — the store methods are
            // `&self`, run on the handle or through its shared parts (see the
            // store module documentation for the locking rules)
            let shared = Store::shared_of(&store);
            Store::add_on(&shared, records, fields.clone(), as_thread, fields_params.clone(), ignore_empty)
                .await?;
        }
        Ok(())
    }

    /// The `stores.delete(...)` forward.
    pub async fn delete(&self, records: Option<&Records>, as_thread: bool) -> OdooResult<()> {
        for store in self.values() {
            let shared = Store::shared_of(&store);
            Store::delete_on(&shared, records, as_thread).await?;
        }
        Ok(())
    }
}

impl Default for Stores {
    fn default() -> Stores {
        Stores::new()
    }
}

/// A `bus_target` argument of `Store.FieldListManager` (discuss.py:972):
///
/// - a single bus_subchannel (which can be `None`), where bus_channel is
///   implied as being the record on which it is called;
/// - a tuple of `(field_name, bus_subchannel)`, where bus_channel is the
///   record pointed by `field_name` on the record on which it is called.
#[derive(Clone, Debug)]
pub enum BusTarget {
    Subchannel(Option<String>),
    Field { field_name: String, bus_subchannel: Option<String> },
}

/// `Store.FieldListManager` (discuss.py:965): similar API as Store.FieldList
/// but for multiple field lists at once. This is necessary because FieldList
/// is tied to a specific Store, and Store is tied to a specific
/// (bus_channel, sub_channel), and there can be multiple bus_channel for one
/// record depending on the result of _bus_channels().
///
/// The Python `__getattr__` forwards to the five methods
/// `attr` / `extend` / `from_method` / `many` / `one`; the port gives the
/// manager the five methods directly.
pub struct FieldListManager {
    /// The field lists by record (`_field_lists_by_record`), insertion
    /// ordered.
    pub(crate) field_lists_by_record: Vec<(Records, Vec<Arc<super::fields::FieldList>>)>,
}

impl FieldListManager {
    /// `Store.FieldListManager(stores, records, bus_target)` (discuss.py:971):
    /// initialize field lists by record for the given bus target.
    pub async fn new(
        stores: &Stores,
        records: &Records,
        bus_target: &BusTarget,
    ) -> OdooResult<FieldListManager> {
        let (field_name, bus_subchannel) = match bus_target {
            BusTarget::Subchannel(subchannel) => (None, subchannel.clone()),
            BusTarget::Field { field_name, bus_subchannel } => {
                (Some(field_name.clone()), bus_subchannel.clone())
            }
        };
        let mut field_lists_by_record = Vec::new();
        for record in records.iter() {
            // `target = record[field_name] if field_name else record`
            let target = match &field_name {
                Some(field_name) => record.recs(field_name).await?,
                None => record.clone(),
            };
            let channels = match target.call("_bus_channels", &[], &Object::new()).await? {
                Ret::Records(channels) => channels,
                _ => {
                    return Err(OdooError::internal(
                        "_bus_channels must return a recordset (Ret::Records) for Store.FieldListManager",
                    ))
                }
            };
            let mut field_lists = Vec::new();
            for bus_channel in channels.iter() {
                // `Store.FieldList(stores[bus_channel, bus_subchannel], record)`
                let store = stores
                    .get_or_create(&StoresTarget::ChannelSubchannel {
                        channel: bus_channel.clone(),
                        subchannel: bus_subchannel.clone(),
                    })
                    .await?;
                let shared = Store::shared_of(&store);
                field_lists.push(super::fields::FieldList::new(&shared, Some(&record)));
            }
            field_lists_by_record.push((record.clone(), field_lists));
        }
        Ok(FieldListManager { field_lists_by_record })
    }

    /// The `attr` forward.
    pub async fn attr(
        &self,
        field_name: &str,
        value: AttrValue,
        predicate: Option<Predicate>,
        sudo: bool,
        internal: bool,
    ) -> OdooResult<()> {
        for (_, field_lists) in &self.field_lists_by_record {
            for field_list in field_lists {
                field_list.attr(field_name, value.clone(), predicate.clone(), sudo, internal).await?;
            }
        }
        Ok(())
    }

    /// The `extend` forward.
    pub async fn extend(
        &self,
        fields: impl IntoIterator<Item = FieldItem> + Clone,
        internal: bool,
    ) -> OdooResult<()> {
        for (_, field_lists) in &self.field_lists_by_record {
            for field_list in field_lists {
                field_list.extend(fields.clone(), internal).await?;
            }
        }
        Ok(())
    }

    /// The `from_method` forward.
    pub async fn from_method(
        &self,
        method_name: &str,
        internal: bool,
        fields_params: Object,
    ) -> OdooResult<()> {
        for (_, field_lists) in &self.field_lists_by_record {
            for field_list in field_lists {
                super::fields::FieldList::from_method(field_list, method_name, internal, fields_params.clone())
                    .await?;
            }
        }
        Ok(())
    }

    /// The `one` forward.
    pub async fn one(
        &self,
        record_or_field_name: RelationTarget,
        fields: Fields,
        params: RelationParams,
    ) -> OdooResult<()> {
        for (_, field_lists) in &self.field_lists_by_record {
            for field_list in field_lists {
                field_list.one(record_or_field_name.clone(), fields.clone(), params.clone()).await?;
            }
        }
        Ok(())
    }

    /// The `many` forward.
    pub async fn many(
        &self,
        records_or_field_name: RelationTarget,
        fields: Fields,
        params: RelationParams,
    ) -> OdooResult<()> {
        for (_, field_lists) in &self.field_lists_by_record {
            for field_list in field_lists {
                field_list
                    .many(records_or_field_name.clone(), fields.clone(), params.clone())
                    .await?;
            }
        }
        Ok(())
    }

    /// The field lists of a record (`self._field_lists_by_record[record]`).
    pub(crate) fn field_lists_of(&self, record: &Records) -> Vec<Arc<super::fields::FieldList>> {
        self.field_lists_by_record
            .iter()
            .find(|(key, _)| key == record)
            .map(|(_, field_lists)| field_lists.clone())
            .unwrap_or_default()
    }
}

/// A field key of [`get_val_by_field_by_store_by_record`]: the Python dict
/// keys are the field-name strings and the `Store.Attr` objects; the port
/// keys the attrs by their object id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FieldValKey {
    Name(String),
    Attr(u64),
}

/// The result of `get_val_by_field_by_store_by_record`: for each record (the
/// Python dict key), the values per store (the Python key is the `Store`
/// object; the port keys by the store handle pointer) and per field.
pub type FieldValsByStoreByRecord =
    HashMap<Records, HashMap<usize, HashMap<FieldValKey, Value>>>;

/// `Store.FieldListManager.get_val_by_field_by_store_by_record(manager_list,
/// records)` (discuss.py:1008): given a list of Store.FieldListManager and
/// records, returns a dict with all the values of the fields in the managers
/// indexed by store and by record.
///
/// The recordsets the Python result carries cross as ids (contract §14); a
/// fake-field relation carries the `None` of Python as `null`.
pub async fn get_val_by_field_by_store_by_record(
    manager_list: &[FieldListManager],
    records: &Records,
) -> OdooResult<FieldValsByStoreByRecord> {
    let mut res: FieldValsByStoreByRecord = HashMap::new();
    // `for record, manager in product(records, manager_list)`
    for record in records.iter() {
        for manager in manager_list {
            for field_list in manager.field_lists_of(&record) {
                let (store_ptr, items) =
                    (field_list.store_handle_ptr()?, field_list.items_snapshot());
                for field in items {
                    let (key, result) =
                        field_value_by_manager(&field, &record).await?;
                    res.entry(record.clone())
                        .or_default()
                        .entry(store_ptr)
                        .or_default()
                        .insert(key, result);
                }
            }
        }
    }
    Ok(res)
}

/// One `res[record][store][field] = result` entry of
/// `get_val_by_field_by_store_by_record` (discuss.py:1014-1023).
async fn field_value_by_manager(
    field: &FieldItem,
    record: &Records,
) -> OdooResult<(FieldValKey, Value)> {
    // `if isinstance(field, Store.Attr) and field.predicate and not field.predicate(record):`
    if let Some(predicate) = field.predicate() {
        if !predicate.get()(record).await? {
            let key = match field {
                FieldItem::Attr(attr) => FieldValKey::Attr(attr.id()),
                FieldItem::Relation(relation) => FieldValKey::Attr(relation.object_id()),
                _ => unreachable!("only the attr kinds carry a predicate"),
            };
            return Ok((key, Value::Null)); // `result = None`
        }
    }
    let key = match field {
        FieldItem::Name(name) => FieldValKey::Name(name.clone()),
        FieldItem::Attr(attr) => FieldValKey::Attr(attr.id()),
        FieldItem::Relation(relation) => FieldValKey::Attr(relation.object_id()),
        // a raw dict is unhashable in Python: `res[record][store][field]`
        // would raise there
        FieldItem::Dict(_) => {
            return Err(OdooError::internal(
                "unhashable type: 'dict' (a field key of get_val_by_field_by_store_by_record)",
            ))
        }
    };
    let result = match field {
        // `field._get_value(record).records` — the records of the copied
        // relation cross as ids
        FieldItem::Relation(relation) => {
            let copied = relation.get_value(Some(record)).await?;
            match copied {
                StoreValue::Relation(relation) => match &relation.records {
                    Some(records) => rec_ids_value(records)?,
                    None => Value::Null, // the fake-field copies carry records=None
                },
                StoreValue::Value(value) => value,
            }
        }
        // `field._get_value(record)`
        FieldItem::Attr(attr) => match attr.get_value(Some(record)).await? {
            StoreValue::Value(value) => value,
            StoreValue::Relation(_) => Value::Null,
        },
        // `record[field]`
        FieldItem::Name(name) => record.get(name).await?,
        FieldItem::Dict(_) => Value::Null,
    };
    Ok((key, result))
}

#[cfg(test)]
#[path = "stores/tests.rs"]
mod tests;
