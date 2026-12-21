//! Port of the value containers of `odoo/tests/form.py` (unit: tests-form):
//! `UpdateDict` (form.py:719), `X2MValue` (form.py:749), `O2MValue`
//! (form.py:803) and `M2MValue` (form.py:825).
//!
//! Python's `UpdateDict` is a `dict` that remembers which keys were changed
//! since the last load/save (`_changed`). Its values may be plain dynamic
//! values, x2many containers or nested `UpdateDict`s — [`UpdateValue`] is the
//! enum standing in for "any of those", since Rust maps have one value type.
//!
//! The x2many containers are keyed by [`X2MKey`]: a database id, a `NewId`
//! (the port's stand-in for the Python `NewId` objects used as keys), or the
//! virtual id `'virtual_<n>'` a `create()` gets (form.py:789).

use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};


use indexmap::IndexMap;
use odoo::prelude::*;
use odoo_orm::identifiers::NewId;

// ---------------------------------------------------------------------------
// UpdateDict
// ---------------------------------------------------------------------------

/// `UpdateDict` (form.py:719): a dict of field values that remembers which
/// keys were changed since the last load/save (`_changed`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateDict {
    /// The values, in insertion order (Python: the dict itself).
    data: IndexMap<String, UpdateValue>,
    /// `_changed`: the keys modified since load/save.
    changed: HashSet<String>,
}

/// One value of an [`UpdateDict`]: a plain dynamic value, an x2many container
/// or a nested `UpdateDict`. In Python those are all plain dict entries.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateValue {
    /// A plain dynamic value (Python: any non-dict entry).
    Value(Value),
    /// An `O2MValue` (the value of a one2many field).
    O2M(O2MValue),
    /// An `M2MValue` (the value of a many2many field).
    M2M(M2MValue),
    /// A nested `UpdateDict` (e.g. `values[relation_field] = parent_values`).
    Dict(UpdateDict),
}

impl From<Value> for UpdateValue {
    fn from(value: Value) -> UpdateValue {
        UpdateValue::Value(value)
    }
}

impl From<O2MValue> for UpdateValue {
    fn from(value: O2MValue) -> UpdateValue {
        UpdateValue::O2M(value)
    }
}

impl From<M2MValue> for UpdateValue {
    fn from(value: M2MValue) -> UpdateValue {
        UpdateValue::M2M(value)
    }
}

impl From<UpdateDict> for UpdateValue {
    fn from(value: UpdateDict) -> UpdateValue {
        UpdateValue::Dict(value)
    }
}

impl From<bool> for UpdateValue {
    fn from(value: bool) -> UpdateValue {
        UpdateValue::Value(Value::from(value))
    }
}

impl From<i64> for UpdateValue {
    fn from(value: i64) -> UpdateValue {
        UpdateValue::Value(Value::from(value))
    }
}

impl From<f64> for UpdateValue {
    fn from(value: f64) -> UpdateValue {
        UpdateValue::Value(Value::from(value))
    }
}

impl From<&str> for UpdateValue {
    fn from(value: &str) -> UpdateValue {
        UpdateValue::Value(Value::from(value))
    }
}

impl From<String> for UpdateValue {
    fn from(value: String) -> UpdateValue {
        UpdateValue::Value(Value::from(value))
    }
}

impl UpdateValue {
    /// The plain dynamic value, when this is one.
    pub fn as_value(&self) -> Option<&Value> {
        match self {
            UpdateValue::Value(value) => Some(value),
            _ => None,
        }
    }

    /// The x2many value (either kind), when this is one — the Python code
    /// manipulates `X2MValue`s without caring for the concrete subclass.
    pub fn as_x2m(&self) -> Option<&X2MValue> {
        match self {
            UpdateValue::O2M(o2m) => Some(o2m),
            UpdateValue::M2M(m2m) => Some(m2m),
            _ => None,
        }
    }

    /// Mutable variant of [`UpdateValue::as_x2m`].
    pub fn as_x2m_mut(&mut self) -> Option<&mut X2MValue> {
        match self {
            UpdateValue::O2M(o2m) => Some(o2m),
            UpdateValue::M2M(m2m) => Some(m2m),
            _ => None,
        }
    }

