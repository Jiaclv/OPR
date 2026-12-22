//! Port of `odoo/orm/models.py` lines 6278-6488 — the cache invalidation and
//! recomputation management of `BaseModel` (unit: orm-records).
//!
//! `modified()` marks the fields that depend on the modified ones for
//! recomputation, walking the *trigger tree* the registry keeps for every
//! field (`Registry::get_trigger_tree` / `field_inverses`, unit orm-registry).
//! The recomputation entry points (`_recompute_model` / `_recompute_recordset`
//! / `_recompute_field`) drive `field_recompute`, the port of
//! `Field.recompute` / `Field.compute_value` (fields.py:2037/2084 — those
//! cannot be methods on `FieldDef`, whose file belongs to another unit).
//! Note that the environments layer (`env.recompute_all`) calls
//! `_recompute_field` with the field *name*, which is what the registered
//! method accepts.

use std::collections::HashSet;

use odoo::prelude::*;

use crate::fields::{field_key, FieldArgs, FieldDef, FieldKey, FieldType};
use crate::identifiers::{Id, NewId};
use crate::method::{Method, Params, Ret};
use crate::records::Records;
use crate::registry_setup::TriggerTree;

impl Records {
    /// The `FieldDef` of a trigger-tree key.
    fn field_by_key(&self, key: &FieldKey) -> OdooResult<FieldDef> {
        self.env().registry().get_model(&key.0)?.get_field(&key.1).cloned()
    }

    /// `modified(fnames, create=False, before=False)` (models.py:6277): notify
    /// that fields have been (or will be) modified on ``self``. This
    /// invalidates the cache where necessary, and prepares the recomputation
    /// of dependent stored fields.
    pub async fn modified(&self, fnames: &[&str], create: bool, before: bool) -> OdooResult<()> {
        if self.is_empty() || fnames.is_empty() {
            return Ok(());
        }
        let env = self.env();
        // Python: `marked` / `tomark` are two views of the transaction's
        // to-compute table — when called before modification, the marked ids
        // are the current table and the new marks are applied at the end;
        // after modification the marks are applied immediately.
        let mut tomark: indexmap::IndexMap<FieldKey, odoo_tools::misc::OrderedSet<Id>> = indexmap::IndexMap::new();
        let marked: std::collections::HashMap<FieldKey, odoo_tools::misc::OrderedSet<Id>> = if before {
            env.transaction().lock().tocompute.clone()
        } else {
            std::collections::HashMap::new()
        };

        // determine what to trigger — Python chains lazily through the
        // iterators of `todo`; the port collects each batch eagerly and walks
        // the list as the recursive fields append to it (models.py:6331)
        let modified_fields: Vec<FieldDef> = {
            let mut fields = Vec::with_capacity(fnames.len());
            for fname in fnames {
                fields.push(self.class().get_field(fname)?.clone());
            }
            fields
        };
        let mut todo: Vec<Vec<(FieldDef, Records, bool)>> = vec![self._modified(&modified_fields, create).await?];
        let mut batch = 0;
        while batch < todo.len() {
            for (field, records, create) in std::mem::take(&mut todo[batch]) {
                let key = field_key(&field.model_name, &field.name);
                // Python: `records -= self.env.protected(field)`
                let protected = env.protected(&key)?;
                let records = records.difference(&protected)?;
                if records.is_empty() {
                    continue;
                }

                if field.recursive == Some(true) {
                    // discard already processed records, in order to avoid
                    // cycles (models.py:6341-6353)
                    let records = if field.compute.is_some() && field.store == Some(true) {
                        let mut processed: HashSet<Id> = marked
                            .get(&key)
                            .map(|ids| ids.iter().cloned().collect())
                            .unwrap_or_default();
                        if let Some(ids) = tomark.get(&key) {
                            processed.extend(ids.iter().cloned());
                        }
                        records.browse(
                            records.ids().iter().filter(|id| !processed.contains(*id)).cloned().collect::<Vec<_>>(),
                        )
                    } else {
                        // get only records that have a value in cache (in any
                        // context)
                        let ids_in_cache: HashSet<Id> =
                            env.cache().get_records(self, &field, true).await?.ids().iter().cloned().collect();
                        records.browse(
                            records.ids().iter().filter(|id| ids_in_cache.contains(id)).cloned().collect::<Vec<_>>(),
                        )
                    };
                    if records.is_empty() {
                        continue;
                    }
                    // recursively trigger recomputation of field's dependents
                    todo.push(records._modified(&[field.clone()], create).await?);
                }

                // mark for recomputation (now or later, depending on 'before')
                if field.compute.is_some() && field.store == Some(true) {
                    let ids = records.ids().iter().cloned().collect::<Vec<_>>();
                    if before {
                        tomark.entry(key).or_default().update(ids);
                    } else {
                        env.transaction().lock().tocompute.entry(key).or_default().update(ids);
                    }
                } else {
                    // Don't force the recomputation of compute fields which
                    // are not stored as this is not really necessary: just
                    // invalidate their cache.
                    env.cache()
                        .invalidate(Some(vec![(key, Some(records.ids().iter().cloned().collect()))]))
                        .await?;
                }
            }
            batch += 1;
        }

        if before {
            // effectively mark for recomputation now
            for (key, ids) in tomark {
                let records = env.model(&key.0).browse(ids.iter().cloned().collect::<Vec<_>>());
                env.add_to_compute(&key, &records)?;
            }
        }
        Ok(())
    }

