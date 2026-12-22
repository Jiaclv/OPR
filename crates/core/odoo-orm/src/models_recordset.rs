//! Port of `odoo/orm/models.py` lines 5370-6275 — the record operations of
//! `BaseModel` (unit: orm-records).
//!
//! The identity, the operators and the field-access entry points live on
//! [`crate::records::Records`] (records.rs: `browse`, the `+ - & |` operators,
//! `get` / `recs` / `set` / `call`); this module ports the rest:
//! `ensure_one` and the environment variants already have their counterparts
//! in records.rs, so the unit adds `with_user` / `with_company` /
//! `with_prefetch`, the cache write (`_update_cache`), the conversion helpers,
//! the traversal (`mapped` / `filtered` / `grouped` / `filtered_domain` /
//! `sorted`), the flush and invalidation entry points, and the
//! `RecordCache` view. The field-level pieces of the accessors
//! (`Field.__get__` / `__set__`, fields.py:1816/1994) are here too, as
//! [`Records::field_get`] / [`Records::field_set`], since Python puts them on
//! the field descriptor and Rust has no descriptors.
//!
//! Python stores a separate `_prefetch_ids` sequence on every recordset; the
//! port keeps prefetching on the recordset's own ids (see the status file),
//! which is why `with_prefetch` is a no-op here.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

use crate::domains::Domain;
use crate::fields::{field_key, FieldArgs, FieldDef, FieldKey, FieldType};
use crate::identifiers::{Id, NewId};
use crate::method::{Method, Params, Ret};
use crate::records::Records;
use crate::utils::ReversibleComparator;

/// `regex_order` (models.py:88): one term of an order string — the field, an
/// optional property, an optional direction and NULLS placement. The Python
/// regex matches the whole order string at once (with a repetition); the port
/// matches it comma-split part by part (models.py:5825), with the trailing
/// `(?<!,)` of the Python regex covered by rejecting the empty part.
static REGEX_ORDER_PART: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^\s*(?P<term>(?P<field>[a-z0-9_]+)(\.(?P<property>[a-z0-9_]+))?(:(?P<func>[a-z_]+))?)(\s+(?P<direction>desc|asc))?(\s+(?P<nulls>nulls[ ]first|nulls[ ]last))?\s*$")
        .expect("regex_order compiles")
});

/// The boxed predicate a `filtered` closure resolves to (contract §6): an
/// async `bool` per record.
pub type BoxedPredicate<'a> = Pin<Box<dyn Future<Output = OdooResult<bool>> + Send + 'a>>;

/// The write order of a field in `_update_cache` (models.py:5561, the
/// `_fields_update_order__` of model_classes.py:346): the `write_sequence` of
/// the field's Python class — monetary and properties fields write after the
/// plain columns (fields_numeric.py:200, fields_properties.py:58), and the
/// x2many fields write last, because they flush other fields when deleting
/// lines (fields_relational.py:590).
fn write_sequence(field: &FieldDef) -> i64 {
    match field.ty {
        FieldType::Monetary | FieldType::Properties => 10,
        FieldType::One2many | FieldType::Many2many => 20,
        _ => 0,
    }
}

/// One parsed part of an order string (`order_to_function`,
/// models.py:5778): which field to read, how to order `None`, and whether to
/// reverse. Python builds a closure per part; the port keeps the data and
/// evaluates it in [`OrderPart::key`].
#[derive(Debug)]
pub struct OrderPart {
    /// The field the part reads.
    pub field_name: String,
    /// A boolean field keeps `False` as is; the other non-relational fields
    /// turn it into `None` (models.py:5812-5814).
    pub boolean: bool,
    /// `True` for the part standing for `lambda _: None` — a many2one already
    /// seen in the sort chain (models.py:5796).
    pub constant_none: bool,
    /// A many2one ordered through its comodel order (models.py:5793-5821).
    pub many2one_parts: Option<Vec<OrderPart>>,
    /// Whether the part is reversed (`DESC`).
    pub reverse: bool,
    /// Whether `None` sorts first (`NULLS FIRST`, or a reversed part without
    /// explicit NULLS).
    pub none_first: bool,
}

/// The key of one record for [`Records::sorted`] — what Python's key function
/// returns for one record: a tuple of `ReversibleComparator`s. A many2one part
/// carries the comodel comparators under its own reverse (the outer wrapper of
/// models.py:5821; its none_first cannot trigger on two comodel keys), and a
/// part without a value stands for the Python `None` item.
#[derive(Clone, Debug)]
enum SortKey {
    Value(ReversibleComparator),
    Comodel { reverse: bool, parts: Vec<ReversibleComparator> },
    Null { none_first: bool },
}

impl SortKey {
    /// The comparison Python does on the key tuples: elementwise, through each
    /// comparator (`tuple.__lt__` calls the elements' `__lt__`).
    fn py_cmp(&self, other: &SortKey) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (SortKey::Value(a), SortKey::Value(b)) => a.cmp(b),
            (SortKey::Null { .. }, SortKey::Null { .. }) => Ordering::Equal,
            // ReversibleComparator.__lt__ (utils.rs): `None` sorts first or
            // last according to none_first, whatever the reverse flag
            (SortKey::Null { none_first }, _) => {
                if *none_first { Ordering::Less } else { Ordering::Greater }
            }
            (_, SortKey::Null { none_first }) => {
                if *none_first { Ordering::Greater } else { Ordering::Less }
            }
            (SortKey::Comodel { reverse, parts: a }, SortKey::Comodel { parts: b, .. }) => {
                // the comodel comparators first (elementwise), then the outer
                // wrapper's reverse (models.py:5816-5821)
                if a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.py_eq(y)) {
                    return Ordering::Equal;
                }
                let ordering = a.cmp(b);
                if *reverse { ordering.reverse() } else { ordering }
            }
            // the parts of one order are homogeneous: one field always yields
            // the same kind of key
            _ => unreachable!("cannot compare different kinds of sort keys"),
        }
    }
}

impl PartialEq for SortKey {
    fn eq(&self, other: &Self) -> bool {
        self.py_cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for SortKey {}

impl Ord for SortKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.py_cmp(other)
    }
}

impl PartialOrd for SortKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.py_cmp(other))
    }
}

impl OrderPart {
    /// The comparator of ``record`` for this part (the `getter` +
    /// `comparator` pair of models.py:5800-5821).
    async fn key(&self, record: &Records) -> OdooResult<SortKey> {
        if self.constant_none {
            return Ok(SortKey::Null { none_first: self.none_first });
        }
        if let Some(parts) = &self.many2one_parts {
            // Python: `value = rec[field_name]; None if not value else func_comodel(value)`
            let comodel_recs = record.recs(&self.field_name).await?;
            let Some(comodel_record) = comodel_recs.iter().next() else {
                return Ok(SortKey::Null { none_first: self.none_first });
            };
            let mut keys = Vec::with_capacity(parts.len());
            for part in parts {
                // Box::pin: the comodel order may order through its own
                // comodel again (an async fn cannot recurse)
                keys.push(Box::pin(part.key(&comodel_record)).await?);
            }
            return Ok(SortKey::Comodel {
                reverse: self.reverse,
                parts: keys.into_iter().map(|key| match key {
                    SortKey::Value(comparator) => comparator,
                    _ => unreachable!("a comodel key part is always a value"),
                }).collect(),
            });
        }
        let value = record.get(&self.field_name).await?;
        // Python: `value if value is not False else None` (models.py:5812-5814)
        let value = if self.boolean || !matches!(value, Value::Bool(false)) {
            value
        } else {
            null
        };
        Ok(SortKey::Value(ReversibleComparator::new(value, self.reverse, self.none_first)))
    }
}

impl Records {
    //
    // Environment variants (models.py:5432-5545; with_env, sudo,
    // with_context live in records.rs).
    //

    /// `with_user(user)` (models.py:5468): a new version of this recordset
    /// attached to the given user, in non-superuser mode, unless ``user`` is
    /// the superuser (by convention, the superuser is always in superuser
    /// mode). A falsy user (0) keeps ``self``, as in Python.
    pub fn with_user(&self, user: i64) -> Records {
        if user == 0 {
            // Python: `if not user: return self`
            return self.clone();
        }
        let env = self
            .env()
            .derived(Some(user), None, Some(false))
            .expect("derived environment");
        self.with_env(env)
    }

    /// `with_company(company)` (models.py:5478): a new version of this
    /// recordset with a modified context, such that
    /// `result.env.company == company` and
    /// `result.env.companies == company | self.env.companies`. An empty
    /// ``company`` keeps the current environment.
    pub async fn with_company(&self, company: &Records) -> OdooResult<Records> {
        if company.is_empty() {
            // With company = None/False/0/[]/empty recordset: keep current
            // environment
            return Ok(self.clone());
        }
        // Python: `int(company)` — `company.id or 0` (`__int__`), so a new
        // record yields 0
        let company_id = company.id()?.as_i64().unwrap_or(0);
        let mut allowed_company_ids = self
            .env()
            .companies()
            .await?
            .origin_ids()
            .iter()
            .filter_map(Id::as_i64)
            .collect::<Vec<_>>();
        if allowed_company_ids.first() == Some(&company_id) {
            return Ok(self.clone());
        }
        if let Some(position) = allowed_company_ids.iter().position(|id| *id == company_id) {
            allowed_company_ids.remove(position);
        }
        allowed_company_ids.insert(0, company_id);
        Ok(self.with_context(vals! {"allowed_company_ids": Value::from_vec(allowed_company_ids)}))
    }

    /// `with_prefetch(prefetch_ids=None)` (models.py:5538): a new version of
    /// this recordset that uses the given prefetch ids.
    ///
    /// Deviation from Python: the port keeps no separate prefetch sequence on
    /// recordsets (the field cache and prefetching work on the recordset's own
    /// ids — see the status file), so the recordset is returned unchanged.
    pub fn with_prefetch(&self, _prefetch_ids: Option<&[Id]>) -> Records {
        self.clone()
    }

    //
    // Record traversal (models.py:5946-6215).
    //

    /// `self._origin` (models.py:5946): the actual records corresponding to
    /// ``self`` — the origin ids of the new ids, the real ids as is.
    pub fn origin(&self) -> Records {
        if self.ids().iter().all(Id::is_truthy) {
            return self.clone(); // already real records
        }
        self.browse(self.origin_ids())
    }