    /// The nested dict, when this is one.
    pub fn as_dict(&self) -> Option<&UpdateDict> {
        match self {
            UpdateValue::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    /// The plain `Value` this entry renders as, for evaluation contexts and
    /// command payloads:
    ///
    /// - a plain value is itself;
    /// - an x2many renders as the list of its ids — the `list(value)` of
    ///   `_get_values(mode='all')` (form.py:536/549), which is also what makes
    ///   an `X2MValue` truthy by length inside a `safe_eval` expression;
    /// - a nested dict recurses.
    ///
    /// Deviation from Python: a `Dotter`/`UpdateDict` passed to `safe_eval`
    /// becomes a plain `Value::Object`, and an `X2MValue` nested inside one
    /// becomes its id list (see the status file, Deviations).
    pub fn to_plain_value(&self) -> Value {
        match self {
            UpdateValue::Value(value) => value.clone(),
            UpdateValue::O2M(value) => Value::from_vec(value.keys().iter().map(X2MKey::to_value)),
            UpdateValue::M2M(value) => Value::from_vec(value.keys().iter().map(X2MKey::to_value)),
            UpdateValue::Dict(dict) => Value::Object(dict.to_plain_object()),
        }
    }
}

impl fmt::Display for UpdateValue {
    /// The Python `repr` of the entry: `py_repr` for plain values, the data
    /// mapping for the containers.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpdateValue::Value(value) => write!(f, "{}", value.py_repr()),
            UpdateValue::O2M(value) => fmt::Display::fmt(value, f),
            UpdateValue::M2M(value) => fmt::Display::fmt(value, f),
            UpdateValue::Dict(dict) => fmt::Display::fmt(dict, f),
        }
    }
}

impl UpdateDict {
    /// `UpdateDict()`.
    pub fn new() -> UpdateDict {
        UpdateDict::default()
    }

    /// `UpdateDict(mapping)`: the values of a plain dict; nothing is marked
    /// changed.
    pub fn from_values(values: &Object) -> UpdateDict {
        let mut result = UpdateDict::new();
        for (key, value) in values {
            result.data.insert(key.clone(), UpdateValue::Value(value.clone()));
        }
        result
    }

    /// `UpdateDict(other_update_dict)`: the values of another `UpdateDict`,
    /// its `_changed` set included (form.py:723).
    pub fn from_update_dict(other: &UpdateDict) -> UpdateDict {
        let mut result = UpdateDict::new();
        result.data = other.data.clone();
        result.changed = other.changed.clone();
        result
    }

    /// `values[key]`: the entry, `KeyError` when missing.
    pub fn get_value(&self, key: &str) -> OdooResult<&UpdateValue> {
        self.data
            .get(key)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
    }

    /// `values.get(key)`.
    pub fn get(&self, key: &str) -> Option<&UpdateValue> {
        self.data.get(key)
    }

