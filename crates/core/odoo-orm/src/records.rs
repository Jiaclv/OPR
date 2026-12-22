//! Port of the recordset type and its basic operations
//! (docs/ORM_DESIGN.md §6; Rust only — the Python original is
//! `odoo/orm/models.py`, the recordset methods at lines 5358-6275).
//!
//! A `Records` is Python's `self` in model methods: an ordered collection of
//! records of one model, in one environment. The ids may be database ids or
//! new ids (records under construction). Equality, the operators `+ - & |`,
//! the ordering comparisons and `Display` (Python's `__repr__`) follow
//! `models.py`.
//!
//! The field reads/writes (`get` / `set` / `recs`) and the dispatcher `call`
//! belong to unit orm-records; their signatures are declared here and are
//! `todo!()`.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::{Add, BitAnd, BitOr, Sub};
use std::sync::Arc;

use odoo::prelude::*;

use crate::environments::Environment;
use crate::identifiers::{Id, NewId};
use crate::method::{MethodCtx, Ret};
use crate::model_class::ModelClass;

/// The kinds of values `browse` accepts (Python:
/// `browse(int | Iterable[IdType])`).
pub trait IntoIds {
    /// The ids, in order.
    fn into_ids(self) -> Vec<Id>;
}

impl IntoIds for () {
    fn into_ids(self) -> Vec<Id> {
        Vec::new()
    }
}

impl IntoIds for i64 {
    fn into_ids(self) -> Vec<Id> {
        vec![Id::Db(self)]
    }
}

impl IntoIds for Id {
    fn into_ids(self) -> Vec<Id> {
        vec![self]
    }
}

impl IntoIds for NewId {
    fn into_ids(self) -> Vec<Id> {
        vec![Id::New(self)]
    }
}

impl IntoIds for Vec<i64> {
    fn into_ids(self) -> Vec<Id> {
        self.into_iter().map(Id::Db).collect()
    }
}

impl IntoIds for Vec<Id> {
    fn into_ids(self) -> Vec<Id> {
        self
    }
}

impl IntoIds for &[i64] {
    fn into_ids(self) -> Vec<Id> {
        self.iter().copied().map(Id::Db).collect()
    }
}

impl IntoIds for &[Id] {
    fn into_ids(self) -> Vec<Id> {
        self.to_vec()
    }
}

impl<const N: usize> IntoIds for [i64; N] {
    fn into_ids(self) -> Vec<Id> {
        self.into_iter().map(Id::Db).collect()
    }
}

impl<const N: usize> IntoIds for [Id; N] {
    fn into_ids(self) -> Vec<Id> {
        self.into_iter().collect()
    }
}

/// The context updates `with_context` accepts (Python
/// `with_context(ctx=None, /, **overrides)`):
///
/// - `&Object` / `Object` add keys to the current context
///   (`with_context(key=value)`);
/// - [`ContextReplace`] replaces the whole context (`with_context({...})`);
/// - `()` keeps the current context (`with_context()`).
pub trait IntoContext {
    /// The new context, given the current one.
    fn into_context(self, current: &Object) -> Object;
}

impl IntoContext for () {
    fn into_context(self, current: &Object) -> Object {
        current.clone()
    }
}

impl IntoContext for Object {
    fn into_context(self, current: &Object) -> Object {
        let mut context = current.clone();
        for (key, value) in self {
            context.insert(key, value);
        }
        context
    }
}

impl IntoContext for &Object {
    fn into_context(self, current: &Object) -> Object {
        self.clone().into_context(current)
    }
}

/// `with_context({...})`: replace the whole context.
pub struct ContextReplace(pub Object);

impl IntoContext for ContextReplace {
    fn into_context(self, _current: &Object) -> Object {
        self.0
    }
}

/// A recordset: `self` in a model method (contract §6). Cloning a recordset
/// never copies the ids.
#[derive(Clone)]
pub struct Records {
    /// The environment of the recordset (`self.env`).
    env: Environment,
    /// The composed model class (Python: `type(self)`, the registry class).
    class: Arc<ModelClass>,
    /// The ids of the records, in order (`self._ids`).
    ids: Arc<[Id]>,
}

impl Records {
    /// `Model.__init__(env, ids, prefetch_ids)`: a recordset of ``ids`` in
    /// ``env``, on the composed class ``class``.
    pub fn new(env: Environment, class: Arc<ModelClass>, ids: impl IntoIds) -> Records {
        Records { env, class, ids: ids.into_ids().into() }
    }

    /// `self.env`.
    pub fn env(&self) -> &Environment {
        &self.env
    }

    /// `self._name`.
    pub fn model_name(&self) -> &str {
        &self.class.name
    }

    /// The composed model class (Python `type(self)`, minus the instance).
    pub fn class(&self) -> &Arc<ModelClass> {
        &self.class
    }

    /// `self._ids`.
    pub fn ids(&self) -> &[Id] {
        &self.ids
    }