    /// Python's `self.ids` (models.py:5392): the list of actual record ids —
    /// `id_ or id_.origin` for each id, keeping the truthy results (a new id
    /// without origin, and the id 0, are dropped).
    pub fn origin_ids(&self) -> Vec<Id> {
        self.ids()
            .iter()
            .filter_map(|id| {
                if id.is_truthy() {
                    Some(id.clone())
                } else {
                    id.origin().filter(|origin| *origin != 0).map(Id::Db)
                }
            })
            .collect()
    }

    /// `other in self` (`__contains__`, models.py:5998) for a record: whether
    /// ``other`` is a singleton record of the same model held by ``self``.
    pub fn contains(&self, other: &Records) -> OdooResult<bool> {
        if other.model_name() != self.model_name() {
            return Err(OdooError::internal(format!(
                "inconsistent models in: {other} in {self}",
            )));
        }
        Ok(other.len() == 1 && other.ids().first().is_some_and(|id| self.ids().contains(id)))
    }

    /// `name in self` (`__contains__`, models.py:5998) for a field name.
    pub fn contains_field(&self, name: &str) -> bool {
        self.class().field(name).is_some()
    }

    /// `self[index]` (`__getitem__` with an integer, models.py:6191): the
    /// corresponding record selection. Python supports negative indices.
    pub fn at(&self, index: i64) -> OdooResult<Records> {
        let len = self.len() as i64;
        let index = if index < 0 { len + index } else { index };
        if index < 0 || index >= len {
            return Err(OdooError::internal(format!(
                "list index out of range: {self}[{index}]",
            )));
        }
        Ok(self.browse(vec![self.ids()[index as usize].clone()]))
    }

    /// `self[start:end]` (`__getitem__` with a slice, models.py:6191): the
    /// subset of ``self``, end excluded.
    pub fn slice(&self, start: usize, end: Option<usize>) -> Records {
        let end = end.unwrap_or(self.len());
        let end = end.min(self.len());
        let start = start.min(end);
        self.browse(self.ids()[start..end].to_vec())
    }

    //
    // Conversion methods (models.py:5547-5594).
    //

