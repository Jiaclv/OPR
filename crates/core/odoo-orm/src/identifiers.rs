//! Port of `odoo/orm/identifiers.py` (unit: orm-domain).
//!
//! The Python `NewId` gives each record under construction an identity through
//! `id(self)` (the CPython object address), plus an optional `origin` (the id
//! of the record it originates from) and an optional `ref` (any value). Rust
//! has no object address to lean on, so the port gives each instance a
//! [`uuid::Uuid`]: equality and hashing are by uuid, and `origin` / `ref` are
//! plain payload the ORM reads to resolve the real record.
//!
//! A `NewId` travels through `odoo::Value` as a `Value::Object` carrying the
//! reserved key `__new_id__` (see [`NewId::to_value`]): command triples,
//! relational cache values and onchange payloads all rely on that convention
//! to move new ids around as ordinary dynamic values.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

use uuid::Uuid;

use odoo::prelude::*;

/// The reserved object key marking a value that carries a `NewId`
/// (see [`NewId::to_value`]).
pub const NEW_ID_KEY: &str = "__new_id__";

/// Pseudo-ids for new records, encapsulating an optional origin id (actual
/// record id) and an optional reference (any value).
///
/// Python compares two `NewId`s by their `origin` / `ref` payload (`__eq__`).
/// The Rust port compares by identity (the same uuid): the ORM hands out one
/// `NewId` per record under construction, and keeps that same instance (with
/// its identity) for the whole life of the record, so identity is a strictly
/// stronger criterion than Python's payload match.
#[derive(Clone, Debug, Eq)]
pub struct NewId {
    /// The identity of the record under construction (Python: `id(self)`).
    uuid: Uuid,
    /// The id of the record this new record originates from, if any.
    origin: Option<i64>,
    /// An arbitrary reference (Python `ref`, used by `onchange` to link new
    /// lines across payloads).
    ref_: Option<String>,
}

impl NewId {
    /// `NewId()`: a fresh identity, without origin nor reference.
    pub fn new() -> Self {
        Self { uuid: Uuid::new_v4(), origin: None, ref_: None }
    }

    /// `NewId(origin)`: a fresh identity carrying the id of the record this
    /// new record originates from.
    pub fn with_origin(origin: i64) -> Self {
        Self { uuid: Uuid::new_v4(), origin: Some(origin), ref_: None }
    }

    /// `NewId(ref)`: a fresh identity carrying an arbitrary reference.
    pub fn with_ref(ref_: impl Into<String>) -> Self {
        Self { uuid: Uuid::new_v4(), origin: None, ref_: Some(ref_.into()) }
    }

    /// `NewId(origin, ref)`: a fresh identity carrying both payload
    /// (`models.py` builds these in `new()` with an origin record and a ref).
    pub fn with_origin_and_ref(origin: i64, ref_: impl Into<String>) -> Self {
        Self { uuid: Uuid::new_v4(), origin: Some(origin), ref_: Some(ref_.into()) }
    }

    /// The actual record id this new record originates from (`self.origin`).
    pub fn origin(&self) -> Option<i64> {
        self.origin
    }

    /// The arbitrary reference (`self.ref`).
    pub fn ref_(&self) -> Option<&str> {
        self.ref_.as_deref()
    }

    /// Always `True`: a `NewId` is by definition not in the database yet.
    pub fn is_new(&self) -> bool {
        true
    }

    /// `__bool__`: a `NewId` is always falsy, whatever payload it carries.
    pub fn is_truthy(&self) -> bool {
        false
    }

    /// `__str__`: `"NewId_"` followed by `repr(origin or ref)`, or the uuid
    /// hex when there is no payload (Python: `hex(id(self))`).
    pub fn py_str(&self) -> String {
        let id_part = match (self.origin, &self.ref_) {
            (Some(origin), _) => Value::from(origin).py_repr(),
            (None, Some(ref_)) => Value::from(ref_.as_str()).py_repr(),
            (None, None) => format!("0x{}", self.uuid.simple()),
        };
        format!("NewId_{id_part}")
    }

    /// The `Value` a `NewId` travels in: a `Value::Object` with the reserved
    /// key `__new_id__` holding the identity uuid, and `"origin"` / `"ref"`
    /// (null when absent):
    /// `{"__new_id__": "<uuid>", "origin": <int|null>, "ref": <str|null>}`.
    ///
    /// The whole ORM relies on this convention: command triples, relational
    /// cache values and onchange payloads may all carry new ids through
    /// ordinary `Value`s. Note the resulting object is *truthy* (a non-empty
    /// object), unlike Python's `bool(NewId) == False`: code that tests an id
    /// must go through [`Id::is_truthy`], not on the `Value` itself.
    pub fn to_value(&self) -> Value {
        let mut obj = Object::new();
        obj.insert(NEW_ID_KEY.to_string(), Value::from(self.uuid.to_string()));
        obj.insert("origin".to_string(), self.origin.map(Value::Int).unwrap_or(null));
        obj.insert("ref".to_string(), match &self.ref_ {
            Some(ref_) => Value::from(ref_.as_str()),
            None => null,
        });
        Value::Object(obj)
    }