    /// `self.ids`: the list of actual record ids. A new id has no database id
    /// (`int(NewId)` raises); the port raises the `MissingError` the contract
    /// §6 gives `int_ids` for such ids.
    pub fn int_ids(&self) -> OdooResult<Vec<i64>> {
        let mut ids = Vec::with_capacity(self.ids.len());
        for id in self.ids.iter() {
            match id.as_i64() {
                Some(db_id) => ids.push(db_id),
                None => {
                    return Err(OdooError::missing(format!(
                        "recordset {} contains new records without a database id",
                        self,
                    )));
                }
            }
        }
        Ok(ids)
    }

    /// `self.id` on a singleton: its id (a database id or a new id).
    pub fn id(&self) -> OdooResult<Id> {
        self.ensure_one()?;
        Ok(self.ids[0].clone())
    }

    /// `len(self)`.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// `bool(self)`: whether the recordset is nonempty.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// `self.ensure_one()`: verify that the recordset holds a single record.
    ///
    /// Python raises `ValueError("Expected singleton: %s")` when it does not.
    pub fn ensure_one(&self) -> OdooResult<()> {
        if self.ids.len() == 1 {
            return Ok(());
        }
        Err(OdooError::internal(format!("Expected singleton: {self}")))
    }

    /// `for rec in self`: iterate over the recordset, one record at a time.
    /// As in Python, a singleton iteration yields ``self`` itself.
    pub fn iter(&self) -> impl Iterator<Item = Records> + '_ {
        let env = self.env.clone();
        let class = Arc::clone(&self.class);
        let ids = Arc::clone(&self.ids);
        let single = self.ids.len() <= 1;
        let snapshot: Vec<Id> = ids.to_vec();
        snapshot.into_iter().map(move |id| {
            if single {
                Records { env: env.clone(), class: Arc::clone(&class), ids: Arc::clone(&ids) }
            } else {
                Records { env: env.clone(), class: Arc::clone(&class), ids: Arc::from([id]) }
            }
        })
    }

    /// `self.browse(ids)`: a recordset for the ids provided as parameter in
    /// the current environment.
    ///
    /// Python asserts "Invalid falsy real id" when the ids contain the id `0`
    /// (a real id may not be falsy); the port panics with the same message,
    /// since `browse` cannot fail in its Python signature.
    pub fn browse(&self, ids: impl IntoIds) -> Records {
        let ids = ids.into_ids();
        // Python: `assert all(ids) or all(isinstance(x, NewId) or x for x in ids)`
        if ids.iter().any(|id| matches!(id, Id::Db(0))) {
            panic!("Invalid falsy real id");
        }
        Records::new(self.env.clone(), Arc::clone(&self.class), ids)
    }

    /// `self.env[name]`: an empty recordset of the given model. Python raises
    /// `KeyError` for an unknown model; the port panics (the model is expected
    /// to exist), like [`Environment::model`].
    pub fn model(&self, name: &str) -> Records {
        self.env.model(name)
    }

    /// `self.with_env(env)`: a new version of this recordset attached to the
    /// provided environment.
    pub fn with_env(&self, env: Environment) -> Records {
        Records::new(env, Arc::clone(&self.class), self.ids.to_vec())
    }

    /// `self.with_context(...)`: a new version of this recordset attached to
    /// an extended (or replaced) context — see [`IntoContext`].
    ///
    /// As in Python, a context without `'allowed_company_ids'` built from a
    /// context that has it keeps the value, and a `'company'` key warns about
    /// its special meaning in `@depends_context`.
    pub fn with_context(&self, ctx: impl IntoContext) -> Records {
        let mut context = ctx.into_context(self.env.context());
        if let Some(_company) = context.get("company") {
            log::warn!(
                "Context key 'company' is not recommended, because of its special meaning in @depends_context."
            );
        }
        if !context.contains_key("allowed_company_ids") {
            if let Some(allowed) = self.env.context().get("allowed_company_ids") {
                // Force 'allowed_company_ids' to be kept when context is
                // overridden without 'allowed_company_ids'
                context.insert("allowed_company_ids".to_string(), allowed.clone());
            }
        }
        let env = self.env.derived(None, Some(context), None).expect("derived environment");
        self.with_env(env)
    }

    /// `self.sudo(flag)`: a new version of this recordset with superuser mode
    /// enabled or disabled. The superuser mode does not change the current
    /// user, and simply bypasses access rights checks.
    pub fn sudo(&self, flag: bool) -> Records {
        if flag == self.env.su() {
            return self.clone();
        }
        let env = self.env.derived(None, None, Some(flag)).expect("derived environment");
        self.with_env(env)
    }

    /// `Model.new(values, origin, ref)`: a new record instance attached to the
    /// current environment and initialized with ``values``. The record is not
    /// created in database, it only exists in memory.
    ///
    /// Named `new_record` because the constructor [`Records::new`] already
    /// took the name.
    pub async fn new_record(
        &self,
        values: Object,
        origin: Option<&Records>,
        ref_: Option<String>,
    ) -> OdooResult<Records> {
        if self.class.is_abstract() {
            return Err(OdooError::internal(format!(
                "Cannot instantiate abstract model {}",
                self.model_name(),
            )));
        }
        let origin_id = match origin {
            Some(origin) => {
                origin.ensure_one()?;
                Some(origin.ids[0].clone())
            }
            None => None,
        };
        let new_id = match (origin_id, ref_) {
            (Some(Id::Db(origin)), Some(ref_)) => NewId::with_origin_and_ref(origin, ref_),
            (Some(Id::New(new_id)), Some(_)) => {
                // Python passes both the (possibly new) origin and the ref to
                // NewId(); the port's NewId carries only an i64 origin, so a
                // new id is kept as is.
                new_id
            }
            (Some(origin_id), None) => match origin_id {
                Id::Db(origin) => NewId::with_origin(origin),
                Id::New(new_id) => new_id,
            },
            (None, Some(ref_)) => NewId::with_ref(ref_),
            (None, None) => NewId::new(),
        };
        let record = self.browse(vec![Id::New(new_id)]);
        // Python: `record._update_cache(values, validate=False)` (models.py:5942)
        record.update_cache(values, false).await?;
        Ok(record)
    }

    //
    // Set operations (models.py:6017-6123)
    //

    /// The model-name check the operators do (`inconsistent models in: ...`).
    fn check_same_model(&self, other: &Records, operator: &str) -> OdooResult<()> {
        if other.model_name() != self.model_name() {
            return Err(OdooError::internal(format!(
                "inconsistent models in: {self} {operator} {other}",
            )));
        }
        Ok(())
    }

    /// `self + other` (`__add__`): the concatenation of two recordsets.
    /// Duplicates are kept; an empty ``other`` returns ``self``.
    pub fn concat_one(&self, other: &Records) -> OdooResult<Records> {
        self.check_same_model(other, "+")?;
        if other.is_empty() {
            return Ok(self.clone());
        }
        let mut ids = self.ids.to_vec();
        ids.extend(other.ids.iter().cloned());
        Ok(Records::new(self.env.clone(), Arc::clone(&self.class), ids))
    }

    /// `self.concat(it)`: the concatenation of ``self`` with all the
    /// arguments.
    pub fn concat(&self, it: impl IntoIterator<Item = Records>) -> OdooResult<Records> {
        let mut ids = self.ids.to_vec();
        for arg in it {
            self.check_same_model(&arg, "+")?;
            ids.extend(arg.ids.iter().cloned());
        }
        Ok(Records::new(self.env.clone(), Arc::clone(&self.class), ids))
    }

    /// `self | other` (`__or__`): the union of two recordsets, first
    /// occurrence order preserved, duplicates removed. An empty ``other``
    /// returns ``self``.
    pub fn union_one(&self, other: &Records) -> OdooResult<Records> {
        self.check_same_model(other, "|")?;
        if other.is_empty() {
            return Ok(self.clone());
        }
        let mut ids = self.ids.to_vec();
        ids.extend(other.ids.iter().cloned());
        let ids = unique_ids(ids);
        Ok(Records::new(self.env.clone(), Arc::clone(&self.class), ids))
    }

    /// `self.union(it)`: the union of ``self`` with all the arguments, first
    /// occurrence order preserved.
    pub fn union(&self, it: impl IntoIterator<Item = Records>) -> OdooResult<Records> {
        let mut ids = self.ids.to_vec();
        for arg in it {
            self.check_same_model(&arg, "|")?;
            ids.extend(arg.ids.iter().cloned());
        }
        let ids = unique_ids(ids);
        Ok(Records::new(self.env.clone(), Arc::clone(&self.class), ids))
    }

    /// `self & other` (`__and__`): the intersection of two recordsets, first
    /// occurrence order preserved.
    pub fn intersect(&self, other: &Records) -> OdooResult<Records> {
        self.check_same_model(other, "&")?;
        let other_ids: std::collections::HashSet<&Id> = other.ids.iter().collect();
        let mut seen = std::collections::HashSet::new();
        let ids: Vec<Id> = self
            .ids
            .iter()
            .filter(|id| other_ids.contains(id) && seen.insert((*id).clone()))
            .cloned()
            .collect();
        Ok(Records::new(self.env.clone(), Arc::clone(&self.class), ids))
    }

    /// `self - other` (`__sub__`): the records of ``self`` that are not in
    /// ``other``, recordset order preserved.
    ///
    /// Named `difference` (Python: `__sub__`): an inherent method may not be
    /// named `sub`, the `std::ops::Sub` trait method shadows it at every
    /// call site.
    pub fn difference(&self, other: &Records) -> OdooResult<Records> {
        self.check_same_model(other, "-")?;
        let other_ids: std::collections::HashSet<&Id> = other.ids.iter().collect();
        let ids: Vec<Id> = self.ids.iter().filter(|id| !other_ids.contains(id)).cloned().collect();
        Ok(Records::new(self.env.clone(), Arc::clone(&self.class), ids))
    }

    //
    // Ordering comparisons (models.py:6134-6171): Python compares the ids as
    // sets — a partial order (proper subset / superset). The port exposes
    // `py_cmp`, returning `None` where Python's comparison is incomparable,
    // and `Ordering::Equal` when both hold the same set of ids.
    //

    /// `self < other` / `self > other` / ...: the partial order on the ids as
    /// sets; `None` when the sets overlap without containing each other, or
    /// when the models differ (Python returns `NotImplemented`).
    pub fn py_cmp(&self, other: &Records) -> OdooResult<Option<std::cmp::Ordering>> {
        use std::cmp::Ordering;
        if self.model_name() != other.model_name() {
            return Ok(None);
        }
        let mine: std::collections::HashSet<&Id> = self.ids.iter().collect();
        let theirs: std::collections::HashSet<&Id> = other.ids.iter().collect();
        let (subset, superset) = (mine.is_subset(&theirs), mine.is_superset(&theirs));
        Ok(match (subset, superset) {
            (true, true) => Some(Ordering::Equal),
            (true, false) => Some(Ordering::Less),
            (false, true) => Some(Ordering::Greater),
            (false, false) => None,
        })
    }
}