    /// `_update_cache(values, validate=True)` (models.py:5547): update the
    /// cache of ``self`` with ``values``. The recordset must be a singleton.
    pub async fn update_cache(&self, values: Object, validate: bool) -> OdooResult<()> {
        self.ensure_one()?;
        // Python: `fields[name]` for each value, skipping `id`; a missing
        // field raises `ValueError("Invalid field %r on model %r")`
        let mut field_values = Vec::with_capacity(values.len());
        for (name, value) in &values {
            if name == "id" {
                continue;
            }
            let Some(field) = self.class().field(name) else {
                return Err(OdooError::internal(format!(
                    "Invalid field {name:?} on model {:?}",
                    self.model_name(),
                )));
            };
            field_values.push((field.clone(), value.clone()));
        }
        // convert monetary fields after other columns for correct value
        // rounding (models.py:5560-5561)
        let class = self.class();
        field_values.sort_by_key(|(field, _)| {
            (
                write_sequence(field),
                class.fields.get_index_of(&field.name).unwrap_or_default(),
            )
        });
        for (field, value) in field_values {
            // Box::pin cuts the async cycle: a relational conversion may
            // create a comodel new record, whose values go through
            // `_update_cache` again (fields_relational.py:323)
            let cache_value = Box::pin(field.convert_to_cache(&value, self, validate)).await?;
            // Python: `field._update_cache(self, value)` (fields.py:1783) —
            // the port: `Cache::set`
            self.env().cache().set(self, &field, cache_value.clone(), false).await?;
            // set inverse fields on new records in the comodel
            // (models.py:5566-5573)
            if field.ty.is_relational() {
                // Python: `inv_recs = field.convert_to_record(value, self).
                // filtered(lambda r: not r.id)` — the new ids of the value,
                // as a comodel recordset
                let record_value = field.convert_to_record(&cache_value, self).await?;
                let new_ids: Vec<Id> = match record_value.as_slice() {
                    Some(items) => items.iter().filter_map(NewId::from_value).map(Id::New).collect(),
                    None => NewId::from_value(&record_value).map(|id| vec![Id::New(id)]).unwrap_or_default(),
                };
                let inv_recs = self.env().model(field.comodel().unwrap_or_default()).browse(new_ids);
                if !inv_recs.is_empty() {
                    // we need to adapt the value of the inverse fields to
                    // integrate self into it: x2many fields should add self,
                    // while many2one fields should replace with self
                    let key = field_key(&field.model_name, &field.name);
                    let inverses = self.env().registry().field_inverses()?.get(&key).to_vec();
                    for invf_key in inverses {
                        let invf = self.env().registry().get_model(&invf_key.0)?.get_field(&invf_key.1)?.clone();
                        todo!(
                            "TODO(port): models.py:5573 uses Field._update_inverse of {} (fields_relational.rs, unit orm-fields-2)",
                            invf.display_name()
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// `_convert_to_record(values)` (models.py:5575): convert the ``values``
    /// dictionary from the cache format to the record format.
    pub async fn convert_to_record_values(&self, values: &Object) -> OdooResult<Object> {
        let mut result = Object::new();
        for (name, value) in values {
            let field = self.class().get_field(name)?;
            result.insert(name.clone(), field.convert_to_record(value, self).await?);
        }
        Ok(result)
    }

    /// `_convert_to_write(values)` (models.py:5584): convert the ``values``
    /// dictionary into the format of `write()`. New ids are dropped, as in
    /// Python (`if not isinstance(value, NewId)`).
    pub async fn convert_to_write_values(&self, values: &Object) -> OdooResult<Object> {
        let mut result = Object::new();
        for (name, value) in values {
            let Some(field) = self.class().field(name) else { continue };
            let value = field.convert_to_write(value, self).await?;
            if NewId::from_value(&value).is_none() {
                result.insert(name.clone(), value.clone());
            }
        }
        Ok(result)
    }

    //
    // Field access (the `Field.__get__` / `__set__` of fields.py:1816/1994,
    // reached through `Records::get` / `Records::set`).
    //

    /// `Field.__get__(record)` (fields.py:1816): the value of ``field`` on a
    /// singleton recordset — the cache, a computation, a database fetch or a
    /// default.
    ///
    /// The body sits behind a `dyn` future: reading an origin recurses into
    /// `field_get` (`rec_origin[self.name]`, fields.py:1899), and a concrete
    /// future type would make the recursion an unprovable `Send` cycle.
    /// A relational field returns its ids (`Int`, a list of `Int`,
    /// or a new-id object): Python's `convert_to_record` returns a recordset,
    /// which cannot travel in a `Value` (contract §6) — use
    /// [`Records::recs`] to navigate.
    pub fn field_get<'a>(&'a self, field: &'a FieldDef) -> crate::fields::BoxedFieldFuture<'a, Value> {
        Box::pin(self.field_get_inner(field))
    }

    async fn field_get_inner(&self, field: &FieldDef) -> OdooResult<Value> {
        // `Id.__get__` (fields_misc.py:102) is its own getter, "written to
        // make record.id as quick as possible": the record id itself, without
        // access check, cache or fetch
        if field.ty == FieldType::Id {
            if self.is_empty() {
                return Ok(Value::Bool(false));
            }
            self.ensure_one()?;
            return Ok(self.ids()[0].to_value());
        }
        let env = self.env();
        // check field access (fields.py:1823):
        // `env.su or field in env._field_access_memo or record.check_field_access(field, 'read')`
        if !env.su() && !env.is_field_access_memoized(&field_key(&field.model_name, &field.name)) {
            self.check_field_access(field, "read").await?;
        }
        let record_len = self.len();
        if record_len != 1 {
            if record_len > 1 {
                // let ensure_one() raise the proper exception
                self.ensure_one()?;
                unreachable!("ensure_one always raises for a multi recordset");
            }
            // null record -> return the null value for this field
            // (Box::pin cuts the async cycle: a value conversion may read
            // another field of the comodel, which reads a field again)
            let value = Box::pin(field.convert_to_cache(&v!(false), self, false)).await?;
            return field.convert_to_record(&value, self).await;
        }
        let key = field_key(&field.model_name, &field.name);
        // pending computations (fields.py:1835)
        if field.compute.is_some() && field.store == Some(true) && !env.records_to_compute(&key)?.is_empty() {
            // Python: `self.recompute(record)` (fields.py:2037)
            crate::models_recompute::field_recompute(field, self).await?;
        }
        // cache hit (fields.py:1839-1852)
        let cache = env.cache();
        if cache.contains(self, field).await? {
            let value = cache.get(self, field).await?;
            if field.ty.is_relational() {
                // the cache value is the comodel ids (contract §6)
                return Ok(value);
            }
            return field.convert_to_record(&value, self).await;
        }
        // cache miss, by category (fields.py:1853-1990)
        let record_id = &self.ids()[0];
        if field.store == Some(true) && record_id.is_truthy() {
            // real record: fetch from database (fields.py:1872-1889)
            let recs = to_prefetch(field, self).await?;
            let fallback_single = match recs._fetch_field(field).await {
                Ok(()) => false,
                // Python: `except AccessError: if len(recs) == 1: raise`
                Err(err) if matches!(err, OdooError::AccessError(_)) => {
                    if recs.len() == 1 {
                        return Err(err);
                    }
                    true
                }
                Err(err) => return Err(err),
            };
            if fallback_single {
                self._fetch_field(field).await?;
            }
            let value = match cache.contains(self, field).await {
                Ok(true) => cache.get(self, field).await?,
                _ => {
                    return Err(OdooError::missing(format!(
                        "Record does not exist or has been deleted.\n(Record: {}, User: {})",
                        self,
                        env.uid(),
                    )));
                }
            };
            return if field.ty.is_relational() {
                Ok(value)
            } else {
                field.convert_to_record(&value, self).await
            };
        }
        if field.store == Some(true)
            && record_id.origin().is_some()
            && !(field.compute.is_some() && field.readonly == Some(true))
        {
            // new record with origin: fetch from origin, and assign the
            // records to prefetch in cache (which is necessary for relational
            // fields to "map" prefetching ids to their value)
            // (fields.py:1891-1910)
            let recs = to_prefetch(field, self).await?;
            let mut fallback_single = false;
            // Python catches `(AccessError, KeyError, MissingError)`
            if let Err(err) = read_origins(field, env, &recs).await {
                if matches!(err, OdooError::AccessError(_) | OdooError::CacheMiss(_) | OdooError::MissingError(_)) {
                    if recs.len() == 1 {
                        return Err(err);
                    }
                    fallback_single = true;
                } else {
                    return Err(err);
                }
            }
            if fallback_single {
                let origin_value = self.origin().field_get(field).await?;
                let value = field.convert_to_cache(&origin_value, self, false).await?;
                env.cache().set(self, field, value, false).await?;
            }
            // get the final value (see patches in x2many fields)
            let value = cache.get(self, field).await?;
            return if field.ty.is_relational() {
                Ok(value)
            } else {
                field.convert_to_record(&value, self).await
            };
        }
        if field.compute.is_some() {
            // non-stored field or new record without origin: compute
            // (fields.py:1912-1951)
            if env.is_protected(&key, self)? {
                let value = field.convert_to_cache(&v!(false), self, false).await?;
                env.cache().set(self, field, value, false).await?;
            } else {
                let mut recs = if field.recursive == Some(true) {
                    self.clone()
                } else {
                    to_prefetch(field, self).await?
                };
                // at most three iterations
                let recs0 = recs.clone();
                let mut first_iteration = true;
                loop {
                    match crate::models_recompute::field_compute_value(field, &recs).await {
                        Ok(()) => break,
                        Err(err) if matches!(err, OdooError::AccessError(_) | OdooError::MissingError(_)) => {
                            if recs.len() == 1 {
                                return Err(err);
                            }
                            if first_iteration {
                                first_iteration = false;
                                // Python: `recs = recs.exists()._filtered_access('read')`
                                // — the private method is reached by name, like
                                // every model-to-model call (this also cuts the
                                // async type cycle with `filtered_field`)
                                let ret = recs
                                    .exists()
                                    .await?
                                    .call("_filtered_access", &[v!("read")], &Object::new())
                                    .await?;
                                let Ret::Records(accessible) = ret else {
                                    return Err(OdooError::internal("_filtered_access did not return a recordset"));
                                };
                                let removed = recs.difference(&accessible)?;
                                removed.invalidate_recordset(None, false).await?;
                                if !accessible.contains(self)? {
                                    return Err(err);
                                }
                                recs = accessible;
                                if recs0.len() == recs.len() {
                                    recs = self.clone();
                                }
                            } else {
                                // second iteration only
                                recs = self.clone();
                            }
                        }
                        Err(err) => return Err(err),
                    }
                }

                let missing_ids = env.cache().get_missing_ids(&recs, field).await?;
                if !missing_ids.is_empty() {
                    let missing_recs = self.browse(missing_ids);
                    if field.readonly == Some(true) && field.store != Some(true) {
                        return Err(OdooError::internal(format!(
                            "Compute method failed to assign {}.{}",
                            missing_recs,
                            field.name,
                        )));
                    }
                    // fallback to null value if compute gives nothing, do it
                    // for every unset record
                    let false_value = field.convert_to_cache(&v!(false), self, false).await?;
                    env.cache().update(&missing_recs, field, vec![false_value; missing_recs.len()], false).await?;
                }

                // cache could have been entirely invalidated by compute as
                // some compute methods call indirectly env.invalidate_all()
                let value = cache.get(self, field).await?;
                return if field.ty.is_relational() {
                    Ok(value)
                } else {
                    field.convert_to_record(&value, self).await
                };
            }
        }
        if field.ty == FieldType::Many2one
            && matches!(&field.args, FieldArgs::Many2one { delegate: Some(true), .. })
            && !record_id.is_truthy()
        {
            // parent record of a new record: a new record with the same values
            // for the inherited fields (fields.py:1953-1973)
            let is_inherited_field = |name: &str| -> OdooResult<bool> {
                let inherited = self.class().get_field(name)?;
                let parent_fname = inherited.related.as_deref().and_then(|related| related.split('.').next());
                Ok(inherited.inherited && parent_fname == Some(field.name.as_str()))
            };
            let mut values = Object::new();
            for cached in env.cache().get_fields(self).await? {
                if is_inherited_field(&cached.name)? {
                    let value = env.cache().get(self, &cached).await?;
                    values.insert(cached.name.clone(), value);
                }
            }
            let parent = self.env().model(field.comodel().unwrap_or_default()).new_record(values, None, None).await?;
            // Python: `self.convert_to_cache(parent, record)` — a recordset
            // value travels as its (new) id
            let value = field.convert_to_cache(&parent.id()?.to_value(), self, false).await?;
            env.cache().set(self, field, value, false).await?;
            // set inverse fields on new records in the comodel
            // (fields.py:1967-1970)
            let inv_recs = parent
                .filtered(|rec| Box::pin(async move { Ok(!rec.id()?.is_truthy()) }))
                .await?;
            if !inv_recs.is_empty() {
                let inverses = env.registry().field_inverses()?.get(&key).to_vec();
                for invf_key in inverses {
                    let invf = env.registry().get_model(&invf_key.0)?.get_field(&invf_key.1)?.clone();
                    todo!("TODO(port): fields.py:1970 uses Field._update_inverse of {} (units orm-fields-1/2)", invf.display_name());
                }
            }
            // get the final value (see patches in x2many fields)
            let value = cache.get(self, field).await?;
            return if field.ty.is_relational() {
                Ok(value)
            } else {
                field.convert_to_record(&value, self).await
            };
        }
        // non-stored field or stored field on new record: default value
        // (fields.py:1975-1990)
        {
            let value = field.convert_to_cache(&v!(false), self, false).await?;
            env.cache().set(self, field, value, false).await?;
            let defaults = self.default_get(&[field.name.as_str()]).await?;
            if let Some(default) = defaults.get(field.name.as_str()) {
                // The null value above is necessary to convert x2many field
                // values. For instance, converting [(Command.LINK, id)]
                // accesses the field's current value, then adds the given id.
                // Without an initial value, the conversion ends up here to
                // determine the field's value, and generates an infinite
                // recursion.
                let value = field.convert_to_cache(default, self, true).await?;
                env.cache().set(self, field, value, false).await?;
            }
            // get the final value (see patches in x2many fields)
            let value = cache.get(self, field).await?;
            return if field.ty.is_relational() {
                Ok(value)
            } else {
                field.convert_to_record(&value, self).await
            };
        }
    }

    /// `Field.__set__(records, value)` (fields.py:1994): assign ``value`` to
    /// ``field`` on ``self``, splitting the records by category: the records
    /// being computed (no business logic), the new records (no business
    /// logic), and the real records (full business logic, through
    /// `Records::write`).
    pub async fn field_set(&self, field: &FieldDef, value: Value) -> OdooResult<()> {
        // `Id.__set__` (fields_misc.py:117)
        if field.ty == FieldType::Id {
            return Err(OdooError::internal("field 'id' cannot be assigned"));
        }
        let env = self.env();
        let key = field_key(&field.model_name, &field.name);
        let mut protected_ids = Vec::new();
        let mut new_ids = Vec::new();
        let mut other_ids = Vec::new();
        for record in self.iter() {
            let id = record.ids()[0].clone();
            if env.is_protected(&key, &record)? {
                protected_ids.push(id);
            } else if !id.is_truthy() {
                new_ids.push(id);
            } else {
                other_ids.push(id);
            }
        }
        if !protected_ids.is_empty() {
            // records being computed: no business logic, no recomputation
            // (fields.py:2007-2010)
            let protected_records = self.browse(protected_ids);
            self.field_write(field, &protected_records, &value).await?;
        }
        if !new_ids.is_empty() {
            // new records: no business logic (fields.py:2012-2019). Python
            // wraps the writes in `env.protecting(records.pool.field_computed.
            // get(self, [self]), new_records)` — the fields computed by the
            // same method are protected with the records.
            let new_records = self.browse(new_ids);
            let computed = crate::models_recompute::field_computed_group(env.registry(), field).await?;
            env.protecting(vec![(computed, new_records.clone())], || async {
                if field.ty.is_relational() {
                    new_records.modified(&[field.name.as_str()], false, true).await?;
                }
                self.field_write(field, &new_records, &value).await?;
                new_records.modified(&[field.name.as_str()], false, false).await?;
                Ok(())
            })
            .await?;

            if field.inherited {
                // special case: also assign parent records if they are new
                // (fields.py:2021-2023)
                let parent_fname = field
                    .related
                    .as_deref()
                    .and_then(|related| related.split('.').next())
                    .unwrap_or_default();
                let parents = new_records.recs(parent_fname).await?;
                let new_parents = parents
                    .filtered(|rec| Box::pin(async move { Ok(!rec.id()?.is_truthy()) }))
                    .await?;
                // boxed: the parent's `set` comes back here through `field_set`
                Box::pin(new_parents.set(field.name.as_str(), value.clone())).await?;
            }
        }
        if !other_ids.is_empty() {
            // base case: full business logic (fields.py:2026-2030)
            let other_records = self.browse(other_ids);
            // fields.py:2029: `write_value = self.convert_to_write(value, records)`
            let write_value = field.convert_to_write(&value, &other_records).await?;
            // fields.py:2030: `records.write({self.name: write_value})`
            let mut vals = Object::new();
            vals.insert(field.name.clone(), write_value);
            other_records.write(vals).await?;
        }
        Ok(())
    }

    /// `Field.write(records, value)` (fields.py:1675): write the value of
    /// ``field`` on ``records`` — update the cache, and mark the field dirty
    /// for the stored column fields. The relational fields dispatch to their
    /// own write (fields_relational.rs), like the Python subclasses do.
    pub async fn field_write(&self, field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
        if field.ty.is_relational() {
            // boxed: the x2many write calls `Records::write` on the comodel,
            // which leads back here through `field_write_by_type`
            return Box::pin(crate::fields_relational::write(field, records, value)).await;
        }
        // discard recomputation of self on records (fields.py:1683)
        records
            .env()
            .remove_to_compute(&field_key(&field.model_name, &field.name), records)?;
        // fields.py:1686: `cache_value = self.convert_to_cache(value, records)`
        let cache_value = field.convert_to_cache(value, records, true).await?;
        // discard the records that are not modified (fields.py:1687-1689)
        let records = self.filter_not_equal(field, records, &cache_value).await?;
        if records.is_empty() {
            return Ok(());
        }
        // update the cache (fields.py:1692: `self._update_cache(records,
        // cache_value, dirty=True)`) — the port: `Cache::set`
        records.env().cache().set(&records, field, cache_value, true).await
    }

    /// `Field._filter_not_equal(records, cache_value)` (fields.py:1750): the
    /// subset of ``records`` for which the value of ``field`` is either not in
    /// cache, or different from ``cache_value``.
    pub async fn filter_not_equal(
        &self,
        field: &FieldDef,
        records: &Records,
        cache_value: &Value,
    ) -> OdooResult<Records> {
        let cache = records.env().cache();
        let mut ids = Vec::new();
        for record in records.iter() {
            // Python: `field_cache.get(record_id, SENTINEL) != cache_value`
            let is_equal = match cache.get(&record, field).await {
                Ok(value) => value.py_eq(cache_value),
                Err(err) if matches!(err, OdooError::CacheMiss(_)) => false,
                Err(err) => return Err(err),
            };
            if !is_equal {
                ids.push(record.id()?);
            }
        }
        Ok(records.browse(ids))
    }

    /// The async predicate a `filtered` closure resolves to (contract §6): an
    /// async `bool` per record. Defined at module level as
    /// [`BoxedPredicate`].
    ///
    /// `filtered(func)` (models.py:5662) for a callable: the records in
    /// ``self`` satisfying ``func``.
    pub async fn filtered(&self, func: impl for<'a> Fn(&'a Records) -> BoxedPredicate<'a>) -> OdooResult<Records> {
        let mut ids = Vec::new();
        for (id, record) in self.ids().iter().cloned().zip(self.iter()) {
            if func(&record).await? {
                ids.push(id);
            }
        }
        Ok(self.browse(ids))
    }

    /// `filtered(func)` (models.py:5662) for a field name or a dotted path of
    /// field names: keep the records whose value (any of them, for a dotted
    /// path) is truthy.
    pub async fn filtered_field(&self, func: &str) -> OdooResult<Records> {
        if func.contains('.') {
            // Python: `func = lambda record: any(record.mapped(seq_fnames))`
            let path = func.to_string();
            return self
                .filtered(|record| {
                    let path = path.clone();
                    Box::pin(async move {
                        let values = record.mapped(&path).await?;
                        Ok(values.iter().any(Value::is_truthy))
                    })
                })
                .await;
        }
        // Python: `func = self._fields[func].__get__` — the truthiness of the
        // field value (a missing field is an error, as in Python)
        self.class().get_field(func)?;
        let name = func.to_string();
        self.filtered(|record| {
            let name = name.clone();
            Box::pin(async move { Ok(record.get(&name).await?.is_truthy()) })
        })
        .await
    }

    //
    // Record traversal and update (models.py:5600-5833).
    //

    /// `mapped(func)` (models.py:5609) for a dot-separated sequence of field
    /// names, when the last field is not relational: the values of the field
    /// for every record, in recordset order. A relational field navigates to
    /// the comodel instead — [`Records::mapped_recs`] (contract §6).
    pub async fn mapped(&self, func: &str) -> OdooResult<Vec<Value>> {
        let (rel_field_names, field_name) = split_field_path(func);
        let mut records = self.clone();
        for rel_field_name in &rel_field_names {
            records = records.recs(rel_field_name).await?;
        }
        let field = records.class().get_field(field_name)?;
        let mut values = Vec::with_capacity(records.len());
        for record in records.iter() {
            // Python: `[getter(record) for record in records]`; a relational
            // field returns its ids (contract §6) — use `mapped_recs` for the
            // union recordset of Python's `getter(records)`
            values.push(record.get(&field.name).await?);
        }
        Ok(values)
    }

    /// `mapped(func)` (models.py:5609) for a dot-separated sequence of field
    /// names ending on a relational field: the union of the related
    /// recordsets, first occurrence order preserved. An empty path returns
    /// ``self`` (`if not func: return self`).
    pub async fn mapped_recs(&self, func: &str) -> OdooResult<Records> {
        if func.is_empty() {
            // support for an empty path of fields
            return Ok(self.clone());
        }
        let (rel_field_names, field_name) = split_field_path(func);
        let mut records = self.clone();
        for rel_field_name in &rel_field_names {
            records = records.recs(rel_field_name).await?;
        }
        let records = records.recs(field_name).await?;
        // Python: the multi-record `__get__` of the relational fields returns
        // the union of the comodel records — dedup, first occurrence order
        let mut seen = HashSet::new();
        let ids: Vec<Id> = records.ids().iter().filter(|id| seen.insert((*id).clone())).cloned().collect();
        Ok(records.browse(ids))
    }

    /// `grouped(key)` (models.py:5707): eagerly group the records of ``self``
    /// by ``key``, returning an ordered map from the key to the recordsets
    /// (Python returns a dict; the port keeps the insertion order of
    /// `IndexMap`).
    ///
    /// Python keys the dict by the (hashable) key values themselves; `Value`
    /// has no `Hash`/`Eq` (floats, objects), so the port keys the map by the
    /// canonical JSON of the key and returns the key value next to the
    /// recordset.
    pub async fn grouped<F, Fut>(&self, key: F) -> OdooResult<IndexMap<String, (Value, Records)>>
    where
        F: Fn(Records) -> Fut,
        Fut: Future<Output = OdooResult<Value>>,
    {
        let mut collator: IndexMap<String, (Value, Vec<Id>)> = IndexMap::new();
        for record in self.iter() {
            let ids = record.ids().to_vec();
            let key = key(record).await?;
            let entry = collator
                .entry(key.to_json().to_string())
                .or_insert_with(|| (key, Vec::new()));
            entry.1.extend(ids);
        }
        Ok(collator
            .into_iter()
            .map(|(json_key, (key, ids))| (json_key, (key, self.browse(ids))))
            .collect())
    }

    /// `grouped(key)` (models.py:5707) for a field name (Python:
    /// `itemgetter(key)`).
    pub async fn grouped_field(&self, name: &str) -> OdooResult<IndexMap<String, (Value, Records)>> {
        self.class().get_field(name)?;
        self.grouped(|record| async move { record.get(name).await }).await
    }

    /// `filtered_domain(domain)` (models.py:5733): the records in ``self``
    /// satisfying the domain, keeping the same order.
    pub async fn filtered_domain(&self, domain: &Domain) -> OdooResult<Records> {
        if self.is_empty() || domain.is_true() {
            return Ok(self.clone());
        }
        // Python: `predicate = Domain(domain)._as_predicate(self)`
        let predicate = domain.as_predicate(self).await?;
        let mut ids = Vec::new();
        for (id, record) in self.ids().iter().cloned().zip(self.iter()) {
            if predicate(&record).await? {
                ids.push(id);
            }
        }
        Ok(self.browse(ids))
    }

    /// `sorted(key=None, reverse=False)` (models.py:5745) for a string key —
    /// a comma-separated list of field names with optional NULLS (FIRST|LAST)
    /// and (ASC|DESC) directions — or ``None`` for the default model's order.
    pub async fn sorted(&self, key: Option<&str>, reverse: bool) -> OdooResult<Records> {
        if self.len() < 2 {
            return Ok(self.clone());
        }
        let order = match key {
            Some(key) => key,
            None => self.class().order(),
        };
        let parts = self.sorted_order_parts(order).await?;
        self.sort_by_parts(parts, reverse).await
    }

    /// `sorted(key, reverse=False)` (models.py:5745) for a callable key: the
    /// records ordered by the value ``key`` returns for each record. Python
    /// compares the raw values with `<`; the port treats incomparable values
    /// (`py_cmp` of `None`) as equal — unlike [`Records::sorted`], whose
    /// string form goes through the `ReversibleComparator`s.
    pub async fn sorted_by<F, Fut>(&self, key: F, reverse: bool) -> OdooResult<Records>
    where
        F: Fn(Records) -> Fut,
        Fut: Future<Output = OdooResult<Value>>,
    {
        if self.len() < 2 {
            return Ok(self.clone());
        }
        let mut keyed = Vec::with_capacity(self.len());
        for record in self.iter() {
            let id = record.id()?;
            let value = key(record).await?;
            keyed.push((value, id));
        }
        // Python: `sorted(self, key=key, reverse=reverse)` — a stable sort
        if reverse {
            keyed.sort_by(|a, b| b.0.py_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        } else {
            keyed.sort_by(|a, b| a.0.py_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        }
        Ok(self.browse(keyed.into_iter().map(|(_, id)| id).collect::<Vec<_>>()))
    }

    /// The body of [`Records::sorted`] once the order is parsed (Python sorts
    /// the records with the tuple of comparators, models.py:5773).
    async fn sort_by_parts(&self, parts: Vec<OrderPart>, reverse: bool) -> OdooResult<Records> {
        let mut keyed = Vec::with_capacity(self.len());
        for record in self.iter() {
            let mut key = Vec::with_capacity(parts.len());
            for part in &parts {
                key.push(part.key(&record).await?);
            }
            keyed.push((key, record.id()?));
        }
        // Python: `sorted(self, key=key, reverse=reverse)` — a stable sort;
        // `sorted(..., reverse=True)` keeps the original order of equal items,
        // hence the reversed comparator instead of a `reverse()`
        if reverse {
            keyed.sort_by(|a, b| b.0.cmp(&a.0));
        } else {
            keyed.sort_by(|a, b| a.0.cmp(&b.0));
        }
        Ok(self.browse(keyed.into_iter().map(|(_, id)| id).collect::<Vec<_>>()))
    }

    /// `_sorted_order_to_function(order)` (models.py:5776, an `@api.model`):
    /// parse the order string into one [`OrderPart`] per comma-separated part.
    /// Python returns a function; the port keeps the parsed parts (see
    /// [`OrderPart::key`]).
    pub async fn sorted_order_parts(&self, order: &str) -> OdooResult<Vec<OrderPart>> {
        let mut parts = Vec::new();
        for order_part in order.split(',') {
            let Some(match_) = REGEX_ORDER_PART.captures(order_part) else {
                return Err(OdooError::internal(format!("Invalid order {order:?} to sort")));
            };
            let field_name = match_.name("field").expect("regex_order has a field group").as_str();
            let property_name = match_.name("property").map(|m| m.as_str().to_string());
            let reverse = match_
                .name("direction")
                .map(|m| m.as_str().to_uppercase() == "DESC")
                .unwrap_or(false);
            let nulls = match_.name("nulls").map(|m| m.as_str().to_uppercase()).unwrap_or_default();
            let none_first = if nulls.is_empty() { reverse } else { nulls == "NULLS FIRST" };
            let field = self.class().get_field(field_name)?;
            let field_name = field_name.to_string();
            if field.ty == FieldType::Many2one && property_name.as_deref().map_or(true, |p| p == "id") {
                // order through the comodel (models.py:5793-5821); the
                // `__m2o_order_seen_sorted` bookkeeping avoids cycles — the
                // Python frozenset of field objects becomes a set of
                // "model.field" names (see the status file)
                let seen: Vec<String> = self
                    .env()
                    .context()
                    .get("__m2o_order_seen_sorted")
                    .and_then(Value::as_slice)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let seen_key = format!("{}.{}", self.model_name(), field_name);
                if seen.contains(&seen_key) {
                    // Python: `return lambda _: None`
                    parts.push(OrderPart {
                        field_name,
                        boolean: false,
                        constant_none: true,
                        many2one_parts: None,
                        reverse,
                        none_first,
                    });
                    continue;
                }
                let comodel_name = field.comodel().unwrap_or_default();
                let mut seen = seen;
                seen.push(seen_key);
                let comodel = self
                    .env()
                    .model(comodel_name)
                    .with_context(vals! {"__m2o_order_seen_sorted": Value::from_vec(seen)});
                let comodel_order = match &property_name {
                    Some(property_name) => property_name.clone(),
                    None => comodel.class().order().to_string(),
                };
                // the recursion needs boxing (an async fn cannot recurse)
                let comodel_parts = Box::pin(comodel.sorted_order_parts(&comodel_order)).await?;
                parts.push(OrderPart {
                    field_name,
                    boolean: false,
                    constant_none: false,
                    many2one_parts: Some(comodel_parts),
                    reverse,
                    none_first,
                });
            } else if field.ty.is_relational() {
                return Err(OdooError::internal(format!(
                    "Invalid order on relational field {order_part:?} to sort",
                )));
            } else if field.ty == FieldType::Boolean {
                if property_name.is_some() {
                    return Err(OdooError::internal(format!(
                        "Expression not supported on {}: {field_name}.{}",
                        field.display_name(),
                        property_name.unwrap_or_default(),
                    )));
                }
                parts.push(OrderPart {
                    field_name,
                    boolean: true,
                    constant_none: false,
                    many2one_parts: None,
                    reverse,
                    none_first,
                });
            } else {
                // Python: `raw_getter = field.expression_getter(field_expr)` —
                // only the plain field name is supported (fields.py:1558)
                if property_name.is_some() {
                    return Err(OdooError::internal(format!(
                        "Expression not supported on {}: {field_name}.{}",
                        field.display_name(),
                        property_name.unwrap_or_default(),
                    )));
                }
                parts.push(OrderPart {
                    field_name,
                    boolean: false,
                    constant_none: false,
                    many2one_parts: None,
                    reverse,
                    none_first,
                });
            }
        }
        Ok(parts)
    }

    /// `update(values)` (models.py:5829): update the records in ``self`` with
    /// ``values`` — a field assignment per entry (`self[name] = value`).
    pub async fn update(&self, values: Object) -> OdooResult<()> {
        for (name, value) in values {
            self.set(&name, value).await?;
        }
        Ok(())
    }

    //
    // Cache and recomputation management (models.py:5835-6275).
    //

    /// `flush_model(fnames=None)` (models.py:5835): process the pending
    /// computations and database updates on ``self``'s model. When
    /// ``fnames`` is given, at least the given fields are flushed to the
    /// database (more fields can be flushed).
    pub async fn flush_model(&self, fnames: Option<&[&str]>) -> OdooResult<()> {
        self._recompute_model(fnames).await?;
        let need_flush = match fnames {
            None => true,
            Some(fnames) => {
                let dirty_fields = self.env().field_dirty();
                fnames
                    .iter()
                    .any(|fname| dirty_fields.contains_key(&field_key(self.model_name(), fname)))
            }
        };
        if need_flush {
            self._flush().await?;
        }
        Ok(())
    }

    /// `flush_recordset(fnames=None)` (models.py:5849): process the pending
    /// computations and database updates on the records ``self``.
    pub async fn flush_recordset(&self, fnames: Option<&[&str]>) -> OdooResult<()> {
        if self.is_empty() {
            return Ok(());
        }
        self._recompute_recordset(fnames).await?;
        let fields = self.fields_by_names(fnames)?;
        let ids = self.ids();
        let need_flush = {
            let dirty_fields = self.env().field_dirty();
            fields.iter().any(|field| {
                match dirty_fields.get(&field_key(&field.model_name, &field.name)) {
                    None => false,
                    Some(dirty_ids) => ids.iter().any(|id| dirty_ids.contains(id)),
                }
            })
        };
        if need_flush {
            self._flush().await?;
        }
        Ok(())
    }

    /// `_flush()` (models.py:5870): pop the dirty fields and their record ids
    /// from the cache, and write them to the database in batches through
    /// `_write_multi`.
    ///
    /// Deviation: Python reads the column values with `Field.get_column_update`
    /// (fields.py:1148), which for context-dependent and company-dependent
    /// fields picks the value to flush among the cached contexts; the port has
    /// no `get_column_update` yet, so the value of the current context is
    /// converted with `convert_to_column(validate=False)` — the common
    /// stored-column case.
    pub async fn _flush(&self) -> OdooResult<()> {
        // pop dirty fields and their corresponding record ids from cache
        let env = self.env();
        let mut dirty_field_ids: indexmap::IndexMap<FieldKey, odoo_tools::misc::OrderedSet<Id>> = indexmap::IndexMap::new();
        {
            let mut data = env.transaction().lock();
            for field in self.class().fields.values() {
                let key = field_key(&field.model_name, &field.name);
                if let Some(ids) = data.field_dirty.remove(&key) {
                    if !ids.is_empty() {
                        dirty_field_ids.insert(key, ids);
                    }
                }
            }
        }
        if dirty_field_ids.is_empty() {
            return Ok(());
        }

        // sort dirty record ids so that records with the same set of modified
        // fields are grouped together; for that purpose, map each dirty id to
        // an integer that represents its subset of dirty fields (bitmask)
        let dirty_ids: odoo_tools::misc::OrderedSet<Id> =
            dirty_field_ids.values().flat_map(|ids| ids.iter().cloned()).collect();
        let mut masked: Vec<(usize, &Id)> = Vec::with_capacity(dirty_ids.len());
        for id in dirty_ids.iter() {
            let mut bits = 0usize;
            for (field_index, ids) in dirty_field_ids.values().enumerate() {
                if ids.contains(id) {
                    bits |= 1 << field_index;
                }
            }
            masked.push((bits, id));
        }
        masked.sort_by_key(|(bits, _)| *bits);
        let dirty_ids: Vec<Id> = masked.into_iter().map(|(_, id)| id.clone()).collect();

        // perform updates in batches in order to limit memory footprint
        const BATCH_SIZE: usize = 1000;
        for some_ids in dirty_ids.chunks(BATCH_SIZE) {
            let mut vals_list: Vec<Object> = Vec::with_capacity(some_ids.len());
            for id in some_ids {
                let record = self.browse(vec![id.clone()]);
                let mut vals = Object::new();
                for (key, ids) in &dirty_field_ids {
                    if ids.contains(id) {
                        let field = self.class().get_field(&key.1)?;
                        // Python: `f.get_column_update(record)` — the cached
                        // value as an SQL parameter for UPDATE queries
                        let value = env.cache().get(&record, field).await?;
                        let column_value = field.convert_to_column(&value, &record, false).await?;
                        vals.insert(key.1.clone(), column_value);
                    }
                }
                vals_list.push(vals);
            }
            // Python: `model.browse(some_ids)._write_multi(vals_list)` — the
            // private method is reached by name, like every model-to-model
            // call (this also cuts the async type cycle of flush → write)
            self.browse(some_ids.to_vec())
                .call(
                    "_write_multi",
                    &[Value::from_vec(vals_list.into_iter().map(Value::Object))],
                    &Object::new(),
                )
                .await?;
        }
        Ok(())
    }

    /// `self._cache` (models.py:6221): the cache of ``self``, mapping field
    /// names to values — see [`RecordCache`].
    pub fn cache(&self) -> OdooResult<RecordCache<'_>> {
        RecordCache::new(self)
    }

    /// `invalidate_model(fnames=None, flush=True)` (models.py:6226): invalidate
    /// the cache of all records of ``self``'s model.
    pub async fn invalidate_model(&self, fnames: Option<&[&str]>, flush: bool) -> OdooResult<()> {
        if flush {
            self.flush_model(fnames).await?;
        }
        self._invalidate_cache(fnames, None).await
    }

    /// `invalidate_recordset(fnames=None, flush=True)` (models.py:6241):
    /// invalidate the cache of the records in ``self``.
    pub async fn invalidate_recordset(&self, fnames: Option<&[&str]>, flush: bool) -> OdooResult<()> {
        if flush {
            self.flush_recordset(fnames).await?;
        }
        let ids = self.ids().to_vec();
        self._invalidate_cache(fnames, Some(&ids)).await
    }

    /// `_invalidate_cache(fnames=None, ids=None)` (models.py:6256): drop the
    /// cached values of the given fields (all of them when ``fnames`` is
    /// `None`), for the given ids (everywhere when `None`).
    pub async fn _invalidate_cache(&self, fnames: Option<&[&str]>, ids: Option<&[Id]>) -> OdooResult<()> {
        if ids.map(<[Id]>::is_empty).unwrap_or(false) {
            // avoid invalidating field_inverses for no reason
            return Ok(());
        }
        let fields = self.fields_by_names(fnames)?;
        let env = self.env();
        for field in fields {
            // Python: `field._invalidate_cache(env, ids)` (fields.py:1723) —
            // the port: `Cache::invalidate` with the `(field, ids)` spec
            let key = field_key(&field.model_name, &field.name);
            let spec: crate::environments::InvalidateSpec = vec![(key.clone(), ids.map(<[Id]>::to_vec))];
            env.cache().invalidate(Some(spec)).await?;
            if field.ty == FieldType::One2many {
                // skip invalidation of inverse for o2m fields
                // (o2m is "computed" from m2o)
                continue;
            }
            // Python: `for invf in self.pool.field_inverses[field]`
            let inverses = env.registry().field_inverses()?.get(&key).to_vec();
            for invf_key in inverses {
                let invf = env.registry().get_model(&invf_key.0)?.get_field(&invf_key.1)?.clone();
                // Python: `self.env[invf.model_name].flush_model([invf.name])`
                env.model(&invf.model_name).flush_model(Some(&[invf.name.as_str()])).await?;
                // Python: `invf._invalidate_cache(env)` (fields.py:1723) —
                // the port: `Cache::invalidate` over the whole field
                let spec: crate::environments::InvalidateSpec = vec![(field_key(&invf.model_name, &invf.name), None)];
                env.cache().invalidate(Some(spec)).await?;
            }
        }
        env.transaction().invalidate_access_cache(self.model_name());
        Ok(())
    }
}

/// Split a field path on the last dot (Python: `*rel_field_names, field_name =
/// func.split('.')`).
fn split_field_path(func: &str) -> (Vec<&str>, &str) {
    match func.rsplit_once('.') {
        Some((prefix, field_name)) => (prefix.split('.').collect(), field_name),
        None => (Vec::new(), func),
    }
}

/// `Field._to_prefetch(record)` (fields.py:1762): the recordset including
/// ``record`` to prefetch the field — the ids that have no value in cache.
/// The port keeps no prefetch sequence on recordsets, so the group is the
/// recordset's own ids (see the status file).
async fn to_prefetch(field: &FieldDef, record: &Records) -> OdooResult<Records> {
    let ids = record.env().cache().get_missing_ids(record, field).await?;
    Ok(record.browse(ids))
}

/// The origin reads of `Field.__get__`'s new-record branch
/// (fields.py:1896-1901): for every record to prefetch with an origin, read
/// ``field`` on the origin and cache it on the record.
async fn read_origins(field: &FieldDef, env: &crate::environments::Environment, recs: &Records) -> OdooResult<()> {
    for rec in recs.iter() {
        let origin = rec.origin();
        if origin.is_empty() {
            continue;
        }
        let origin_value = origin.field_get(field).await?;
        let value = field.convert_to_cache(&origin_value, &rec, false).await?;
        env.cache().set(&rec, field, value, false).await?;
    }
    Ok(())
}

/// `RecordCache` (models.py:6540): a mapping from field names to values, to
/// read the cache of a record. Python's `Mapping` methods become the async
/// accessors below.
pub struct RecordCache<'a> {
    record: &'a Records,
}

impl<'a> RecordCache<'a> {
    /// `RecordCache(record)` (models.py:6544): the record must be a singleton
    /// (Python asserts).
    pub fn new(record: &'a Records) -> OdooResult<RecordCache<'a>> {
        if record.len() != 1 {
            return Err(OdooError::internal(format!("Unexpected RecordCache({record})")));
        }
        Ok(RecordCache { record })
    }

    /// The record this view reads.
    pub fn record(&self) -> &Records {
        self.record
    }

    /// `__contains__(name)` (models.py:6548): whether the record has a cached
    /// value for field ``name``.
    pub async fn contains(&self, name: &str) -> OdooResult<bool> {
        let field = self.record.class().get_field(name)?;
        self.record.env().cache().contains(self.record, field).await
    }

    /// `__getitem__(name)` (models.py:6554): the cached value of field
    /// ``name`` for the record. Python raises `KeyError` when there is none;
    /// the port raises the `CacheMiss` error.
    pub async fn get(&self, name: &str) -> OdooResult<Value> {
        let field = self.record.class().get_field(name)?;
        self.record.env().cache().get(self.record, field).await
    }

    /// `__iter__` (models.py:6560): the field names with a cached value.
    pub async fn iter(&self) -> OdooResult<Vec<String>> {
        let mut names = Vec::new();
        for (name, field) in &self.record.class().fields {
            if self.record.env().cache().contains(self.record, field).await? {
                names.push(name.clone());
            }
        }
        Ok(names)
    }

    /// `__len__` (models.py:6569): the number of fields with a cached value.
    pub async fn len(&self) -> OdooResult<usize> {
        Ok(self.iter().await?.len())
    }

    /// Whether no field has a cached value.
    pub async fn is_empty(&self) -> OdooResult<bool> {
        Ok(self.len().await? == 0)
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `new(values=None, origin=None, ref=None)` (models.py:5922): a new
    /// record attached to the current environment, initialized with
    /// ``values``, not created in database. The ``origin`` recordset cannot
    /// travel in a `Value` (contract §13); the port receives no origin
    /// through `call` — use [`Records::new_record`] directly for it.
    pub async fn new(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        let ref_: Option<String> = p.opt("ref")?;
        p.done()?;
        let record = recs.new_record(values, None, ref_).await?;
        Ok(Ret::Records(record))
    }

    /// `_update_cache(values, validate=True)` (models.py:5547).
    pub async fn _update_cache(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        let validate: bool = p.get("validate", true)?;
        p.done()?;
        recs.update_cache(values, validate).await?;
        Ok(Ret::None)
    }

    /// `_convert_to_record(values)` (models.py:5575).
    pub async fn _convert_to_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let values = recs.convert_to_record_values(&values).await?;
        Ok(Ret::Value(Value::Object(values)))
    }

    /// `_convert_to_write(values)` (models.py:5584).
    pub async fn _convert_to_write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let values = recs.convert_to_write_values(&values).await?;
        Ok(Ret::Value(Value::Object(values)))
    }

    /// `mapped(func)` (models.py:5609) — the list form; a relational final
    /// field returns the ids per record (use the recordset form of the port,
    /// [`Records::mapped_recs`], for Python's union recordset).
    pub async fn mapped(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let func: String = p.get("func", String::new())?;
        p.done()?;
        let values = recs.mapped(&func).await?;
        Ok(Ret::Value(Value::from_vec(values)))
    }

    /// `sorted(key=None, reverse=False)` (models.py:5745) — the string key
    /// form (a callable key cannot travel in a `Value`).
    pub async fn sorted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: Option<String> = p.opt("key")?;
        let reverse: bool = p.get("reverse", false)?;
        p.done()?;
        let sorted = recs.sorted(key.as_deref(), reverse).await?;
        Ok(Ret::Records(sorted))
    }

    /// `update(values)` (models.py:5829).
    pub async fn update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        recs.update(values).await?;
        Ok(Ret::None)
    }

    /// `flush_model(fnames=None)` (models.py:5835).
    pub async fn flush_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        let names = fnames.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        recs.flush_model(names.as_deref()).await?;
        Ok(Ret::None)
    }

    /// `flush_recordset(fnames=None)` (models.py:5849).
    pub async fn flush_recordset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        let names = fnames.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        recs.flush_recordset(names.as_deref()).await?;
        Ok(Ret::None)
    }

    /// `_flush()` (models.py:5870).
    pub async fn _flush(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._flush().await?;
        Ok(Ret::None)
    }

    /// `invalidate_model(fnames=None, flush=True)` (models.py:6226).
    pub async fn invalidate_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        let flush: bool = p.get("flush", true)?;
        p.done()?;
        let names = fnames.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        recs.invalidate_model(names.as_deref(), flush).await?;
        Ok(Ret::None)
    }