    /// `values.get(key)`, mutable.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut UpdateValue> {
        self.data.get_mut(key)
    }

    /// `values[key]`, mutable, `KeyError` when missing.
    pub fn get_value_mut(&mut self, key: &str) -> OdooResult<&mut UpdateValue> {
        self.data
            .get_mut(key)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
    }

    /// The one2many value of `key` (`values[key]` where the entry is an
    /// `O2MValue`).
    pub fn get_o2m(&self, key: &str) -> OdooResult<&O2MValue> {
        match self.get_value(key)? {
            UpdateValue::O2M(o2m) => Ok(o2m),
            other => Err(OdooError::internal(format!(
                "KeyError: {key:?} does not hold an O2MValue (got {})",
                other,
            ))),
        }
    }

    /// The many2many value of `key`.
    pub fn get_m2m(&self, key: &str) -> OdooResult<&M2MValue> {
        match self.get_value(key)? {
            UpdateValue::M2M(m2m) => Ok(m2m),
            other => Err(OdooError::internal(format!(
                "KeyError: {key:?} does not hold an M2MValue (got {})",
                other,
            ))),
        }
    }

    /// The x2many value of `key`, either kind — the shared read API the
    /// proxies use (`values[fname]` in Python).
    pub fn get_x2m(&self, key: &str) -> OdooResult<&X2MValue> {
        match self.get_value(key)? {
            UpdateValue::O2M(o2m) => Ok(o2m),
            UpdateValue::M2M(m2m) => Ok(m2m),
            other => Err(OdooError::internal(format!(
                "KeyError: {key:?} does not hold an x2many value (got {})",
                other,
            ))),
        }
    }

    /// Mutable variant of [`UpdateDict::get_o2m`].
    pub fn get_o2m_mut(&mut self, key: &str) -> OdooResult<&mut O2MValue> {
        match self.get_value_mut(key)? {
            UpdateValue::O2M(o2m) => Ok(o2m),
            other => Err(OdooError::internal(format!(
                "KeyError: {key:?} does not hold an O2MValue (got {})",
                other,
            ))),
        }
    }

    /// Mutable variant of [`UpdateDict::get_m2m`].
    pub fn get_m2m_mut(&mut self, key: &str) -> OdooResult<&mut M2MValue> {
        match self.get_value_mut(key)? {
            UpdateValue::M2M(m2m) => Ok(m2m),
            other => Err(OdooError::internal(format!(
                "KeyError: {key:?} does not hold an M2MValue (got {})",
                other,
            ))),
        }
    }

    /// Mutable variant of [`UpdateDict::get_x2m`].
    pub fn get_x2m_mut(&mut self, key: &str) -> OdooResult<&mut X2MValue> {
        match self.get_value_mut(key)? {
            UpdateValue::O2M(o2m) => Ok(o2m),
            UpdateValue::M2M(m2m) => Ok(m2m),
            other => Err(OdooError::internal(format!(
                "KeyError: {key:?} does not hold an x2many value (got {})",
                other,
            ))),
        }
    }

    /// `values[key] = value`: a plain assignment, which does **not** mark the
    /// key changed (only the explicit `_changed.add` of the ported call sites
    /// does).
    pub fn insert(&mut self, key: &str, value: impl Into<UpdateValue>) {
        self.data.insert(key.to_string(), value.into());
    }

    /// `key in values`.
    pub fn contains_key(&self, key: &str) -> bool {
        self.data.contains_key(key)
    }

    /// `values.pop(key, None)`; `None` when missing (the ported call sites
    /// never rely on the `KeyError`). `shift_remove` keeps the order of the
    /// other entries, like Python's `del`.
    pub fn remove(&mut self, key: &str) -> Option<UpdateValue> {
        self.data.shift_remove(key)
    }

    /// `len(values)`.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// `not values`.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Iteration over `(key, value)` pairs, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &UpdateValue)> {
        self.data.iter()
    }

    /// The keys, in insertion order.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.data.keys()
    }

    /// `values._changed`: the set of changed keys.
    pub fn changed(&self) -> &HashSet<String> {
        &self.changed
    }

    /// `key in values._changed`.
    pub fn is_changed(&self, key: &str) -> bool {
        self.changed.contains(key)
    }

    /// `values._changed.add(key)` (form.py:568).
    pub fn mark_changed(&mut self, key: &str) {
        self.changed.insert(key.to_string());
    }

    /// `values._changed.update(iterable)` (form.py:342, form.py:645).
    pub fn mark_changed_iter<I: IntoIterator<Item = String>>(&mut self, keys: I) {
        self.changed.extend(keys);
    }

    /// `changed_items()` (form.py:733): the `(key, value)` pairs whose key is
    /// changed.
    pub fn changed_items(&self) -> Vec<(&String, &UpdateValue)> {
        self.data.iter().filter(|(k, _)| self.changed.contains(*k)).collect()
    }

    /// `dict.update(mapping)`: insert the pairs of a plain dict; the changed
    /// set is left alone.
    pub fn update_values(&mut self, values: &Object) {
        for (key, value) in values {
            self.data.insert(key.clone(), UpdateValue::Value(value.clone()));
        }
    }

    /// `dict.update(other_update_dict)` (form.py:739): insert the pairs of
    /// another `UpdateDict` and merge its `_changed` set.
    pub fn update_from(&mut self, other: &UpdateDict) {
        for (key, value) in other {
            self.data.insert(key.clone(), value.clone());
        }
        self.changed.extend(other.changed.iter().cloned());
    }

    /// `values.clear()` (form.py:744): the entries and the changed set.
    pub fn clear(&mut self) {
        self.data.clear();
        self.changed.clear();
    }

    /// The plain object this dict renders as (see
    /// [`UpdateValue::to_plain_value`]).
    pub fn to_plain_object(&self) -> Object {
        self.data
            .iter()
            .map(|(k, v)| (k.clone(), v.to_plain_value()))
            .collect()
    }
}

impl<'a> IntoIterator for &'a UpdateDict {
    type Item = (&'a String, &'a UpdateValue);
    type IntoIter = indexmap::map::Iter<'a, String, UpdateValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.data.iter()
    }
}

impl fmt::Display for UpdateDict {
    /// `__repr__` (form.py:726): `{'key': value}` with a `*` after every
    /// changed key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{{")?;
        for (index, (key, value)) in self.data.iter().enumerate() {
            if index > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{}{}: {}", Value::from(key.as_str()).py_repr(), if self.changed.contains(key) { "*" } else { "" }, value)?;
        }
        write!(f, "}}")
    }
}

// ---------------------------------------------------------------------------
// X2MValue
// ---------------------------------------------------------------------------

/// The key of an entry of an [`X2MValue`]: a database id, a `NewId`, or the
/// virtual id `'virtual_<n>'` a `create()` gets (form.py:789).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum X2MKey {
    /// A record in the database.
    Id(i64),
    /// The virtual id of a record created in the form.
    Virtual(String),
    /// A `NewId` (Python uses the object itself as key).
    New(NewId),
}