    /// `_modified(fields, create)` (models.py:6362): traverse the tree of field
    /// triggers on ``self``, and return the `(field, records, created)` triples
    /// to recompute. The trees are merged and evaluated at once, discarding the
    /// subtrees of non-stored fields that have no data in cache
    /// (`select`, models.py:6375).
    pub async fn _modified(&self, fields: &[FieldDef], create: bool) -> OdooResult<Vec<(FieldDef, Records, bool)>> {
        // The fields' trigger trees are merged in order to evaluate all
        // triggers at once; the non-stored computed fields without data in
        // cache are discarded from the start (models.py:6367-6378).
        let env = self.env();
        let select = |field: &FieldDef| -> bool {
            (field.compute.is_some() && field.store == Some(true))
                || env.cache().contains_field(&field_key(&field.model_name, &field.name))
        };
        let tree = env.registry().get_trigger_tree(fields, select)?;
        if tree.is_empty() {
            return Ok(Vec::new());
        }
        let records = self.sudo(true).with_context(vals! {"active_test": false});
        records._modified_triggers(&tree, create).await
    }

    /// `_modified_triggers(tree, create=False)` (models.py:6393): traverse a
    /// tree of field triggers on ``self``, traversing backwards field
    /// dependencies along the way, and collecting the `(field, records,
    /// created)` triples to recompute.
    ///
    /// The body sits behind a `dyn` future: the traversal recurses into
    /// itself (and back into `field_get` through the inverse-field reads),
    /// and a concrete future type would make the recursion an unprovable
    /// `Send` cycle.
    pub fn _modified_triggers<'a>(
        &'a self,
        tree: &'a TriggerTree,
        create: bool,
    ) -> crate::fields::BoxedFieldFuture<'a, Vec<(FieldDef, Records, bool)>> {
        Box::pin(self._modified_triggers_inner(tree, create))
    }

    async fn _modified_triggers_inner(
        &self,
        tree: &TriggerTree,
        create: bool,
    ) -> OdooResult<Vec<(FieldDef, Records, bool)>> {
        let mut result: Vec<(FieldDef, Records, bool)> = Vec::new();
        if self.is_empty() {
            return Ok(result);
        }
        let registry = self.env().registry();

        // first yield what to compute
        for key in &tree.root {
            result.push((self.field_by_key(key)?, self.clone(), create));
        }

        // then traverse dependencies backwards, and proceed recursively
        for (key, subtree) in tree.items() {
            let field = self.field_by_key(key)?;
            if create && matches!(field.ty, FieldType::Many2one | FieldType::Many2oneReference) {
                // upon creation, no other record has a reference to self
                continue;
            }

            let inverses: Vec<FieldKey> = registry.field_inverses()?.get(key).to_vec();
            if create
                && field.ty == FieldType::Many2many
                && field.store == Some(true)
                && inverses.is_empty()
            {
                // upon creation, no other record has a reference to self for
                // this M2M because no inverse has been able to use commands
                continue;
            }

            // subtree is another tree of dependencies
            let model = self.env().model(&field.model_name);
            let mut records: Option<Records> = None;
            for invf_key in &inverses {
                // use an inverse of field without domain
                let invf = registry.get_model(&invf_key.0)?.get_field(&invf_key.1)?.clone();
                let has_domain = match &invf.args {
                    FieldArgs::One2many { domain, .. }
                    | FieldArgs::Many2many { domain, .. }
                    | FieldArgs::Many2one { domain, .. } => !matches!(domain, crate::fields::DomainSpec::None),
                    _ => false,
                };
                if matches!(invf.ty, FieldType::One2many | FieldType::Many2many) && has_domain {
                    continue;
                }
                if invf.ty == FieldType::Many2oneReference {
                    // the records of the comodel whose reference field
                    // designates one of ``self`` (models.py:6419-6428)
                    let model_field = match &invf.args {
                        FieldArgs::Many2oneReference { model_field } => model_field.clone().unwrap_or_default(),
                        _ => String::new(),
                    };
                    let model_field_def = model.class().get_field(&model_field)?.clone();
                    let mut rec_ids: Vec<Id> = Vec::new();
                    for rec in self.iter() {
                        let model_value = match rec.field_get(&model_field_def).await {
                            Ok(value) => value,
                            Err(err) if matches!(err, OdooError::MissingError(_)) => continue,
                            Err(err) => return Err(err),
                        };
                        if model_value.as_str() != Some(field.model_name.as_str()) {
                            continue;
                        }
                        let rec_id = match rec.field_get(&invf).await {
                            Ok(value) => value,
                            Err(err) if matches!(err, OdooError::MissingError(_)) => continue,
                            Err(err) => return Err(err),
                        };
                        if let Some(id) = rec_id.as_i64().filter(|id| *id != 0) {
                            let id = Id::Db(id);
                            if !rec_ids.contains(&id) {
                                rec_ids.push(id);
                            }
                        }
                    }
                    records = Some(model.browse(rec_ids));
                } else {
                    // Python: `records = self[invf.name]`; missing records are
                    // discarded and the traversal retried on the remaining ones
                    let records_value = match self.recs(&invf.name).await {
                        Ok(records) => records,
                        Err(err) if matches!(err, OdooError::MissingError(_)) => {
                            self.exists().await?.recs(&invf.name).await?
                        }
                        Err(err) => return Err(err),
                    };
                    records = Some(records_value);
                }

                // TODO: find a better fix (models.py:6437-6442)
                if let Some(records) = records.as_mut() {
                    if field.model_name == records.model_name() {
                        if !self.ids().iter().any(Id::is_truthy) {
                            // if self are new, records should be new as well
                            let new_ids = records
                                .ids()
                                .iter()
                                .map(|id| match id {
                                    Id::Db(origin) if *origin != 0 => Id::New(NewId::with_origin(*origin)),
                                    other => other.clone(),
                                })
                                .collect::<Vec<_>>();
                            *records = records.browse(new_ids);
                        }
                        break;
                    }
                }
            }
            let records = match records {
                Some(records) => records,
                None => {
                    // Python's `for/else`: no inverse matched — find the
                    // records through the inverse field values
                    // (models.py:6443-6450)
                    let new_records = self.filtered(|rec| Box::pin(async move { Ok(!rec.id()?.is_truthy()) })).await?;
                    let real_records = self.difference(&new_records)?;
                    let mut records = model.browse(());
                    if !real_records.is_empty() {
                        let ids = real_records.ids().iter().map(Id::to_value).collect::<Vec<_>>();
                        records =
                            model.search(&v!([v!([field.name.clone(), "in", Value::from_vec(ids)])]), 0, None, Some("id")).await?;
                    }
                    if !new_records.is_empty() {
                        // Python: `field._get_cache(model.env)` — the records
                        // that have a value for the field in cache
                        let cache_records = self.env().cache().get_records(&model, &field, true).await?;
                        let new_ids: HashSet<Id> = self.ids().iter().cloned().collect();
                        let from_cache = cache_records
                            .filtered(|rec| {
                                let field = field.clone();
                                let new_ids = new_ids.clone();
                                Box::pin(async move {
                                    let value = rec.get(&field.name).await?;
                                    let ids = match value.as_slice() {
                                        Some(items) => items.iter().map(Id::from_value).collect::<OdooResult<Vec<_>>>()?,
                                        None => vec![Id::from_value(&value)?],
                                    };
                                    let ids: HashSet<Id> = ids.into_iter().collect();
                                    Ok(!ids.is_disjoint(&new_ids))
                                })
                            })
                            .await?;
                        records = records.union_one(&from_cache)?;
                    }
                    records
                }
            };
            result.extend(records._modified_triggers(subtree, create).await?);
        }
        Ok(result)
    }

    /// `_recompute_model(fnames=None)` (models.py:6448): process the pending
    /// computations of the fields of ``self``'s model.
    pub async fn _recompute_model(&self, fnames: Option<&[&str]>) -> OdooResult<()> {
        let fields = self.fields_by_names(fnames)?;
        for field in fields {
            if field.compute.is_some() && field.store == Some(true) {
                self._recompute_field(&field.name, None).await?;
            }
        }
        Ok(())
    }

    /// `_recompute_recordset(fnames=None)` (models.py:6462): process the
    /// pending computations of the fields of the records in ``self``.
    pub async fn _recompute_recordset(&self, fnames: Option<&[&str]>) -> OdooResult<()> {
        let ids = self.ids().to_vec();
        let fields = self.fields_by_names(fnames)?;
        for field in fields {
            if field.compute.is_some() && field.store == Some(true) {
                self._recompute_field(&field.name, Some(&ids)).await?;
            }
        }
        Ok(())
    }

    /// `_recompute_field(field, ids=None)` (models.py:6476): process the
    /// pending computations of ``field``. Python takes the field object; the
    /// port takes its name (that is what the registered method receives, and
    /// what `env.recompute_all` passes).
    pub async fn _recompute_field(&self, field_name: &str, ids: Option<&[Id]>) -> OdooResult<()> {
        let field = self.class().get_field(field_name)?;
        let key = field_key(&field.model_name, &field.name);
        // Python: `ids_to_compute = self.env.transaction.tocompute.get(field, ())`
        let ids_to_compute = self.env().records_to_compute(&key)?;
        let ids: Vec<Id> = match ids {
            None => ids_to_compute.ids().to_vec(),
            Some(ids) => ids
                .iter()
                .filter(|id| ids_to_compute.ids().contains(id))
                .cloned()
                .collect(),
        };
        if ids.is_empty() {
            return Ok(());
        }
        // do not force recomputation on new records; those will be recomputed
        // by accessing the field on the records (models.py:6485-6487)
        let records = self.browse(ids.into_iter().filter(Id::is_truthy).collect::<Vec<_>>());
        // Python: `field.recompute(records)` (fields.py:2037)
        field_recompute(field, &records).await
    }

    /// The fields named by ``fnames``, or every field of the model when
    /// ``fnames`` is `None` (the common shape of `_recompute_*` and
    /// `flush_*`).
    pub(crate) fn fields_by_names(&self, fnames: Option<&[&str]>) -> OdooResult<Vec<FieldDef>> {
        match fnames {
            None => Ok(self.class().fields.values().cloned().collect()),
            Some(fnames) => {
                let mut fields = Vec::with_capacity(fnames.len());
                for fname in fnames {
                    fields.push(self.class().get_field(fname)?.clone());
                }
                Ok(fields)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5): thin `method!` adapters
// above the inherent implementations.
// ---------------------------------------------------------------------------

crate::method! {
    /// `modified(fnames, create=False, before=False)` (models.py:6277).
    pub async fn modified(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Vec<String> = p.get("fnames", Vec::new())?;
        let create: bool = p.get("create", false)?;
        let before: bool = p.get("before", false)?;
        p.done()?;
        let names: Vec<&str> = fnames.iter().map(String::as_str).collect();
        recs.modified(&names, create, before).await?;
        Ok(Ret::None)
    }

    /// `_recompute_model(fnames=None)` (models.py:6448).
    pub async fn _recompute_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        let names = fnames.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        recs._recompute_model(names.as_deref()).await?;
        Ok(Ret::None)
    }

    /// `_recompute_recordset(fnames=None)` (models.py:6462).
    pub async fn _recompute_recordset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        let names = fnames.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        recs._recompute_recordset(names.as_deref()).await?;
        Ok(Ret::None)
    }

    /// `_recompute_field(field, ids=None)` (models.py:6476) — ``field`` is the
    /// field *name* (`env.recompute_all` passes it as a positional argument).
    pub async fn _recompute_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        let ids: Option<Vec<i64>> = p.opt("ids")?;
        p.done()?;
        let ids = ids.map(|ids| ids.into_iter().map(Id::Db).collect::<Vec<_>>());
        recs._recompute_field(&field_name, ids.as_deref()).await?;
        Ok(Ret::None)
    }
}