    /// Recognise a `NewId` carried in a `Value` (the inverse of
    /// [`NewId::to_value`]); `None` for any other value.
    pub fn from_value(v: &Value) -> Option<NewId> {
        let obj = v.as_object()?;
        let uuid = Uuid::parse_str(obj.get(NEW_ID_KEY)?.as_str()?).ok()?;
        let origin = obj.get("origin").and_then(Value::as_i64);
        let ref_ = obj.get("ref").and_then(Value::as_str).map(str::to_string);
        Some(NewId { uuid, origin, ref_ })
    }
}

impl Default for NewId {
    fn default() -> Self {
        Self::new()
    }
}

/// `__eq__`: two `NewId`s are equal when they are the same identity (the same
/// uuid), whatever payload they carry.
impl PartialEq for NewId {
    fn eq(&self, other: &Self) -> bool {
        self.uuid == other.uuid
    }
}

/// `__hash__`: the hash of the identity.
impl Hash for NewId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.uuid.hash(state);
    }
}

impl fmt::Display for NewId {
    /// `__repr__`: `<NewId origin=5>`, `<NewId ref='x'>`, or `<NewId 0x..>`
    /// when there is no payload (the uuid stands in for CPython's object
    /// address in `"<NewId 0x%x>" % id(self)`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(origin) = self.origin {
            write!(f, "<NewId origin={origin}>")
        } else if let Some(ref_) = &self.ref_ {
            write!(f, "<NewId ref={}>", Value::from(ref_.as_str()).py_repr())
        } else {
            write!(f, "<NewId 0x{}>", self.uuid.simple())
        }
    }
}

/// `__lt__` (with `functools.total_ordering` filling the other operators):
/// the expected order is `1, NewId(1), 2, NewId(2), NewId()`. Python leaves
/// two bare `NewId`s (and two `NewId`s with equal-falsy payload) with both
/// `<` returning `False` while `==` is `False` too; this port breaks the tie
/// on the uuid so that sorting stays deterministic.
impl Ord for NewId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.origin, other.origin) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => self.uuid.cmp(&other.uuid),
        }
    }
}

impl PartialOrd for NewId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A record id: an integer in the database, or the identity of a record that
/// does not exist yet (the Python class `NewId`). This is the Rust `IdType`
/// (`int | NewId | str`): the `str` arm of the Python alias has no equivalent
/// here, record ids are integers.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    /// A record in the database.
    Db(i64),
    /// A record that does not exist yet.
    New(NewId),
}

impl Id {
    /// The database id, or `None` for a new id (`int(NewId)` raises
    /// `TypeError` in Python; the recordset `int_ids()` turns that into a
    /// `MissingError`).
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Id::Db(id) => Some(*id),
            Id::New(_) => None,
        }
    }

    /// `bool(id_)`: a new id is falsy, as is a database id `0`.
    pub fn is_truthy(&self) -> bool {
        match self {
            Id::Db(id) => *id != 0,
            Id::New(_) => false,
        }
    }

    /// `id_.origin`: the actual id of a new id; `None` for a real id. This is
    /// the `id_ or id_.origin` idiom of the Python ORM (`OriginIds`, the
    /// cache...).
    pub fn origin(&self) -> Option<i64> {
        match self {
            Id::Db(_) => None,
            Id::New(new_id) => new_id.origin,
        }
    }

    /// Whether this is a new id (not in the database yet).
    pub fn is_new(&self) -> bool {
        matches!(self, Id::New(_))
    }

    /// The `Value` the id travels in: an `Int`, or the reserved
    /// `__new_id__`-object of [`NewId::to_value`] for a new id.
    pub fn to_value(&self) -> Value {
        match self {
            Id::Db(id) => Value::Int(*id),
            Id::New(new_id) => new_id.to_value(),
        }
    }

    /// Read an id out of a `Value`: the reserved `__new_id__`-object gives a
    /// [`Id::New`], an integer gives a [`Id::Db`]. An error for anything else
    /// (Python simply does not accept other values as ids).
    pub fn from_value(v: &Value) -> OdooResult<Id> {
        if let Some(new_id) = NewId::from_value(v) {
            return Ok(Id::New(new_id));
        }
        match v.as_i64() {
            Some(id) => Ok(Id::Db(id)),
            None => Err(OdooError::internal(format!(
                "expected a record id (int or NewId), got {}",
                v.py_repr()
            ))),
        }
    }
}