/// `dict.fromkeys(...)` / `dict.fromkeys(ids)`: keep the first occurrence of
/// each id.
fn unique_ids(ids: Vec<Id>) -> Vec<Id> {
    let mut seen = std::collections::HashSet::new();
    ids.into_iter().filter(|id| seen.insert(id.clone())).collect()
}

/// `__eq__` of the port (contract §6): same environment (identity), same
/// model, same ids in the same order. Python compares the ids as *sets* and
/// ignores the environment; the contract fixes the stronger equality, and
/// sorting/deduplication code relies on it.
impl PartialEq for Records {
    fn eq(&self, other: &Records) -> bool {
        Environment::ptr_eq(&self.env, &other.env)
            && Arc::ptr_eq(&self.class, &other.class)
            && self.ids == other.ids
    }
}

impl Eq for Records {}

/// `__hash__`: the hash of the identity parts (Python hashes the model name
/// and the frozenset of ids).
impl Hash for Records {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (Arc::as_ptr(&self.class) as *const u8 as usize).hash(state);
        (Arc::as_ptr(&self.env.0) as *const u8 as usize).hash(state);
        self.ids.hash(state);
    }
}

impl Add for Records {
    type Output = Records;

    /// `self + other`: the concatenation. Python raises `TypeError` on
    /// inconsistent models; the port panics with the same message (the
    /// operator cannot fail).
    fn add(self, other: Records) -> Records {
        self.concat_one(&other).expect("inconsistent models in recordset concatenation")
    }
}