//
// The computation of field values (fields.py:2035-2102). Python keeps them on
// `Field`; the port cannot add methods to `FieldDef` (fields.rs belongs to
// another unit), so they are free functions here — `field_recompute` is
// `Field.recompute`, `field_compute_value` is `Field.compute_value`.
//

/// `Field.compute_value(records)` (fields.py:2084): invoke the compute method
/// on ``records``; the results are in cache.
///
/// The body is hidden behind a `dyn` future: the compute machinery and the
/// record traversal (`get` → `_compute_field_value` → `filtered_field`) form
/// an async recursion, and a concrete type would make an unboxable type cycle.
pub(crate) fn field_compute_value<'a>(field: &'a FieldDef, records: &'a Records) -> crate::fields::BoxedFieldFuture<'a, ()> {
    Box::pin(field_compute_value_inner(field, records))
}

async fn field_compute_value_inner(field: &FieldDef, records: &Records) -> OdooResult<()> {
    let env = records.env();
    // Python: `if self.compute_sudo: records = records.sudo()`
    let records = if field.compute_sudo == Some(true) { records.sudo(true) } else { records.clone() };
    // Python: `fields = records.pool.field_computed[self]` — the fields
    // computed by the same method
    let fields = field_computed_group(env.registry(), field).await?;

    // Just in case the compute method does not assign a value, we already mark
    // the computation as done. This is also necessary if the compute method
    // accesses the old value of the field: the field will be fetched with
    // _read(), which will flush() it. If the field is still to compute, the
    // latter flush() would recursively compute this field! (fields.py:2093)
    for computed in &fields {
        if computed.store == Some(true) {
            env.remove_to_compute(&field_key(&computed.model_name, &computed.name), &records)?;
        }
    }

    // Python: `with records.env.protecting(fields, records):
    // records._compute_field_value(self)`; a failure re-marks the stored
    // fields to compute.
    let outcome = env
        .protecting(vec![(fields.clone(), records.clone())], || async {
            records._compute_field_value(field).await
        })
        .await;
    if outcome.is_err() {
        for computed in &fields {
            if computed.store == Some(true) {
                env.add_to_compute(&field_key(&computed.model_name, &computed.name), &records)?;
            }
        }
    }
    outcome
}