impl X2MKey {
    /// Read a key out of a dynamic value: an integer, a `virtual_...` string
    /// or a `NewId` object. Anything else is an error (Python raises the
    /// underlying `KeyError`/`TypeError`).
    pub fn from_value(value: &Value) -> OdooResult<X2MKey> {
        if let Some(id) = value.as_i64() {
            return Ok(X2MKey::Id(id));
        }
        if let Some(s) = value.as_str() {
            return Ok(X2MKey::Virtual(s.to_string()));
        }
        if let Some(new_id) = NewId::from_value(value) {
            return Ok(X2MKey::New(new_id));
        }
        Err(OdooError::internal(format!(
            "expected a record id (int, NewId or virtual id string), got {}",
            value.py_repr(),
        )))
    }

    /// The `Value` the key travels in.
    pub fn to_value(&self) -> Value {
        match self {
            X2MKey::Id(id) => Value::Int(*id),
            X2MKey::Virtual(name) => Value::from(name.as_str()),
            X2MKey::New(new_id) => new_id.to_value(),
        }
    }

    /// `isinstance(id_, str) and id_.startswith('virtual_')` — the test
    /// `to_commands` uses (form.py:812).
    pub fn is_virtual(&self) -> bool {
        matches!(self, X2MKey::Virtual(_))
    }
}

impl fmt::Display for X2MKey {
    /// The Python `repr` of the key (an int, or a quoted string).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            X2MKey::Id(id) => write!(f, "{id}"),
            X2MKey::Virtual(name) => write!(f, "{}", Value::from(name.as_str()).py_repr()),
            X2MKey::New(new_id) => write!(f, "{new_id}"),
        }
    }
}

/// The command triples `to_commands` produces, as dynamic values: a tuple
/// `(code, id, values)`. Python appends raw tuples; the port renders them as
/// `Value::Tuple`s the `write()`/`onchange()` payloads accept.
pub fn command_triple(command: Command, id: Value, payload: Value) -> Value {
    Value::Tuple(vec![Value::Int(command.code()), id, payload])
}

/// `X2MValue` (form.py:749): the value of a one2many or many2many field, with
/// the API of a sequence of record ids.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct X2MValue {
    /// `_data`: the values of each record, by id, in insertion order.
    data: IndexMap<X2MKey, UpdateDict>,
}

impl X2MValue {
    /// `X2MValue(iterable_of_vals=())` (form.py:753): one `UpdateDict` per
    /// record, each holding an `'id'` key used as the entry key.
    pub fn new(vals_list: impl IntoIterator<Item = UpdateDict>) -> OdooResult<X2MValue> {
        let mut data = IndexMap::new();
        for vals in vals_list {
            let id = X2MKey::from_value(&vals.get_value("id")?.to_plain_value())?;
            data.insert(id, vals);
        }
        Ok(X2MValue { data })
    }

    /// `__contains__(id_)`.
    pub fn contains(&self, id: &X2MKey) -> bool {
        self.data.contains_key(id)
    }

    /// `__getitem__(index)`: the id at `index` in the ordered key list
    /// (form.py:762); Python supports negative indices, so does the port.
    /// `None` is the `IndexError` case.
    pub fn get(&self, index: isize) -> Option<X2MKey> {
        let len = self.data.len() as isize;
        let index = if index < 0 { len + index } else { index };
        if index < 0 || index >= len {
            return None;
        }
        self.data.get_index(index as usize).map(|(k, _)| k.clone())
    }

    /// `__iter__`: the ids, in order.
    pub fn keys(&self) -> Vec<X2MKey> {
        self.data.keys().cloned().collect()
    }

    /// `__iter__` as an iterator over references.
    pub fn iter(&self) -> impl Iterator<Item = &X2MKey> {
        self.data.keys()
    }

    /// `__len__`.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// `not value`.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// `list(self) == other` (`__eq__`, form.py:771): compare the id list.
    pub fn keys_eq(&self, other: &[X2MKey]) -> bool {
        self.keys() == other
    }

    /// `get_vals(id_)` (form.py:775): the values of one record.
    pub fn get_vals(&self, id: &X2MKey) -> OdooResult<&UpdateDict> {
        self.data
            .get(id)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {}", id)))
    }

    /// Mutable variant of [`X2MValue::get_vals`].
    pub fn get_vals_mut(&mut self, id: &X2MKey) -> OdooResult<&mut UpdateDict> {
        self.data
            .get_mut(id)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {}", id)))
    }

    /// `add(id_, vals)` (form.py:778): assert the id is not already there.
    pub fn add(&mut self, id: X2MKey, vals: UpdateDict) -> OdooResult<()> {
        if self.data.contains_key(&id) {
            return Err(OdooError::internal(format!(
                "AssertionError: {} already in the value",
                id,
            )));
        }
        self.data.insert(id, vals);
        Ok(())
    }

    /// `remove(id_)` (form.py:782).
    pub fn remove(&mut self, id: &X2MKey) -> OdooResult<()> {
        self.data
            .shift_remove(id)
            .map(|_| ())
            .ok_or_else(|| OdooError::internal(format!("KeyError: {}", id)))
    }