impl BitOr for Records {
    type Output = Records;

    /// `self | other`: the union, duplicates removed.
    fn bitor(self, other: Records) -> Records {
        self.union_one(&other).expect("inconsistent models in recordset union")
    }
}

impl BitAnd for Records {
    type Output = Records;

    /// `self & other`: the intersection.
    fn bitand(self, other: Records) -> Records {
        self.intersect(&other).expect("inconsistent models in recordset intersection")
    }
}

impl Sub for Records {
    type Output = Records;

    /// `self - other`: the difference.
    fn sub(self, other: Records) -> Records {
        self.difference(&other).expect("inconsistent models in recordset difference")
    }
}

impl fmt::Display for Records {
    /// `__repr__`: `f"{self._name}{self._ids!r}"` — the model name followed by
    /// the Python repr of the id tuple, e.g. `res.partner(7, 18, 12)`,
    /// `res.partner(7,)` and `res.partner()`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.model_name())?;
        for (index, id) in self.ids.iter().enumerate() {
            if index > 0 {
                write!(f, ", ")?;
            }
            match id {
                Id::Db(id) => write!(f, "{id}")?,
                Id::New(new_id) => write!(f, "{new_id}")?,
            }
        }
        // Python writes the trailing comma of a one-element tuple repr
        if self.ids.len() == 1 {
            write!(f, ",")?;
        }
        write!(f, ")")
    }
}

impl fmt::Debug for Records {
    /// Same as `Display` (Python's `__repr__` is the debug form).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Records {
    //
    // Field access and dispatch — declared here, implemented by unit
    // orm-records (models_recordset, models_read, ...).
    //

    /// `rec.field`: the value of the field for a singleton recordset (in the
    /// cache, computed or fetched). `get` on a non-singleton recordset is an
    /// error, like Python; use `mapped`. A relational field returns ids
    /// (`Int` or a list of `Int`); use [`Records::recs`] to navigate.
    pub async fn get(&self, field: &str) -> OdooResult<Value> {
        // models.py:6191 `__getitem__` with a string key: one must call the
        // field's getter (`Field.__get__`, fields.py:1816 — implemented in
        // models_recordset.rs). Box::pin cuts the async cycle: the cache-miss
        // path of `field_get` fetches from the database, whose reads go
        // through `get` again (the sort keys, e.g.)
        let field = self.class.get_field(field)?;
        Box::pin(self.field_get(&field)).await
    }