/// `records.pool.field_computed[self]`: the group of fields computed by the
/// same compute method (the field itself when the group is unknown, like
/// Python's default).
pub(crate) async fn field_computed_group(
    registry: &std::sync::Arc<crate::registry::Registry>,
    field: &FieldDef,
) -> OdooResult<Vec<FieldDef>> {
    let key = field_key(&field.model_name, &field.name);
    let computed = registry.field_computed()?;
    let group = computed.get(&key).cloned().unwrap_or_else(|| vec![key.clone()]);
    let mut fields = Vec::with_capacity(group.len());
    for key in group {
        fields.push(registry.get_model(&key.0)?.get_field(&key.1).cloned()?);
    }
    Ok(fields)
}

/// How the computation applies to a recordset (`Field.recompute`'s two
/// `apply_except_missing` closures).
enum ComputeMode<'c> {
    /// `self.compute_value(records)`.
    Batch,
    /// `recursive_compute(records)`: compute only the records that are still
    /// to compute, record by record.
    Recursive { to_compute: &'c Records },
}

/// `Field.recompute(records)` (fields.py:2037): process the pending
/// computations of ``self`` on ``records``. This should be called only if
/// ``self`` is computed and stored.
///
/// The body is hidden behind a `dyn` future, like
/// [`field_compute_value`], to cut the async recursion
/// (`get` → `recompute` → `_compute_field_value` → `filtered_field` → `get`).
pub(crate) fn field_recompute<'a>(field: &'a FieldDef, records: &'a Records) -> crate::fields::BoxedFieldFuture<'a, ()> {
    Box::pin(field_recompute_inner(field, records))
}