    /// `clear()` (form.py:785).
    pub fn clear(&mut self) {
        self.data.clear();
    }

    /// `create(vals)` (form.py:788): store the values under a fresh virtual
    /// id, and mark all its keys changed.
    pub fn create(&mut self, vals: UpdateDict) {
        static VIRTUAL_SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = X2MKey::Virtual(format!("virtual_{}", VIRTUAL_SEQ.fetch_add(1, Ordering::Relaxed)));
        // `create_vals._changed.update(vals)`: every key of the created entry
        // counts as modified
        let mut create_vals = vals;
        let keys: Vec<String> = create_vals.keys().cloned().collect();
        create_vals.mark_changed_iter(keys);
        self.data.insert(id, create_vals);
    }

    /// `update(id_, changes, changed=())` (form.py:794): merge the changes
    /// (whose own changed set merges along, like `UpdateDict.update`) and mark
    /// the extra keys.
    pub fn update(&mut self, id: &X2MKey, changes: UpdateDict, changed: &[String]) -> OdooResult<()> {
        let vals = self.get_vals_mut(id)?;
        vals.update_from(&changes);
        vals.mark_changed_iter(changed.iter().cloned());
        Ok(())
    }

    /// `to_list_of_vals()` (form.py:799): the values of every record.
    pub fn to_list_of_vals(&self) -> Vec<UpdateDict> {
        self.data.values().cloned().collect()
    }

    /// The insertion-ordered entries.
    pub fn entries(&self) -> impl Iterator<Item = (&X2MKey, &UpdateDict)> {
        self.data.iter()
    }
}

impl fmt::Display for X2MValue {
    /// `__repr__` (form.py:756): the repr of the data mapping.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{{")?;
        for (index, (id, vals)) in self.data.iter().enumerate() {
            if index > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{}: {}", id, vals)?;
        }
        write!(f, "}}")
    }
}

/// `list(self) == other` (`__eq__` of `X2MValue`).
impl PartialEq<Vec<X2MKey>> for X2MValue {
    fn eq(&self, other: &Vec<X2MKey>) -> bool {
        self.keys_eq(other)
    }
}

// ---------------------------------------------------------------------------
// O2MValue
// ---------------------------------------------------------------------------

/// `O2MValue` (form.py:803): the value of a one2many field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct O2MValue {
    /// The entries, keyed by id.
    base: X2MValue,
    /// `_given` (form.py:806): the ids the value started with — the ids
    /// already linked on the parent record when the form was loaded.
    given: Vec<X2MKey>,
}

impl O2MValue {
    /// `O2MValue(iterable_of_vals=())`.
    pub fn new(vals_list: impl IntoIterator<Item = UpdateDict>) -> OdooResult<O2MValue> {
        let base = X2MValue::new(vals_list)?;
        let given = base.keys();
        Ok(O2MValue { base, given })
    }

    /// An empty value (`O2MValue()` in `_cleanup_from_default`).
    pub fn empty() -> O2MValue {
        O2MValue::new(std::iter::empty()).expect("empty O2MValue")
    }

    /// `to_commands(convert_values=lambda vals: vals)` (form.py:808): the
    /// `(CREATE, virtual_id, vals)` / `(LINK, id, 0)` / `(UPDATE, id, vals)` /
    /// `(DELETE, id, 0)` commands describing the edits.
    ///
    /// `convert_values` formats each record's values — `_get_values` passes
    /// the recursive closure that validates the sub-view.
    pub fn to_commands_with(
        &self,
        convert_values: &mut dyn FnMut(&UpdateDict) -> OdooResult<Object>,
    ) -> OdooResult<Vec<Value>> {
        let given: HashSet<&X2MKey> = self.given.iter().collect();
        let mut result = Vec::new();
        for (id, vals) in self.base.entries() {
            if id.is_virtual() {
                result.push(command_triple(Command::Create, id.to_value(), Value::Object(convert_values(vals)?)));
                continue;
            }
            if !given.contains(id) {
                result.push(command_triple(Command::Link, id.to_value(), v!(0)));
            }
            if !vals.changed().is_empty() {
                result.push(command_triple(Command::Update, id.to_value(), Value::Object(convert_values(vals)?)));
            }
        }
        for id in &self.given {
            if !self.base.contains(id) {
                result.push(command_triple(Command::Delete, id.to_value(), v!(0)));
            }
        }
        Ok(result)
    }

    /// `to_commands()` with the identity converter (the default of the Python
    /// signature).
    pub fn to_commands(&self) -> OdooResult<Vec<Value>> {
        self.to_commands_with(&mut |vals| Ok(vals.to_plain_object()))
    }
}

impl fmt::Display for O2MValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.base, f)
    }
}

impl std::ops::Deref for O2MValue {
    type Target = X2MValue;