/// Python sorts mixed id lists through `NewId.__lt__` (total_ordering): the
/// expected order is `1, NewId(1), 2, NewId(2), NewId()`. Ids of different
/// kinds are never equal, so `Db(i) < New(n)` exactly when `n >= i`.
impl Ord for Id {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Id::Db(a), Id::Db(b)) => a.cmp(b),
            (Id::Db(i), Id::New(n)) => {
                if n.origin.is_some_and(|o| o < *i) {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
            (Id::New(n), Id::Db(i)) => {
                if n.origin.is_some_and(|o| o < *i) {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            (Id::New(a), Id::New(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for Id {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// `IdType = int | NewId | str`: the kinds of values the ORM may hold in
/// `_ids` — in the Rust port always an [`Id`].
pub type IdType = Id;

impl Default for Id {
    /// The unset placeholder: a falsy database id `0` (Python has no
    /// default; `Default` exists so that `unwrap_or_default()` works on id
    /// collections).
    fn default() -> Id {
        Id::Db(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_id_equality_is_identity() {
        let a = NewId::with_origin(1);
        let b = NewId::with_origin(1);
        // Same payload, different identities: equal in Python, not here.
        assert_ne!(a, b);
        let mut c = a.clone();
        c = NewId::from_value(&c.to_value()).unwrap();
        assert_eq!(a, c); // same uuid survives a Value round-trip
        let d = NewId::with_origin(2);
        assert_ne!(a, d);
    }

    #[test]
    fn new_id_is_falsy() {
        assert!(!NewId::new().is_truthy());
        assert!(!NewId::with_origin(1).is_truthy());
        assert!(!NewId::with_ref("x").is_truthy());
        assert!(NewId::new().is_new());
    }

    #[test]
    fn new_id_repr_and_str() {
        let with_origin = NewId::with_origin(5);
        assert_eq!(format!("{with_origin}"), "<NewId origin=5>");
        assert_eq!(with_origin.py_str(), "NewId_5");

        let with_ref = NewId::with_ref("abc");
        assert_eq!(format!("{with_ref}"), "<NewId ref='abc'>");
        assert_eq!(with_ref.py_str(), "NewId_'abc'");

        let bare = NewId::new();
        let repr = format!("{bare}");
        assert!(repr.starts_with("<NewId 0x"), "{repr}");
        assert!(bare.py_str().starts_with("NewId_0x"), "{}", bare.py_str());

        // repr(origin or ref): the origin wins over the ref
        let both = NewId::with_origin_and_ref(7, "line_1");
        assert_eq!(format!("{both}"), "<NewId origin=7>");
        assert_eq!(both.py_str(), "NewId_7");
        assert_eq!(both.origin(), Some(7));
        assert_eq!(both.ref_(), Some("line_1"));
    }

    #[test]
    fn new_id_order() {
        // expected order: 1, NewId(1), 2, NewId(2), NewId()
        let bare1 = NewId::new();
        let bare2 = NewId::new();
        let new1 = NewId::with_origin(1);
        let new2 = NewId::with_origin(2);
        assert!(new1 < new2);
        assert!(bare1 >= new1); // bare NewIds sort last
        // two bare NewIds tie-break deterministically on the uuid (either order)
        let ord = bare1.cmp(&bare2);
        assert_eq!(bare2.cmp(&bare1), ord.reverse());
    }

    #[test]
    fn id_order_matches_python() {
        // expected order: 1, NewId(1), 2, NewId(2), NewId()
        let ids = vec![Id::New(NewId::new()), Id::Db(2), Id::New(NewId::with_origin(1)), Id::Db(1), Id::New(NewId::with_origin(2))];
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(sorted[0], Id::Db(1));
        assert_eq!(sorted[1], ids[2]); // NewId(1): equality is identity
        assert_eq!(sorted[2], Id::Db(2));
        assert_eq!(sorted[3], ids[4]); // NewId(2)
        assert!(sorted[4].origin().is_none()); // the bare NewId, last
        assert_eq!(sorted[4], ids[0]);
    }

    #[test]
    fn id_truthiness() {
        assert!(Id::Db(1).is_truthy());
        assert!(!Id::Db(0).is_truthy());
        assert!(!Id::New(NewId::with_origin(1)).is_truthy());
        assert_eq!(Id::Db(5).as_i64(), Some(5));
        assert_eq!(Id::Db(5).origin(), None);
        assert_eq!(Id::New(NewId::with_origin(5)).origin(), Some(5));
    }

    #[test]
    fn id_value_roundtrip() {
        let db_id = Id::Db(42);
        assert_eq!(Id::from_value(&db_id.to_value()).unwrap(), db_id);

        let new_id = Id::New(NewId::with_origin_and_ref(42, "line"));
        let round = Id::from_value(&new_id.to_value()).unwrap();
        assert_eq!(round, new_id);
        assert_eq!(round.origin(), Some(42));
        assert_eq!(Id::New(NewId::from_value(&round.to_value()).unwrap()).origin(), Some(42));

        // a plain new id with a ref only
        let ref_only = Id::New(NewId::with_ref("r1"));
        assert_eq!(Id::from_value(&ref_only.to_value()).unwrap(), ref_only);

        // anything else is an error
        assert!(Id::from_value(&v!("nope")).is_err());
        assert!(Id::from_value(&v!([1])).is_err());
        // ... and foreign objects are not NewIds
        assert_eq!(NewId::from_value(&v!({"origin": 1})), None);
    }
}
