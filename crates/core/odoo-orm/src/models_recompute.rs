//! Port of `odoo/orm/models.py` lines 6278-6488 — the cache invalidation and
//! recomputation management of `BaseModel` (unit: orm-records).
//!
//! `modified()` marks the fields that depend on the modified ones for
//! recomputation, walking the *trigger tree* the registry keeps for every
//! field (`Registry::get_field_trigger_tree`, unit orm-registry). The tree
//! type and the traversal helpers of the registry do not exist yet, so the
//! traversal (`_modified` / `_modified_triggers`) stops at the tree lookup;
//! the recomputation entry points (`_recompute_model` / `_recompute_recordset`
//! / `_recompute_field`) are complete — note that the environments layer
//! (`env.recompute_all`) calls `_recompute_field` with the field *name*, which
//! is what the registered method accepts.

use odoo::prelude::*;

use crate::fields::{field_key, FieldDef};
use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::records::Records;

impl Records {
    /// `modified(fnames, create=False, before=False)` (models.py:6277): notify
    /// that fields have been (or will be) modified on ``self``. This
    /// invalidates the cache where necessary, and prepares the recomputation
    /// of dependent stored fields.
    pub async fn modified(&self, fnames: &[&str], create: bool, before: bool) -> OdooResult<()> {
        if self.is_empty() || fnames.is_empty() {
            return Ok(());
        }
        // the fields modified on self (models.py:6326)
        let mut fields = Vec::with_capacity(fnames.len());
        for fname in fnames {
            fields.push(self.class().get_field(fname)?.clone());
        }
        // Python: `todo = [self._modified(fields, create)]`, then the loop over
        // the yielded `(field, records, create)` triples marks them for
        // recomputation (add_to_compute) or invalidates their cache. The whole
        // traversal needs the registry's trigger trees.
        let _ = (create, before);
        self._modified(&fields, create).await?;
        Ok(())
    }

    /// `_modified(fields, create)` (models.py:6362): traverse the tree of field
    /// triggers on ``self``, and return the `(field, records, created)` triples
    /// to recompute. The trees are merged and evaluated at once, discarding the
    /// subtrees of non-stored fields that have no data in cache
    /// (`select`, models.py:6375).
    pub async fn _modified(&self, fields: &[FieldDef], create: bool) -> OdooResult<Vec<(FieldDef, Records, bool)>> {
        let _ = (fields, create);
        // Python: `tree = self.pool.get_trigger_tree(fields, select=select)`,
        // then `self.sudo().with_context(active_test=False)._modified_triggers(tree, create)`.
        // The trigger trees and their registry (`Registry::get_trigger_tree`,
        // `field_inverses`) are maintained by unit orm-registry.
        todo!("TODO(port): models.py:6378 uses Registry::get_field_trigger_tree (unit orm-registry)")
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
        // Python: `field.recompute(records)` — the Field machinery of
        // fields.py:2037 belongs to units orm-fields-1/2.
        let _ = records;
        todo!("TODO(port): models.py:6488 uses Field::recompute (units orm-fields-1/2)")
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
    /// computed field, and the base method chains installed.
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name")));
        class.fields.insert(
            "size".into(),
            defined("res.partner", FieldDef::integer("size").compute("_compute_size").store(true)),
        );
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("res.partner", Arc::new(class.clone()));
        // install the base methods on the class, like the registry composition does
        let mut chains = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            let chain = chains
                .entry(method.name.to_string())
                .or_insert_with(|| Vec::new());
            chain.push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.partner", Arc::new(class.clone()));
        (Environment::detached(Arc::new(registry)), Arc::new(class))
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

    /// The traversal itself is blocked on the registry trigger trees
    /// (models.py:6378, unit orm-registry) — a `todo!`, which panics.
    #[tokio::test]
    #[should_panic(expected = "uses Registry::get_field_trigger_tree (unit orm-registry)")]
    async fn test_modified_needs_trigger_trees() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.modified(&["name"], false, false).await.unwrap();
    }

    #[tokio::test]
    #[should_panic(expected = "uses Registry::get_field_trigger_tree (unit orm-registry)")]
    async fn test_modified_registered_needs_trigger_trees() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let kwargs = vals! {"fnames": v!(["name"]), "create": v!(true)};
        recs.call("modified", &[], &kwargs).await.unwrap();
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

    /// With a pending computation, the filtered ids reach the compute —
    /// `Field::recompute` (fields.py:2037, units orm-fields-1/2) — a `todo!`,
    /// which panics, through the inherent method and the registered one (the
    /// registered method receives the field name, as `env.recompute_all` does).
    #[tokio::test]
    #[should_panic(expected = "uses Field::recompute (units orm-fields-1/2)")]
    async fn test_recompute_field_with_pending_computation() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        let key = field_key("res.partner", "size");
        // mark `size` to compute on record 1 (add_to_compute checks store+compute)
        env.add_to_compute(&key, &recs.browse(1)).unwrap();
        assert_eq!(env.fields_to_compute(), vec![key.clone()]);
        // the ids filter keeps only the records marked to compute: record 2
        // only is dropped without touching the compute
        recs._recompute_field("size", Some(&[Id::Db(2)])).await.unwrap();
        recs._recompute_field("size", Some(&[Id::Db(1), Id::Db(2)])).await.unwrap();
    }

    #[tokio::test]
    #[should_panic(expected = "uses Field::recompute (units orm-fields-1/2)")]
    async fn test_recompute_field_registered_with_pending_computation() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        let key = field_key("res.partner", "size");
        env.add_to_compute(&key, &recs.browse(1)).unwrap();
        recs.call("_recompute_field", &[v!("size")], &Object::new()).await.unwrap();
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