async fn field_recompute_inner(field: &FieldDef, records: &Records) -> OdooResult<()> {
    let env = records.env();
    let key = field_key(&field.model_name, &field.name);
    let to_compute_ids = env.records_to_compute(&key)?;
    if to_compute_ids.is_empty() {
        return Ok(());
    }

    if field.recursive == Some(true) {
        // recursive computed fields are computed record by record, in order to
        // recursively handle dependencies inside records (fields.py:2057-2063)
        return apply_except_missing(field, &ComputeMode::Recursive { to_compute: &to_compute_ids }, records).await;
    }

    for record in records.iter() {
        if !to_compute_ids.ids().contains(&record.id()?) {
            continue;
        }
        // Python: `ids = tuple(expand_ids(record.id, to_compute_ids))`, then
        // `recs = record.browse(ids[:IN_MAX]).with_prefetch(ids)` — the batch
        // of records to compute together with ``record``
        let ids: Vec<Id> = crate::utils::expand_ids(record.id()?, to_compute_ids.ids().iter().cloned()).collect();
        let recs = record.browse(ids.iter().take(odoo::sql_db::IN_MAX).cloned().collect::<Vec<_>>());
        // Python: `.with_prefetch(ids)` — the port keeps no prefetch sequence
        // on recordsets (`with_prefetch` ignores it)
        let recs = recs.with_prefetch(Some(&ids));
        match apply_except_missing(field, &ComputeMode::Batch, &recs).await {
            Ok(()) => continue,
            // Python: `except AccessError: pass` — fall back on computing the
            // single record
            Err(err) if matches!(err, OdooError::AccessError(_)) => field_compute_value(field, &record).await?,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// `apply_except_missing(func, records)` (fields.py:2043): apply the
/// computation on ``records``, with a fallback ignoring non-existent records.
async fn apply_except_missing(field: &FieldDef, mode: &ComputeMode<'_>, records: &Records) -> OdooResult<()> {
    match run_computation(field, mode, records).await {
        Ok(()) => Ok(()),
        Err(err) if matches!(err, OdooError::MissingError(_)) => {
            let existing = records.exists().await?;
            if !existing.is_empty() {
                run_computation(field, mode, &existing).await?;
            }
            // mark the field as computed on missing records, otherwise they
            // remain to compute forever, which may lead to an infinite loop
            // (fields.py:2049-2052)
            let missing = records.difference(&existing)?;
            let computed = field_computed_group(records.env().registry(), field).await?;
            for computed in computed {
                records
                    .env()
                    .remove_to_compute(&field_key(&computed.model_name, &computed.name), &missing)?;
            }
            Ok(())
        }
        Err(err) => Err(err),
    }
}

/// The computation itself, per [`ComputeMode`] (the `func` of
/// `apply_except_missing`).
async fn run_computation(field: &FieldDef, mode: &ComputeMode<'_>, records: &Records) -> OdooResult<()> {
    match mode {
        ComputeMode::Batch => field_compute_value(field, records).await,
        ComputeMode::Recursive { to_compute } => {
            for record in records.iter() {
                if to_compute.ids().contains(&record.id()?) {
                    field_compute_value(field, &record).await?;
                }
            }
            Ok(())
        }
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("modified", modified).private(),
        Method::new("_recompute_model", _recompute_model),
        Method::new("_recompute_recordset", _recompute_recordset),
        Method::new("_recompute_field", _recompute_field),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// A registry with `res.partner(name, size)` where `size` is a stored
    /// computed field (`size` computes from `name`), and the base method chains
    /// installed.
    fn test_registry() -> (Arc<Registry>, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name")));
        class.fields.insert(
            "size".into(),
            defined("res.partner", FieldDef::integer("size").compute("_compute_size").store(true)),
        );
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("res.partner", Arc::new(class.clone()));
        // `size` computes from `name` (the `field_depends` entry the setup
        // computes from the compute method's `@api.depends`)
        registry
            .field_depends
            .insert(field_key("res.partner", "size"), vec!["name".to_string()]);
        // install the base methods on the class, like the registry composition does
        let mut chains = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            let chain = chains
                .entry(method.name.to_string())
                .or_insert_with(|| Vec::new());
            chain.push(method);
        }
        // the compute method of `size`: stores 42 in the cache
        chains.entry("_compute_size".to_string()).or_default().push(Method::new(
            "_compute_size",
            |recs, _args, _kwargs, _cx| {
                Box::pin(async move {
                    let field = recs.class().get_field("size")?;
                    let values = vec![v!(42); recs.len()];
                    recs.env().cache().update(recs, field, values, false).await?;
                    Ok(Ret::None)
                })
            },
        ));
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.partner", Arc::new(class.clone()));
        (Arc::new(registry), Arc::new(class))
    }

    fn test_env() -> (Environment, Arc<ModelClass>) {
        let (registry, class) = test_registry();
        (Environment::detached(registry), class)
    }

    /// The same registry on a `Cursor::null`: the flush that precedes a
    /// recompute on real records succeeds.
    fn null_env() -> (Environment, Arc<ModelClass>) {
        let (registry, class) = test_registry();
        (Environment::null_cursor(registry), class)
    }

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does — the to-compute bookkeeping keys the
    /// fields with their model name.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    #[tokio::test]
    async fn test_modified_early_returns() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        // no records or no fields: nothing to do
        recs.modified(&[], false, false).await.unwrap();
        let empty = Records::new(env.clone(), class, ());
        empty.modified(&["name"], false, false).await.unwrap();
        // a modified field that does not exist is an error
        let err = recs.modified(&["nope"], false, false).await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }

    /// `modified` walks the trigger tree the registry computes and marks the
    /// dependent stored field for recomputation (models.py:6362-6391).
    #[tokio::test]
    async fn test_modified_marks_dependent_fields() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        // `size` computes from `name`: modifying `name` marks `size` to compute
        recs.modified(&["name"], false, false).await.unwrap();
        assert_eq!(env.fields_to_compute(), vec![field_key("res.partner", "size")]);
        // a field nothing depends on marks nothing
        recs.modified(&["size"], false, false).await.unwrap();
        assert_eq!(env.fields_to_compute(), vec![field_key("res.partner", "size")]);
    }

    #[tokio::test]
    async fn test_modified_registered_walks_trigger_trees() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        let kwargs = vals! {"fnames": v!(["name"]), "create": v!(true)};
        recs.call("modified", &[], &kwargs).await.unwrap();
        assert_eq!(env.fields_to_compute(), vec![field_key("res.partner", "size")]);
    }

    #[tokio::test]
    async fn test_recompute_model_and_recordset() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        // no pending computation: the loops do nothing
        recs._recompute_model(None).await.unwrap();
        recs._recompute_recordset(None).await.unwrap();
        recs._recompute_model(Some(&["name"])).await.unwrap();
        // a field that does not exist is an error
        let err = recs._recompute_model(Some(&["nope"])).await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }

    #[tokio::test]
    async fn test_recompute_field_without_pending_computation() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        // nothing to compute yet: _recompute_field returns without doing anything
        recs._recompute_field("size", None).await.unwrap();
        recs._recompute_field("size", Some(&[Id::Db(1)])).await.unwrap();
        // a non-computed field is refused by add_to_compute
        let name_key = field_key("res.partner", "name");
        assert!(env.add_to_compute(&name_key, &recs.browse(1)).is_err());
        // the registered adapter without a field name falls back to the empty
        // name, which no model has
        let err = recs.call("_recompute_field", &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }

    /// With a pending computation, the filtered ids reach the compute (the
    /// compute method runs and the pending mark is removed), through the
    /// inherent method and the registered one (the registered method receives
    /// the field name, as `env.recompute_all` does). The flush that comes
    /// first succeeds on the null cursor.
    #[tokio::test]
    async fn test_recompute_field_with_pending_computation() {
        let (env, class) = null_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        let key = field_key("res.partner", "size");
        // mark `size` to compute on record 1 (add_to_compute checks store+compute)
        env.add_to_compute(&key, &recs.browse(1)).unwrap();
        assert_eq!(env.fields_to_compute(), vec![key.clone()]);
        // the ids filter keeps only the records marked to compute: record 2
        // only is dropped without touching the compute
        recs._recompute_field("size", Some(&[Id::Db(2)])).await.unwrap();
        assert_eq!(env.fields_to_compute(), vec![key.clone()]);
        // computing record 1 runs `_compute_size` and clears the pending mark
        recs._recompute_field("size", Some(&[Id::Db(1), Id::Db(2)])).await.unwrap();
        assert!(env.fields_to_compute().is_empty());
        let size = class.get_field("size").unwrap();
        let value = env.cache().get(&recs.browse(1), size).await.unwrap();
        assert_eq!(value, v!(42));
    }

    #[tokio::test]
    async fn test_recompute_field_registered_with_pending_computation() {
        let (env, class) = null_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        let key = field_key("res.partner", "size");
        env.add_to_compute(&key, &recs.browse(1)).unwrap();
        recs.call("_recompute_field", &[v!("size")], &Object::new()).await.unwrap();
        assert!(env.fields_to_compute().is_empty());
    }

    #[tokio::test]
    async fn test_modified_registered_unknown_field() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        // an unknown field is refused before the traversal
        let kwargs = vals! {"fnames": v!(["unknown"])};
        let err = recs.call("modified", &[], &kwargs).await.unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }
}