    fn deref(&self) -> &X2MValue {
        &self.base
    }
}

impl std::ops::DerefMut for O2MValue {
    fn deref_mut(&mut self) -> &mut X2MValue {
        &mut self.base
    }
}

// ---------------------------------------------------------------------------
// M2MValue
// ---------------------------------------------------------------------------

/// `M2MValue` (form.py:825): the value of a many2many field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct M2MValue {
    /// The entries, keyed by id.
    base: X2MValue,
    /// `_given` (form.py:828): the ids the value started with.
    given: Vec<X2MKey>,
}

impl M2MValue {
    /// `M2MValue(iterable_of_vals=())`.
    pub fn new(vals_list: impl IntoIterator<Item = UpdateDict>) -> OdooResult<M2MValue> {
        let base = X2MValue::new(vals_list)?;
        let given = base.keys();
        Ok(M2MValue { base, given })
    }

    /// An empty value (`M2MValue()` in `_cleanup_from_default`).
    pub fn empty() -> M2MValue {
        M2MValue::new(std::iter::empty()).expect("empty M2MValue")
    }

    /// The plain payload `to_commands` builds for one record: only the
    /// *changed* items, with nested x2many values turned into their own
    /// commands (form.py:836, form.py:844).
    fn changed_payload(vals: &UpdateDict) -> OdooResult<Object> {
        let mut payload = Object::new();
        for (key, value) in vals.changed_items() {
            let value = match value {
                UpdateValue::O2M(x2m) => Value::from_vec(x2m.to_commands()?),
                UpdateValue::M2M(x2m) => Value::from_vec(x2m.to_commands()?),
                other => other.to_plain_value(),
            };
            payload.insert(key.clone(), value);
        }
        Ok(payload)
    }

    /// `to_commands()` (form.py:830): like the o2m commands, but unlinking
    /// instead of deleting the removed records, and sending only the changed
    /// values of each record.
    pub fn to_commands(&self) -> OdooResult<Vec<Value>> {
        let given: HashSet<&X2MKey> = self.given.iter().collect();
        let mut result = Vec::new();
        for (id, vals) in self.base.entries() {
            if id.is_virtual() {
                result.push(command_triple(Command::Create, id.to_value(), Value::Object(Self::changed_payload(vals)?)));
                continue;
            }
            if !given.contains(id) {
                result.push(command_triple(Command::Link, id.to_value(), v!(0)));
            }
            if !vals.changed().is_empty() {
                result.push(command_triple(Command::Update, id.to_value(), Value::Object(Self::changed_payload(vals)?)));
            }
        }
        for id in &self.given {
            if !self.base.contains(id) {
                result.push(command_triple(Command::Unlink, id.to_value(), v!(0)));
            }
        }
        Ok(result)
    }
}

impl fmt::Display for M2MValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.base, f)
    }
}

impl std::ops::Deref for M2MValue {
    type Target = X2MValue;

    fn deref(&self) -> &X2MValue {
        &self.base
    }
}