    /// `invalidate_recordset(fnames=None, flush=True)` (models.py:6241).
    pub async fn invalidate_recordset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        let flush: bool = p.get("flush", true)?;
        p.done()?;
        let names = fnames.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        recs.invalidate_recordset(names.as_deref(), flush).await?;
        Ok(Ret::None)
    }

    /// `_invalidate_cache(fnames=None, ids=None)` (models.py:6256).
    pub async fn _invalidate_cache(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        let ids: Option<Vec<i64>> = p.opt("ids")?;
        p.done()?;
        let names = fnames.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        let ids = ids.map(|ids| ids.into_iter().map(Id::Db).collect::<Vec<_>>());
        recs._invalidate_cache(names.as_deref(), ids.as_deref()).await?;
        Ok(Ret::None)
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("new", new).model().private(),
        Method::new("_update_cache", _update_cache).private(),
        Method::new("_convert_to_record", _convert_to_record).private(),
        Method::new("_convert_to_write", _convert_to_write).private(),
        Method::new("mapped", mapped).private(),
        Method::new("sorted", sorted).private(),
        Method::new("update", update).private(),
        Method::new("flush_model", flush_model).private(),
        Method::new("flush_recordset", flush_recordset).private(),
        Method::new("_flush", _flush),
        Method::new("invalidate_model", invalidate_model).private(),
        Method::new("invalidate_recordset", invalidate_recordset).private(),
        Method::new("_invalidate_cache", _invalidate_cache),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// A registry with `res.partner(active, name, company_id)` and
    /// `res.users(name)`, with the base method chains installed.
    fn test_registry() -> (Arc<Registry>, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        // the fixture declares no log-access columns (the registry
        // composition adds them to a `_log_access` model)
        class.meta.log_access = false;
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields
            .insert("active".into(), defined("res.partner", FieldDef::boolean("active").store(true)));
        class.fields
            .insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        class.fields.insert(
            "company_id".into(),
            defined("res.partner", FieldDef::many2one("company_id", "res.company").store(true)),
        );
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        users.fields.insert("name".into(), defined("res.users", FieldDef::char("name")));
        let mut companies = ModelClass::new("res.company", ModelMeta::new("res.company"));
        companies.fields.insert("id".into(), defined("res.company", FieldDef::id()));
        companies.fields.insert("name".into(), defined("res.company", FieldDef::char("name")));
        let mut registry = Registry::init("test_db", Vec::new());
        let class = Arc::new(install_base_methods(class));
        registry.set_model("res.partner", Arc::clone(&class));
        registry.set_model("res.users", Arc::new(install_base_methods(users)));
        registry.set_model("res.company", Arc::new(install_base_methods(companies)));
        (Arc::new(registry), class)
    }

    fn test_env() -> (Environment, Arc<ModelClass>) {
        let (registry, class) = test_registry();
        (Environment::detached(registry), class)
    }

    /// The same registry on a `Cursor::null`: the statements succeed and
    /// select nothing, so the write paths run to the end.
    fn null_env() -> (Environment, Arc<ModelClass>) {
        let (registry, class) = test_registry();
        (Environment::null_cursor(registry), class)
    }

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does — notably the `model_name` the cache keys
    /// and the to-compute bookkeeping are keyed with.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the base method chains on a class, like the registry
    /// composition does.
    fn install_base_methods(class: ModelClass) -> ModelClass {
        install_base_methods_with(class, Vec::new())
    }

    /// Install the base method chains plus extra methods on a class.
    fn install_base_methods_with(mut class: ModelClass, extra: Vec<Method>) -> ModelClass {
        let mut chains: IndexMap<String, Vec<Method>> = IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in extra {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    #[test]
    fn test_with_user_and_prefetch() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        // with_user(0): falsy user, the recordset is kept (Python `if not user`)
        assert_eq!(recs.with_user(0), recs);
        // with_user(42): another user, su false
        let moved = recs.with_user(42);
        assert_eq!(moved.ids(), recs.ids());
        assert_eq!(moved.env().uid(), 42);
        assert!(!moved.env().su());
        // the superuser stays in superuser mode
        assert!(recs.with_user(1).env().su());
        // with_prefetch: the port keeps the recordset unchanged (deviation)
        assert_eq!(recs.with_prefetch(Some(&[Id::Db(9)])), recs);
    }

    #[tokio::test]
    async fn test_with_company() {
        let (env, class) = test_env();
        // env.companies is derived from the context and the user's companies —
        // the user company read needs the field machinery, so only the empty
        // path runs without a database (see the status file)
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        let empty = Records::new(env, class, ());
        let kept = empty.with_company(&empty).await.unwrap();
        assert!(kept.is_empty());
        let _ = recs;
    }

    #[test]
    fn test_origin_ids_and_origin() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![
            Id::Db(7),
            Id::Db(0),
            Id::New(NewId::with_origin(5)),
            Id::New(NewId::new()),
        ]);
        // Python `self.ids`: `id_ or id_.origin`, truthy results kept
        assert_eq!(recs.origin_ids(), vec![Id::Db(7), Id::Db(5)]);
        // `_origin`: the origin ids of the new ids
        assert_eq!(recs.origin().ids(), recs.origin_ids());
        // already real records: `_origin` is self
        let real = recs.browse(vec![1, 2]);
        assert_eq!(real.origin(), real);
    }

    #[test]
    fn test_contains_at_and_slice() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
        // contains: a singleton of the same model held by self
        assert!(recs.contains(&recs.at(1).unwrap()).unwrap());
        assert!(!recs.contains(&recs.browse(9)).unwrap());
        assert!(!recs.contains(&recs).unwrap()); // not a singleton
        // a recordset of another model is refused (Python TypeError)
        let users = env.model("res.users").browse(1);
        let err = recs.contains(&users).unwrap_err();
        assert!(err.to_string().contains("inconsistent models"), "{err}");
        // contains_field: `name in self._fields`
        assert!(recs.contains_field("name"));
        assert!(!recs.contains_field("nope"));
        // at: positive and negative indexing, out of range refused
        assert_eq!(recs.at(0).unwrap().ids(), &[Id::Db(1)]);
        assert_eq!(recs.at(-1).unwrap().ids(), &[Id::Db(3)]);
        let err = recs.at(3).unwrap_err();
        assert!(err.to_string().contains("out of range"), "{err}");
        // slice: end excluded
        assert_eq!(recs.slice(1, None).ids(), &[Id::Db(2), Id::Db(3)]);
        assert_eq!(recs.slice(0, Some(2)).ids(), &[Id::Db(1), Id::Db(2)]);
        assert!(recs.slice(2, Some(1)).is_empty());
    }

    #[tokio::test]
    async fn test_update_cache_errors_and_empty() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        // an empty values dict is a no-op
        recs.update_cache(Object::new(), false).await.unwrap();
        // a missing field raises "Invalid field"
        let err = recs
            .update_cache(vals! {"nope": v!(1)}, false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Invalid field"), "{err}");
        // the 'id' key is skipped
        recs.update_cache(vals! {"id": v!(7)}, false).await.unwrap();
        // a value round-trips through the cache (fields.py:5562-5563: the
        // conversion then `Field._update_cache` = `Cache::set`); the base
        // conversion of a Char keeps the string
        recs.update_cache(vals! {"name": "Alice"}, false).await.unwrap();
        let name_field = class.get_field("name").unwrap().clone();
        assert_eq!(env.cache().get(&recs, &name_field).await.unwrap(), v!("Alice"));
        // a multi recordset is refused (ensure_one)
        let multi = Records::new(recs.env().clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        let err = multi.update_cache(Object::new(), false).await.unwrap_err();
        assert!(err.to_string().starts_with("Expected singleton"), "{err}");
        // the registered form
        recs.call("_update_cache", &[v!({})], &Object::new()).await.unwrap();
    }

    #[tokio::test]
    async fn test_mapped_filtered_grouped_on_field_paths() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        // mapped on an empty path: Python returns self (the recordset form)
        assert_eq!(recs.mapped_recs("").await.unwrap(), recs);
        // mapped on an empty recordset reads nothing
        let empty = Records::new(env.clone(), class, ());
        assert!(empty.mapped("name").await.unwrap().is_empty());
        // mapped on a relational field: the per-record ids (contract §6)
        empty.mapped("company_id").await.unwrap();
        // a missing field in the path is an error
        let err = recs.mapped("nope").await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
        let err = empty.mapped_recs("company_id.nope").await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }

    /// `mapped_recs` through the comodel on a real record: the value fetch is
    /// needed on the cache miss (fields.py:1876) — without a database the
    /// fetch fails on the query.
    #[tokio::test]
    async fn test_mapped_recs_fetches_missing_values() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        assert!(recs.mapped_recs("company_id").await.is_err());
    }

    #[tokio::test]
    async fn test_filtered_with_closures() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
        let odd = recs
            .filtered(|rec| Box::pin(async move { Ok(rec.ids()[0].as_i64().unwrap_or(0) % 2 == 1) }))
            .await
            .unwrap();
        assert_eq!(odd.ids(), &[Id::Db(1), Id::Db(3)]);
        // filtered_field on a missing field is an error before any read
        let err = recs.filtered_field("nope").await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
        // filtered on an empty recordset keeps it
        let (_, class) = test_env();
        let empty = Records::new(recs.env().clone(), class, ());
        assert_eq!(empty.filtered_field("active").await.unwrap(), empty);
    }

    #[tokio::test]
    async fn test_filtered_domain() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
        // an empty recordset or a TRUE domain keep self
        assert_eq!(recs.filtered_domain(&Domain::true_()).await.unwrap(), recs);
        // a FALSE domain drops everything
        let none = recs.filtered_domain(&Domain::false_()).await.unwrap();
        assert!(none.is_empty());
        // an OR of FALSE keeps nothing; `not domain` on a FALSE domain is
        // truthy in Python but the predicate decides here
        let domain = Domain::false_().or_(Domain::false_());
        let none = recs.filtered_domain(&domain).await.unwrap();
        assert!(none.is_empty());
    }

    #[tokio::test]
    async fn test_grouped() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
        // group by the id's parity with a closure; the keys are canonicalized
        // as JSON, with the original key value kept next to the recordset
        let groups = recs
            .grouped(|rec| async move {
                Ok(Value::from(rec.ids()[0].as_i64().unwrap_or(0) % 2))
            })
            .await
            .unwrap();
        assert_eq!(groups.len(), 2);
        let ids_of = |key: &Value| -> Vec<Id> {
            groups
                .iter()
                .find(|(_, (k, _))| k.py_eq(key))
                .map(|(_, (_, recs))| recs.ids().to_vec())
                .unwrap_or_default()
        };
        assert_eq!(ids_of(&v!(1)), vec![Id::Db(1), Id::Db(3)]);
        assert_eq!(ids_of(&v!(0)), vec![Id::Db(2)]);
        // the group recordsets keep the environment and model of self
        for (_, (_, group)) in &groups {
            assert_eq!(group.model_name(), "res.partner");
            assert!(Environment::ptr_eq(group.env(), recs.env()));
        }
        // grouped_field on a missing field is an error
        let err = recs.grouped_field("nope").await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }

    #[tokio::test]
    async fn test_sorted_and_order_parsing() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(2), Id::Db(1)]);
        // fewer than two records: sorted returns self
        assert_eq!(recs.at(0).unwrap().sorted(None, false).await.unwrap(), recs.at(0).unwrap());
        // the order parts are parsed: direction, NULLS, property — a reversed
        // part without explicit NULLS puts None first (models.py:5789)
        let parts = recs.sorted_order_parts("name DESC, id NULLS FIRST").await.unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts[0].reverse && parts[0].none_first);
        assert!(!parts[1].reverse && parts[1].none_first);
        assert_eq!(parts[0].field_name, "name");
        assert!(!parts[0].boolean);
        let parts = recs.sorted_order_parts("name ASC NULLS LAST").await.unwrap();
        assert!(!parts[0].reverse && !parts[0].none_first);
        // an invalid order part is refused (models.py:5781)
        let err = recs.sorted_order_parts("na me").await.unwrap_err();
        assert!(err.to_string().contains("Invalid order"), "{err}");
        // a trailing comma leaves an empty part, refused like Python's regex
        let err = recs.sorted_order_parts("name,").await.unwrap_err();
        assert!(err.to_string().contains("Invalid order"), "{err}");
        // an unknown field is refused
        let err = recs.sorted_order_parts("nope").await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
        // ordering on a x2many field is refused
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert(
            "line_ids".into(),
            defined("res.partner", FieldDef::one2many("line_ids", "sale.order.line", "order_id")),
        );
        let class = Arc::new(install_base_methods(class));
        let mut registry = Registry::init("test_db2", Vec::new());
        registry.set_model("res.partner", Arc::clone(&class));
        registry.set_model(
            "sale.order.line",
            Arc::new(install_base_methods(ModelClass::new("sale.order.line", ModelMeta::new("sale.order.line")))),
        );
        let env2 = Environment::detached(Arc::new(registry));
        let recs2 = Records::new(env2, class, vec![Id::Db(1), Id::Db(2)]);
        let err = recs2.sorted_order_parts("line_ids").await.unwrap_err();
        assert!(err.to_string().contains("Invalid order on relational field"), "{err}");
    }

    /// Sorting the records reads the fields on a cache miss: the stored field
    /// is fetched from the database (fields.py:1876) — without a database the
    /// fetch fails, both through the inherent method and the registered one.
    #[tokio::test]
    async fn test_sorted_fetches_field_values() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(2), Id::Db(1)]);
        assert!(recs.sorted(Some("name"), false).await.is_err());
    }

    #[tokio::test]
    async fn test_sorted_registered_fetches_field_values() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(2), Id::Db(1)]);
        assert!(recs.call("sorted", &[], &vals! {"key": "name"}).await.is_err());
    }

    #[tokio::test]
    async fn test_sorted_by_closures() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(3), Id::Db(1), Id::Db(2)]);
        let asc = recs
            .sorted_by(|rec| async move { Ok(Value::from(rec.ids()[0].as_i64().unwrap_or(0))) }, false)
            .await
            .unwrap();
        assert_eq!(asc.ids(), &[Id::Db(1), Id::Db(2), Id::Db(3)]);
        let desc = recs
            .sorted_by(|rec| async move { Ok(Value::from(rec.ids()[0].as_i64().unwrap_or(0))) }, true)
            .await
            .unwrap();
        assert_eq!(desc.ids(), &[Id::Db(3), Id::Db(2), Id::Db(1)]);
    }

    /// `update` assigns each value through `set`: the real records are
    /// written through `Records::write` (fields.py:2030) — the access check
    /// passes (superuser), the statements of the null cursor succeed, and
    /// the value lands in the cache.
    #[tokio::test]
    async fn test_update_goes_through_set() {
        let (env, class) = null_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        recs.update(vals! {"name": "x"}).await.unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!("x"));
    }

    #[tokio::test]
    async fn test_update_registered_goes_through_set() {
        let (env, class) = null_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        recs.call("update", &[v!({"name": "x"})], &Object::new()).await.unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!("x"));
    }

    /// `flush_model(None)` always flushes (models.py:5846): `_flush` pops the
    /// transaction's dirty map — empty here, so nothing is written.
    #[tokio::test]
    async fn test_flush_model_without_fnames_flushes() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        recs.flush_model(None).await.unwrap();
    }

    /// `_flush` writes the dirty records through `_write_multi` (models.py:5870):
    /// the dirty name of records 1 and 2 is popped and flushed — without a
    /// database the UPDATE fails on the query.
    #[tokio::test]
    async fn test_flush_writes_dirty_records() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        let field = recs.class().get_field("name").unwrap().clone();
        // mark both records dirty on `name`
        env.cache().set(&recs, &field, v!("x"), true).await.unwrap();
        assert!(!env.field_dirty().is_empty());
        // the flush consumes the dirty map, then fails on the database
        assert!(recs._flush().await.is_err());
        assert!(env.field_dirty().is_empty());
    }

    #[tokio::test]
    async fn test_flush_and_invalidate() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        // flush_model with explicit fnames and nothing dirty: nothing to flush
        recs.flush_model(Some(&["name"])).await.unwrap();
        // flush_recordset on an empty recordset returns immediately
        let (_, class) = test_env();
        let empty = Records::new(recs.env().clone(), class, ());
        empty.flush_recordset(None).await.unwrap();
        // invalidate_recordset without flush, no fnames: the fields are
        // invalidated through Cache::invalidate, then the inverse fields are
        // needed (models.py:6272, unit orm-registry) — a `todo!`, which panics
        recs.invalidate_recordset(Some(&[]), false).await.unwrap();
        // an empty ids list short-circuits (models.py:6257)
        recs._invalidate_cache(None, Some(&[])).await.unwrap();
        // invalidate_model with flush on an empty recordset: no flush, no
        // invalidation work
        let (_, class) = test_env();
        let empty = Records::new(recs.env().clone(), class, ());
        empty.invalidate_recordset(Some(&[]), true).await.unwrap();
        // the registered forms of the no-op paths
        recs.call("_invalidate_cache", &[], &vals! {"ids": v!([])}).await.unwrap();
    }

    /// The whole-field invalidation reads the inverse-field bookkeeping
    /// (models.py:6272): the fixture has no inverse fields, so the
    /// invalidation completes (the inverse flush itself needs a database).
    #[tokio::test]
    async fn test_invalidate_recordset_needs_field_inverses() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        recs.invalidate_recordset(None, false).await.unwrap();
    }

    #[tokio::test]
    async fn test_invalidate_recordset_registered_needs_field_inverses() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        recs.call("invalidate_recordset", &[], &vals! {"flush": false}).await.unwrap();
    }

    #[tokio::test]
    async fn test_invalidate_cache_one_field_needs_field_inverses() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs._invalidate_cache(Some(&["name"]), Some(&[Id::Db(1)])).await.unwrap();
    }

    #[tokio::test]
    async fn test_record_cache_view() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        let cache = recs.cache().unwrap();
        // nothing cached yet
        assert_eq!(cache.len().await.unwrap(), 0);
        assert!(cache.is_empty().await.unwrap());
        assert!(!cache.contains("name").await.unwrap());
        // put a value in the field cache and read it back
        let field = class.get_field("name").unwrap().clone();
        env.cache().set(&recs, &field, v!("Alice"), false).await.unwrap();
        assert!(cache.contains("name").await.unwrap());
        assert_eq!(cache.get("name").await.unwrap(), v!("Alice"));
        assert_eq!(cache.len().await.unwrap(), 1);
        assert_eq!(cache.iter().await.unwrap(), vec!["name".to_string()]);
        // a missing field is refused
        assert!(cache.contains("nope").await.is_err());
        // a multi recordset is refused (models.py:6545 assert)
        let multi = Records::new(env, class, vec![Id::Db(1), Id::Db(2)]);
        assert!(multi.cache().is_err());
    }

    /// A cache miss on a stored real record needs the database fetch
    /// (fields.py:1876) — without a database the fetch fails on the query.
    #[tokio::test]
    async fn test_get_fetches_stored_field_on_miss() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        assert!(recs.get("name").await.is_err());
    }

    #[tokio::test]
    async fn test_get_and_recs_on_cached_relational_field() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        // a relational field returns its cached ids (contract §6)
        let field = class.get_field("company_id").unwrap().clone();
        env.cache().set(&recs, &field, v!(7), false).await.unwrap();
        assert_eq!(recs.get("company_id").await.unwrap(), v!(7));
        // recs navigates to the comodel recordset
        let company = recs.recs("company_id").await.unwrap();
        assert_eq!(company.model_name(), "res.company");
        assert_eq!(company.ids(), &[Id::Db(7)]);
        // a falsy value gives an empty recordset
        env.cache().set(&recs, &field, v!(false), false).await.unwrap();
        assert!(recs.recs("company_id").await.unwrap().is_empty());
        // a missing field is refused
        let err = recs.recs("nope").await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
        // a non-relational field cannot be navigated
        let err = recs.recs("name").await.unwrap_err();
        assert!(err.to_string().contains("is not relational"), "{err}");
        // the field getter of a non-relational field converts the cached
        // value: the base conversion of a Char keeps the string (fields-1's
        // base conversions are landed), so the cached value reads back
        env.cache().set(&recs, &field, v!(7), false).await.unwrap();
        let name_field = class.get_field("name").unwrap().clone();
        env.cache().set(&recs, &name_field, v!("Alice"), false).await.unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!("Alice"));
    }

    /// Setting a field on real records writes through `Records::write`
    /// (fields.py:2030): the access check passes (superuser) and the
    /// statements of the null cursor succeed.
    #[tokio::test]
    async fn test_field_set_on_real_records() {
        let (env, class) = null_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        recs.set("name", "x").await.unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!("x"));
    }

    /// Setting a field on a new record goes through `Field.write` with the
    /// computed group protected (fields.py:2012-2019): the value lands in
    /// cache without any database access. (Python has no registered `set`
    /// method: `Field.__set__` is the dunder of the field.)
    #[tokio::test]
    async fn test_field_set_on_new_records_writes_the_cache() {
        let (env, _class) = test_env();
        let recs = env.model("res.partner").browse(vec![Id::New(NewId::new())]);
        recs.set("name", "x").await.unwrap();
        let field = recs.class().get_field("name").unwrap();
        assert_eq!(env.cache().get(&recs, field).await.unwrap(), v!("x"));
    }

    /// A cache miss on a computed field runs the compute method
    /// (fields.py:1912-1951) and reads the computed value back.
    #[tokio::test]
    async fn test_field_get_computes_on_miss() {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert(
            "size".into(),
            defined("res.partner", FieldDef::integer("size").compute("_compute_size")),
        );
        let mut registry = Registry::init("test_field_get_compute", Vec::new());
        let class = Arc::new(install_base_methods_with(class, vec![compute_size_method()]));
        registry.set_model("res.partner", Arc::clone(&class));
        let env = Environment::detached(Arc::new(registry));
        // a new record without origin computes the field
        let recs = Records::new(env, Arc::clone(&class), vec![Id::New(NewId::new())]);
        let value = recs.get("size").await.unwrap();
        assert_eq!(value, v!(42));
        // the computed value is in cache now
        let field = recs.class().get_field("size").unwrap().clone();
        assert_eq!(recs.env().cache().get(&recs, &field).await.unwrap(), v!(42));
    }

    /// The `_compute_size` method of the compute test: stores 42 in cache.
    fn compute_size_method() -> Method {
        Method::new("_compute_size", |recs, _args, _kwargs, _cx| {
            Box::pin(async move {
                let field = recs.class().get_field("size")?;
                let values = vec![v!(42); recs.len()];
                recs.env().cache().update(recs, field, values, false).await?;
                Ok(Ret::None)
            })
        })
    }

    #[tokio::test]
    async fn test_field_set_missing_field() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        // a missing field is refused
        let err = recs.set("nope", "x").await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }

    #[tokio::test]
    async fn test_convert_to_write_values() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        // unknown names are skipped (Python: `if name in fields`)
        let values = recs.convert_to_write_values(&vals! {"nope": v!(1)}).await.unwrap();
        assert!(values.is_empty());
        // the base conversion of a Char round-trips the value (fields-1's
        // base conversions are landed)
        let values = recs.convert_to_write_values(&vals! {"name": "x"}).await.unwrap();
        assert_eq!(values.get("name").and_then(Value::as_str), Some("x"));
        // the registered form
        let ret = recs
            .call("_convert_to_write", &[v!({"name": "x"})], &Object::new())
            .await
            .unwrap();
        let Ret::Value(Value::Object(values)) = ret else { panic!("expected a value") };
        assert_eq!(values.get("name").and_then(Value::as_str), Some("x"));
    }
}