    /// `rec.relational_field`: the value of a relational field as a
    /// recordset.
    pub async fn recs(&self, field: &str) -> OdooResult<Records> {
        // models.py:6191, the multi-record relational `__get__`
        // (fields_relational.py:41): gather the ids of every record and
        // browse the comodel with them
        let field = self.class.get_field(field)?;
        let Some(comodel) = field.comodel() else {
            return Err(OdooError::internal(format!(
                "field {field:?} of model {:?} is not relational",
                self.model_name(),
            )));
        };
        let mut ids = Vec::with_capacity(self.len());
        for record in self.iter() {
            // Box::pin cuts the async cycle of the field conversions: a
            // relational conversion may navigate through `recs` again (the
            // currency lookup of a monetary field, e.g.)
            let value = Box::pin(record.field_get(field)).await?;
            match &value {
                Value::Null | Value::Bool(false) => {}
                Value::Array(items) => {
                    for item in items {
                        ids.push(Id::from_value(item)?);
                    }
                }
                // an id, or a new-id object (identifiers.rs)
                _ => ids.push(Id::from_value(&value)?),
            }
        }
        Ok(self.env.model(comodel).browse(ids))
    }

    /// `rec.field = value`: write the value to the cache; it stays dirty
    /// until `flush`, exactly as in Python.
    pub async fn set(&self, field: &str, value: impl Into<Value>) -> OdooResult<()> {
        // models.py:6212 `__setitem__`: one must call the field's setter
        // (`Field.__set__`, fields.py:1994 — implemented in
        // models_recordset.rs)
        let field = self.class.get_field(field)?;
        self.field_set(&field, value.into()).await
    }

    /// `obj.method(args, **kwargs)`: call the method by name on the
    /// recordset. The dispatcher looks up the method chain of the class, runs
    /// the most-derived implementation, and wraps the call according to the
    /// method flags (readonly, ormcache, private over RPC).
    pub async fn call(&self, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
        // docs/ORM_DESIGN.md §5: `class.methods[name]`, run `chain[0]` with a
        // `MethodCtx` positioned at index 0; `cx.call_super` walks the chain.
        let chain = match self.class.method_chain(method) {
            Some(chain) if !chain.is_empty() => Arc::clone(chain),
            _ => {
                return Err(OdooError::internal(format!(
                    "{:?} object has no attribute {:?}",
                    self.model_name(),
                    method,
                )));
            }
        };
        let first = chain.get(0).expect("non-empty chain");
        // The flags that only advertise information to the RPC layer
        // (`readonly`, `private`, `model`, `create_multi`) need no wrapping at
        // dispatch; `ormcache` wraps the call with the registry caches
        // (orm/cache.py): the port builds the method's `OrmCache` at each call
        // (Python binds it once, at decoration time) and goes through
        // `lookup` — cache hit, else compute and store.
        if let Some(spec) = &first.flags.ormcache {
            let cache = crate::cache::OrmCache::new(spec.clone(), first.name, first.func);
            return cache.lookup(self, args, kwargs).await;
        }
        let first_func = first.func;
        let mut cx = MethodCtx::new(chain, 0);
        (first_func)(self, args, kwargs, &mut cx).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::FieldDef;
    use crate::method::{Method, Params};
    use crate::model_class::{MethodChain, ModelMeta};
    use crate::registry::Registry;

    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.models.insert("res.partner".into(), Arc::new(class.clone()));
        let class2 = ModelClass::new("res.users", ModelMeta::new("res.users"));
        registry.models.insert("res.users".into(), Arc::new(class2));
        (Environment::detached(Arc::new(registry)), Arc::new(class))
    }