impl std::ops::DerefMut for M2MValue {
    fn deref_mut(&mut self) -> &mut X2MValue {
        &mut self.base
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// `{"id": 1, "name": "x"}` as an `UpdateDict`.
    fn entry(id: i64, extra: &[(&str, Value)]) -> UpdateDict {
        let mut vals = UpdateDict::new();
        vals.insert("id", UpdateValue::Value(Value::Int(id)));
        for (k, v) in extra {
            vals.insert(k, UpdateValue::Value(v.clone()));
        }
        vals
    }

    #[test]
    fn test_update_dict_changed_tracking() {
        let mut d = UpdateDict::new();
        assert!(d.is_empty());
        // plain assignments do not mark anything changed
        d.insert("name", UpdateValue::Value(v!("desk")));
        d.insert("qty", UpdateValue::Value(v!(2)));
        assert!(!d.is_changed("name"));
        // the explicit _changed.add does
        d.mark_changed("name");
        assert!(d.is_changed("name"));
        assert_eq!(d.changed_items().len(), 1);
        assert_eq!(d.changed_items()[0].0, "name");
        // UpdateDict(other) copies the changed set
        let copy = UpdateDict::from_update_dict(&d);
        assert!(copy.is_changed("name"));
        assert_eq!(copy.get_value("qty").unwrap().as_value(), Some(&v!(2)));
        // update from another UpdateDict merges pairs and changed keys
        let mut other = UpdateDict::new();
        other.insert("color", UpdateValue::Value(v!("white")));
        other.mark_changed("color");
        d.update_from(&other);
        assert!(d.is_changed("color"));
        assert!(d.get("name").is_some());
        // update from a plain dict touches no changed key
        d.update_values(&vals! {"note": "ok"});
        assert!(!d.is_changed("note"));
        // clear() empties both
        d.clear();
        assert!(d.is_empty());
        assert!(d.changed().is_empty());
    }

    #[test]
    fn test_update_dict_get_and_repr() {
        let mut d = UpdateDict::new();
        d.insert("name", UpdateValue::Value(v!("desk")));
        d.insert("qty", UpdateValue::Value(v!(0)));
        d.mark_changed("qty");
        // missing key is a KeyError-equivalent
        let err = d.get_value("nope").unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
        // __repr__ marks the changed keys with a star
        let repr = format!("{d}");
        assert!(repr.contains("'qty'*: 0"), "{repr}");
        assert!(repr.contains("'name': 'desk'"), "{repr}");
        // to_plain_value renders nested dicts and id lists
        let mut nested = UpdateDict::new();
        nested.insert("inner", UpdateValue::Value(v!(5)));
        d.insert("sub", UpdateValue::Dict(nested));
        let plain = d.to_plain_object();
        assert_eq!(plain.get("sub").and_then(Value::as_object).map(|o| o.len()), Some(1));
    }

    #[test]
    fn test_x2m_value_sequence_api() {
        let value = X2MValue::new(vec![entry(1, &[]), entry(2, &[("name", v!("b"))])]).unwrap();
        assert_eq!(value.len(), 2);
        assert!(!value.is_empty());
        // __getitem__ / negative index
        assert_eq!(value.get(0), Some(X2MKey::Id(1)));
        assert_eq!(value.get(1), Some(X2MKey::Id(2)));
        assert_eq!(value.get(-1), Some(X2MKey::Id(2)));
        assert_eq!(value.get(2), None);
        // __contains__ / __iter__ / __eq__
        assert!(value.contains(&X2MKey::Id(1)));
        assert!(!value.contains(&X2MKey::Id(9)));
        assert_eq!(value.keys(), vec![X2MKey::Id(1), X2MKey::Id(2)]);
        assert!(value.keys_eq(&[X2MKey::Id(1), X2MKey::Id(2)]));
        assert!(!value.keys_eq(&[X2MKey::Id(2), X2MKey::Id(1)]));
        // get_vals
        let vals = value.get_vals(&X2MKey::Id(2)).unwrap();
        assert_eq!(vals.get_value("name").unwrap().as_value(), Some(&v!("b")));
        assert!(value.get_vals(&X2MKey::Id(9)).is_err());
        // add refuses duplicates
        let mut value = value;
        assert!(value.add(X2MKey::Id(1), entry(1, &[])).is_err());
        value.add(X2MKey::Id(3), entry(3, &[])).unwrap();
        assert_eq!(value.len(), 3);
        // remove / clear
        value.remove(&X2MKey::Id(1)).unwrap();
        assert!(value.remove(&X2MKey::Id(1)).is_err());
        assert_eq!(value.len(), 2);
        value.clear();
        assert!(value.is_empty());
    }

    #[test]
    fn test_x2m_create_and_update() {
        let mut value = X2MValue::new(vec![entry(1, &[])]).unwrap();
        // create() stores under a fresh virtual id and marks every key changed
        let mut vals = UpdateDict::new();
        vals.insert("name", UpdateValue::Value(v!("new line")));
        vals.insert("qty", UpdateValue::Value(v!(2)));
        value.create(vals);
        let (id, created) = value.entries().last().unwrap();
        assert!(id.is_virtual());
        let X2MKey::Virtual(name) = id else { panic!("expected a virtual id") };
        assert!(name.starts_with("virtual_"), "{name}");
        assert!(created.is_changed("name"));
        assert!(created.is_changed("qty"));
        // the counter is global: a second create gets the next number
        value.create(UpdateDict::new());
        let names: Vec<String> = value
            .iter()
            .filter_map(|k| match k {
                X2MKey::Virtual(n) => Some(n.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(names[1], format!("virtual_{}", names[0].strip_prefix("virtual_").unwrap().parse::<usize>().unwrap() + 1));
        // update() merges the changes and their changed keys
        let mut changes = UpdateDict::new();
        changes.insert("qty", UpdateValue::Value(v!(5)));
        changes.mark_changed("qty");
        let first_key = X2MKey::Id(1);
        value.update(&first_key, changes, &["note".to_string()]).unwrap();
        let vals = value.get_vals(&first_key).unwrap();
        assert_eq!(vals.get_value("qty").unwrap().as_value(), Some(&v!(5)));
        assert!(vals.is_changed("qty"));
        assert!(vals.is_changed("note"));
    }

    #[test]
    fn test_o2m_to_commands() {
        // given ids [1, 2]: 1 modified, 2 removed, 3 newly linked, one created
        let mut value = O2MValue::new(vec![entry(1, &[("name", v!("a"))]), entry(2, &[])]).unwrap();
        // modify record 1
        let mut changes = UpdateDict::new();
        changes.insert("name", UpdateValue::Value(v!("A")));
        changes.mark_changed("name");
        value.update(&X2MKey::Id(1), changes, &[]).unwrap();
        // remove record 2
        value.remove(&X2MKey::Id(2)).unwrap();
        // link record 3 (it was not part of the loaded value)
        value.add(X2MKey::Id(3), entry(3, &[])).unwrap();
        // create a new record
        let mut new_vals = UpdateDict::new();
        new_vals.insert("name", UpdateValue::Value(v!("new")));
        value.create(new_vals);

        let commands = value.to_commands().unwrap();
        // data order: (UPDATE, 1, {...}), (LINK, 3, 0), (CREATE, virtual, {...}),
        // then the removal (DELETE, 2, 0)
        assert_eq!(commands.len(), 4, "{commands:?}");
        let update = commands[0].as_slice().unwrap();
        assert_eq!(update[0], v!(Command::Update.code()));
        assert_eq!(update[1], v!(1));
        assert_eq!(update[2].as_object().map(|o| o.get("name").cloned()), Some(Some(v!("A"))));
        assert_eq!(commands[1], v!((Command::Link.code(), 3, 0)));
        let first = commands[2].as_slice().unwrap();
        assert_eq!(first[0], v!(Command::Create.code()));
        assert!(first[1].as_str().unwrap().starts_with("virtual_"));
        assert_eq!(first[2].as_object().map(|o| o.get("name").cloned()), Some(Some(v!("new"))));
        assert_eq!(commands[3], v!((Command::Delete.code(), 2, 0)));
        // unmodified given records produce no command at all
        let untouched = O2MValue::new(vec![entry(1, &[]), entry(2, &[])]).unwrap();
        assert!(untouched.to_commands().unwrap().is_empty());
    }

    #[test]
    fn test_m2m_to_commands() {
        // given ids [1, 2]: 1 modified, 2 unlinked, 3 linked, one created
        let mut value = M2MValue::new(vec![entry(1, &[("name", v!("a"))]), entry(2, &[])]).unwrap();
        let mut changes = UpdateDict::new();
        changes.insert("name", UpdateValue::Value(v!("A")));
        changes.mark_changed("name");
        value.update(&X2MKey::Id(1), changes, &[]).unwrap();
        value.remove(&X2MKey::Id(2)).unwrap();
        value.add(X2MKey::Id(3), entry(3, &[])).unwrap();
        value.create({
            let mut vals = UpdateDict::new();
            vals.insert("name", UpdateValue::Value(v!("new")));
            vals
        });

        let commands = value.to_commands().unwrap();
        // data order: (UPDATE, 1, changed only), (LINK, 3, 0),
        // (CREATE, virtual, changed only), then (UNLINK, 2, 0)
        assert_eq!(commands.len(), 4, "{commands:?}");
        // the modified record sends only its changed values
        let update = commands[0].as_slice().unwrap();
        assert_eq!(update[0], v!(Command::Update.code()));
        assert_eq!(update[1], v!(1));
        let payload = update[2].as_object().unwrap();
        assert_eq!(payload.len(), 1);
        assert_eq!(payload.get("name").cloned(), Some(v!("A")));
        // the newly linked record is LINKed
        assert_eq!(commands[1], v!((Command::Link.code(), 3, 0)));
        // CREATE payload holds only the changed items
        let created = commands[2].as_slice().unwrap();
        assert_eq!(created[0], v!(Command::Create.code()));
        let payload = created[2].as_object().unwrap();
        assert_eq!(payload.len(), 1);
        assert_eq!(payload.get("name").cloned(), Some(v!("new")));
        // the removed record is UNLINKed, not deleted
        assert_eq!(commands[3], v!((Command::Unlink.code(), 2, 0)));
    }

    #[test]
    fn test_m2m_nested_x2m_to_commands() {
        // a changed item holding a nested x2many value is converted with its
        // own to_commands() (form.py:836)
        let mut value = M2MValue::new(vec![entry(1, &[])]).unwrap();
        let mut nested = M2MValue::new(vec![entry(7, &[])]).unwrap();
        nested.remove(&X2MKey::Id(7)).unwrap(); // unlink of 7
        let mut changes = UpdateDict::new();
        changes.insert("tag_ids", UpdateValue::M2M(nested));
        changes.mark_changed("tag_ids");
        value.update(&X2MKey::Id(1), changes, &[]).unwrap();
        let commands = value.to_commands().unwrap();
        let payload = commands[0].as_slice().unwrap()[2].as_object().unwrap();
        let nested_cmds = payload.get("tag_ids").unwrap().as_slice().unwrap();
        assert_eq!(nested_cmds.len(), 1);
        assert_eq!(nested_cmds[0], v!((Command::Unlink.code(), 7, 0)));
    }
}