    fn recs_with(ids: &[i64]) -> (Environment, Records) {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), class, ids.to_vec());
        (env, recs)
    }

    #[test]
    fn test_equality_and_identity() {
        let (env, recs) = recs_with(&[1, 2, 3]);
        // same env, same model, same ids: equal
        assert_eq!(recs, recs.clone());
        assert_eq!(recs, recs.browse(vec![1, 2, 3]));
        // different ids: not equal
        assert_ne!(recs, recs.browse([1, 2]));
        // same ids in a different order: not equal (the port's ordered equality)
        assert_ne!(recs, recs.browse([3, 2, 1]));
        // a different environment: not equal
        let (env2, class2) = test_env();
        let other = Records::new(env2, class2, vec![1, 2, 3].into_ids());
        assert_ne!(recs, other);
        // new ids: identity-based
        let new_id = NewId::with_origin(5);
        let new_recs = recs.browse(vec![Id::New(new_id.clone())]);
        assert_eq!(new_recs, new_recs.clone());
        assert_ne!(new_recs, recs.browse(vec![Id::New(NewId::with_origin(5))]));
        let _ = env;
    }

    #[test]
    fn test_operators_order_and_dedup() {
        let (_, a) = recs_with(&[1, 2, 3]);
        let (_, b) = recs_with(&[3, 4]);
        // `+` keeps duplicates
        assert_eq!(a.concat_one(&b).unwrap().ids(), &[Id::Db(1), Id::Db(2), Id::Db(3), Id::Db(3), Id::Db(4)]);
        // `|` removes duplicates, first occurrence order
        assert_eq!(a.union_one(&b).unwrap().ids(), &[Id::Db(1), Id::Db(2), Id::Db(3), Id::Db(4)]);
        assert_eq!(b.union_one(&a).unwrap().ids(), &[Id::Db(3), Id::Db(4), Id::Db(1), Id::Db(2)]);
        // `&` keeps the first occurrence order of self
        assert_eq!(a.intersect(&b).unwrap().ids(), &[Id::Db(3)]);
        let (_, c) = recs_with(&[2, 1, 2, 4]);
        assert_eq!(c.intersect(&a).unwrap().ids(), &[Id::Db(2), Id::Db(1)]);
        // `-` keeps the recordset order (the inherent method is named
        // `difference`, `sub` being the std::ops::Sub trait method)
        assert_eq!(a.difference(&b).unwrap().ids(), &[Id::Db(1), Id::Db(2)]);
        assert_eq!(b.difference(&a).unwrap().ids(), &[Id::Db(4)]);
        // an empty operand short-circuits like Python
        let (_, empty) = recs_with(&[]);
        assert_eq!(a.concat_one(&empty).unwrap().ids(), a.ids());
        assert_eq!(empty.concat_one(&a).unwrap().ids(), a.ids());
        assert_eq!(a.union_one(&empty).unwrap().ids(), a.ids());
        assert_eq!(empty.union_one(&a).unwrap().ids(), a.ids());
        // concat/union over iterables
        assert_eq!(a.concat(vec![b.clone(), b.clone()]).unwrap().ids(),
            &[Id::Db(1), Id::Db(2), Id::Db(3), Id::Db(3), Id::Db(4), Id::Db(3), Id::Db(4)]);
        assert_eq!(a.union(vec![b.clone(), b.clone()]).unwrap().ids(),
            &[Id::Db(1), Id::Db(2), Id::Db(3), Id::Db(4)]);
        // inconsistent models are refused
        let (_, users) = {
            let (env, _) = recs_with(&[]);
            let class = env.registry().get_model("res.users").unwrap();
            (env.clone(), Records::new(env, class, vec![1]))
        };
        let err = a.concat_one(&users).unwrap_err();
        assert!(err.to_string().contains("inconsistent models"), "{err}");
        assert!(a.union_one(&users).is_err());
        assert!(a.intersect(&users).is_err());
        assert!(a.difference(&users).is_err());
    }

    #[test]
    fn test_operators_traits() {
        let (_, a) = recs_with(&[1, 2]);
        let (_, b) = recs_with(&[2, 3]);
        assert_eq!((a.clone() + b.clone()).ids(), &[Id::Db(1), Id::Db(2), Id::Db(2), Id::Db(3)]);
        assert_eq!((a.clone() | b.clone()).ids(), &[Id::Db(1), Id::Db(2), Id::Db(3)]);
        assert_eq!((a.clone() & b.clone()).ids(), &[Id::Db(2)]);
        assert_eq!((a.clone() - b.clone()).ids(), &[Id::Db(1)]);
    }

    #[test]
    fn test_ensure_one_and_len() {
        let (_, recs) = recs_with(&[1, 2, 3]);
        assert_eq!(recs.len(), 3);
        assert!(!recs.is_empty());
        let err = recs.ensure_one().unwrap_err();
        assert!(err.to_string().starts_with("Expected singleton: res.partner(1, 2, 3)"), "{err}");
        let (_, single) = recs_with(&[7]);
        assert!(single.ensure_one().is_ok());
        assert_eq!(single.id().unwrap(), Id::Db(7));
        assert_eq!(single.len(), 1);
        let (_, empty) = recs_with(&[]);
        assert!(empty.is_empty());
        assert!(empty.ensure_one().is_err());
    }

    #[test]
    fn test_iter() {
        let (env, recs) = recs_with(&[1, 2, 3]);
        let items: Vec<Records> = recs.iter().collect();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].ids(), &[Id::Db(1)]);
        assert_eq!(items[2].ids(), &[Id::Db(3)]);
        // iterated records share the environment of the recordset
        assert!(Environment::ptr_eq(items[0].env(), &env));
        // a singleton iterates to itself (the same ids)
        let (_, single) = recs_with(&[9]);
        let items: Vec<Records> = single.iter().collect();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0], single);
        // an empty recordset iterates to nothing
        let (_, empty) = recs_with(&[]);
        assert_eq!(empty.iter().count(), 0);
    }

    #[test]
    fn test_browse_and_int_ids() {
        let (_, recs) = recs_with(&[]);
        // from an int
        assert_eq!(recs.browse(42).ids(), &[Id::Db(42)]);
        // from an iterable
        assert_eq!(recs.browse(vec![7, 18, 12]).ids(), &[Id::Db(7), Id::Db(18), Id::Db(12)]);
        // from ids, including new ids
        let new_id = NewId::new();
        assert_eq!(recs.browse(vec![Id::New(new_id.clone()), Id::Db(1)]).ids(),
            &[Id::New(new_id), Id::Db(1)]);
        // empty
        assert!(recs.browse(()).is_empty());
        assert!(recs.browse(Vec::<i64>::new()).is_empty());
        // a falsy real id is refused (Python assert)
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| recs.browse(vec![0])));
        assert!(result.is_err());
        // int_ids: real ids only
        assert_eq!(recs.browse(vec![7, 18]).int_ids().unwrap(), vec![7, 18]);
        let new_recs = recs.browse(vec![Id::New(NewId::with_origin(5))]);
        let err = new_recs.int_ids().unwrap_err();
        assert!(err.is_user_error(), "int_ids on new ids is a MissingError");
    }

    #[test]
    fn test_display_repr() {
        let (_, recs) = recs_with(&[7, 18, 12]);
        assert_eq!(format!("{recs}"), "res.partner(7, 18, 12)");
        let (_, single) = recs_with(&[7]);
        assert_eq!(format!("{single}"), "res.partner(7,)");
        let (_, empty) = recs_with(&[]);
        assert_eq!(format!("{empty}"), "res.partner()");
        let (_, recs) = recs_with(&[]);
        let new_recs = recs.browse(vec![Id::New(NewId::with_origin(5))]);
        assert_eq!(format!("{new_recs}"), "res.partner(<NewId origin=5>,)");
    }

    #[test]
    fn test_model_and_navigation() {
        let (env, recs) = recs_with(&[1]);
        // env[name] from a recordset
        let users = recs.model("res.users");
        assert_eq!(users.model_name(), "res.users");
        assert!(users.is_empty());
        // with_env: same class/ids on another environment
        let env2 = Environment::detached(Arc::clone(env.registry()));
        let moved = recs.with_env(env2.clone());
        assert_eq!(moved.ids(), recs.ids());
        assert!(Environment::ptr_eq(moved.env(), &env2));
        // with_context adds keys to the current context
        let ctx = recs.with_context(vals! {"lang": "fr_FR"}).env().context().clone();
        assert_eq!(ctx.get("lang").and_then(Value::as_str), Some("fr_FR"));
        // with_context keeps allowed_company_ids when not overridden
        let based = recs.with_context(vals! {"allowed_company_ids": v!([1])});
        let overridden = based.with_context(vals! {"lang": "en_US"});
        assert!(overridden.env().context().contains_key("allowed_company_ids"));
        // ContextReplace replaces everything but still keeps the inherited
        // allowed_company_ids, like Python's with_context
        let replaced = based.with_context(ContextReplace(vals! {"lang": "de_DE"}));
        assert_eq!(replaced.env().context().len(), 2);
        assert_eq!(replaced.env().context().get("lang").and_then(Value::as_str), Some("de_DE"));
        // sudo toggles su through derived environments; a detached
        // environment is in superuser mode (its uid is SUPERUSER_ID, and a
        // superuser stays in superuser mode, as in Python)
        assert!(recs.env().su());
        assert!(recs.sudo(false).env().su());
        let (_, user_recs) = {
            let (env, _) = recs_with(&[]);
            let env = Environment::detached_as(Arc::clone(env.registry()), 2, false);
            let class = env.registry().get_model("res.partner").unwrap();
            let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
            (env, recs)
        };
        assert!(!user_recs.env().su());
        assert!(user_recs.sudo(true).env().su());
        assert!(!user_recs.sudo(true).sudo(false).env().su());
        assert_eq!(user_recs.sudo(false).clone(), user_recs); // same su: the same recordset
        // py_cmp: the partial order on ids as sets
        let (_, a) = recs_with(&[1, 2]);
        let (_, b) = recs_with(&[1, 2, 3]);
        let (_, c) = recs_with(&[2, 5]);
        assert_eq!(a.py_cmp(&b).unwrap(), Some(std::cmp::Ordering::Less));
        assert_eq!(b.py_cmp(&a).unwrap(), Some(std::cmp::Ordering::Greater));
        assert_eq!(a.py_cmp(&a).unwrap(), Some(std::cmp::Ordering::Equal));
        assert_eq!(a.py_cmp(&c).unwrap(), None);
    }

    #[tokio::test]
    async fn test_new_record_shape() {
        let (_, recs) = recs_with(&[5]);
        // without values: a new record with a new id
        let record = recs.new_record(Object::new(), None, None).await.unwrap();
        assert_eq!(record.len(), 1);
        let id = record.id().unwrap();
        assert!(id.is_new());
        // with an origin and a ref (NewId equality is identity, so compare
        // the payload)
        let record = recs.new_record(Object::new(), Some(&recs), Some("line1".into())).await.unwrap();
        assert_eq!(record.ids()[0].origin(), Some(5));
        let Id::New(new_id) = &record.ids()[0] else { panic!("expected a new id") };
        assert_eq!(new_id.ref_(), Some("line1"));
        // abstract models are refused
        let (env, _) = recs_with(&[]);
        let class = Arc::new(ModelClass::new("x", ModelMeta::new("x").abstract_()));
        let abstract_recs = Records::new(env, class, Vec::<Id>::new());
        let err = abstract_recs.new_record(Object::new(), None, None).await.unwrap_err();
        assert!(err.to_string().contains("abstract"), "{err}");
    }

    // The dispatcher `call` (docs/ORM_DESIGN.md §5), exercised with methods
    // written like a ported model.

    crate::method! {
        /// The base implementation, standing for a BaseModel method.
        async fn call_base(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let greeting: String = p.get("greeting", "hello".to_string())?;
            p.done()?;
            Ok(Ret::Value(v!({"greeting": greeting, "model": recs.model_name(), "base": true})))
        }
    }

    crate::method! {
        /// The derived implementation, calling `super()` like a Python
        /// override.
        async fn call_derived(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _rest = p.remaining();
            let base = cx.call_super(recs, args, kwargs).await?;
            let Ret::Value(mut result) = base else {
                return Err(OdooError::internal("call_base did not return a value"));
            };
            result.insert("derived", v!(true));
            Ok(Ret::Value(result))
        }
    }

    crate::method! {
        /// An ormcache-decorated method: counts its runs in `CACHED_RUNS`.
        async fn call_cached(_recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let runs = CACHED_RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let greeting = kwargs.get("greeting").cloned().unwrap_or(Value::Null);
            Ok(Ret::Value(v!({"greeting": greeting, "runs": runs})))
        }
    }
    static CACHED_RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    #[tokio::test]
    async fn test_call_dispatch_and_super() {
        // a fresh registry: `Registry` is not `Clone`, the test builds its own
        let mut registry = Registry::init("test_db_call", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        // most-derived first, like the registry composition builds the chains
        class.methods.insert(
            "greet".into(),
            Arc::new(MethodChain::from_methods(vec![
                Method::new("greet", call_derived),
                Method::new("greet", call_base),
            ])),
        );
        class.methods.insert(
            "cached".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("cached", call_cached).ormcache("default", &["greeting"])])),
        );
        registry.set_model("res.partner", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let class = env.registry().get_model("res.partner").unwrap();
        let recs = Records::new(env, class, vec![Id::Db(1)]);

        // the most-derived implementation runs first, and `super()` walks
        // the chain
        let ret = recs.call("greet", &[], &vals! {"greeting": "hi"}).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("greeting").and_then(Value::as_str), Some("hi"));
        assert_eq!(value.get("base").map(Value::is_truthy), Some(true));
        assert_eq!(value.get("derived").map(Value::is_truthy), Some(true));

        // a missing method raises the AttributeError equivalent
        let err = recs.call("nope", &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("has no attribute"), "{err}");
    }

    /// An ormcache method is wrapped with the registry caches (orm/cache.py):
    /// the first call runs the method and stores its value, the second one
    /// with the same key is served from the cache layer of the transaction.
    #[tokio::test]
    async fn test_call_goes_through_the_ormcache_wrapper() {
        use std::sync::atomic::Ordering::SeqCst;
        let mut registry = Registry::init("test_db_ormcache", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.methods.insert(
            "cached".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "cached",
                call_cached,
            )
            .ormcache("default", &["greeting"])])),
        );
        registry.set_model("res.partner", Arc::new(class));
        // the registry cache `setup_signaling` would create
        registry.registry_caches().insert(
            "default".to_string(),
            (0, Arc::new(crate::environments::CacheData::new(8192))),
        );
        let env = Environment::detached(Arc::new(registry));
        let class = env.registry().get_model("res.partner").unwrap();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let before = CACHED_RUNS.load(SeqCst);
        let ret = recs.call("cached", &[], &vals! {"greeting": "hi"}).await.unwrap();
        let Ret::Value(first) = ret else { panic!("expected a value") };
        assert_eq!(first.get("greeting").and_then(Value::as_str), Some("hi"));
        assert_eq!(CACHED_RUNS.load(SeqCst), before + 1);
        // the same key: served from the cache, the method does not run again
        let ret = recs.call("cached", &[], &vals! {"greeting": "hi"}).await.unwrap();
        let Ret::Value(second) = ret else { panic!("expected a value") };
        assert_eq!(second, first);
        assert_eq!(CACHED_RUNS.load(SeqCst), before + 1);
        // another key runs the method again
        recs.call("cached", &[], &vals! {"greeting": "ho"}).await.unwrap();
        assert_eq!(CACHED_RUNS.load(SeqCst), before + 2);
    }
}
