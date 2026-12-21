//! Port of `odoo/orm/registry.py` — the setup of models and fields, the
//! trigger trees and the field maps (unit: orm-registry) — plus the setup
//! phase of `odoo/orm/model_classes.py` (`setup_model_classes`,
//! `_prepare_setup`, `_setup`, `_setup_fields`, `_add_manual_models`,
//! `_add_manual_fields`).
//!
//! The port composes the definitions ([`crate::addon::ModelDef`]) into the
//! plain [`ModelClass`] values of the registry (`docs/ORM_DESIGN.md` §3/§4);
//! what Python memoizes as cached properties lives in interior-mutable fields
//! of [`Registry`] and is invalidated by [`Registry::reset_cached_properties`]
//! (Python `odoo.tools.func.reset_cached_properties`).

use std::collections::HashSet;
use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};

use odoo::prelude::*;
use odoo::sql_db::Cursor;

use odoo_tools::misc::Collector;

use crate::addon::ModelDef;
use crate::environments::cache::{CacheData, CacheLayer, CacheParent};
use crate::environments::{Environment, Transaction};
use crate::fields::{field_key, FieldDef, FieldKey, FieldType, TranslateSpec};
use crate::method::{Method, Ret};
use crate::model_classes::{
    _add_inherited_fields, _check_inherits, add_field, collect_table_objects, merge_field_defs,
};
use crate::registry::Registry;
use crate::utils::SUPERUSER_ID;

/// The path of a trigger tree edge: the fields to inverse, most derived last
/// (Python: a tuple of fields).
pub type TriggerPath = Vec<FieldKey>;

/// `_field_triggers` (registry.py:740): the field triggers, i.e. the inverse
/// of the field dependencies, as ``{field: {path: fields}}`` where ``field``
/// is a dependency, ``path`` a sequence of fields to inverse and ``fields``
/// the collection of fields that depend on it.
pub type FieldTriggers = IndexMap<FieldKey, IndexMap<TriggerPath, IndexSet<FieldKey>>>;

/// `field_computed` (registry.py:611): each field mapped to the fields
/// computed by the same method.
pub type FieldComputed = IndexMap<FieldKey, Vec<FieldKey>>;

/// The triggers of a field F is a tree that contains the fields that depend
/// on F, together with the fields to inverse to find out which records to
/// recompute (`TriggerTree`, registry.py:1192).
///
/// For instance, assume that G depends on F, H depends on X.F, I depends on
/// W.X.F, and J depends on Y.F. The triggers of F will be the tree:
///
/// ```text
///                              [G]
///                            X/   \Y
///                          [H]     [J]
///                        W/
///                      [I]
/// ```
///
/// This tree provides perfect support for the trigger mechanism: when F is
/// modified on records,
/// - mark G to recompute on records,
/// - mark H to recompute on inverse(X, records),
/// - mark I to recompute on inverse(W, inverse(X, records)),
/// - mark J to recompute on inverse(Y, records).
///
/// The nodes are keyed by field identity (`FieldKey`); the fields of the root
/// are the ones to recompute.
#[derive(Clone, Debug, Default)]
pub struct TriggerTree {
    /// The fields in the root node (Python `root`).
    pub root: IndexSet<FieldKey>,
    subtrees: IndexMap<FieldKey, TriggerTree>,
}

impl TriggerTree {
    /// Whether the tree is empty (`__bool__`).
    pub fn is_empty(&self) -> bool {
        self.root.is_empty() && self.subtrees.is_empty()
    }

    /// `increase(key)`: the subtree for ``key``, created empty when missing.
    pub fn increase(&mut self, key: FieldKey) -> &mut TriggerTree {
        self.subtrees.entry(key).or_default()
    }

    /// `items()`: the subtrees with their labels.
    pub fn items(&self) -> impl Iterator<Item = (&FieldKey, &TriggerTree)> {
        self.subtrees.iter()
    }

    /// `depth_first()`: this tree, then every subtree, depth first.
    pub fn depth_first<'a>(&'a self) -> Vec<&'a TriggerTree> {
        let mut result = vec![self];
        for subtree in self.subtrees.values() {
            result.extend(subtree.depth_first());
        }
        result
    }

    /// `merge(trees, select)` (registry.py:1239): merge trigger trees into a
    /// single tree. The function ``select`` is called on every field to
    /// determine which fields should be kept in the tree nodes; this enables
    /// to discard some fields from the tree nodes.
    pub fn merge(
        registry: &Registry,
        trees: &[&TriggerTree],
        select: &impl Fn(&FieldDef) -> bool,
    ) -> TriggerTree {
        let mut root_fields: IndexSet<FieldKey> = IndexSet::new();
        let mut subtrees_to_merge: IndexMap<FieldKey, Vec<&TriggerTree>> = IndexMap::new();

        for tree in trees {
            root_fields.extend(tree.root.iter().cloned());
            for (label, subtree) in tree.items() {
                subtrees_to_merge.entry(label.clone()).or_default().push(subtree);
            }
        }

        // the root node contains the collected fields for which select is true
        let mut result = TriggerTree::default();
        for field in root_fields {
            if select_field(registry, &field, select) {
                result.root.insert(field);
            }
        }
        for (label, subtrees) in subtrees_to_merge {
            let subtree = TriggerTree::merge(registry, &subtrees, select);
            if !subtree.is_empty() {
                result.subtrees.insert(label, subtree);
            }
        }
        result
    }
}

/// Apply ``select`` to a field key, resolving it through the registry; a
/// field that does not resolve is not selected (Python cannot be in that
/// case, the keys always resolve).
fn select_field(registry: &Registry, key: &FieldKey, select: &impl Fn(&FieldDef) -> bool) -> bool {
    match registry.get_model(&key.0).and_then(|class| class.get_field(&key.1).cloned()) {
        Ok(field) => select(&field),
        Err(_) => false,
    }
}

impl Registry {
    /// `reset_cached_properties(self)` (odoo.tools.func): clear the memoized
    /// properties of the registry — the trigger structures and the field
    /// maps. The loading and the incremental setup call it (registry.py:454,
    /// 500, 590, 683).
    pub fn reset_cached_properties(&self) {
        *self.field_triggers_cache() = None;
        *self.field_inverses_cache() = None;
        *self.field_computed_cache() = None;
        self.field_trigger_trees().clear();
        self.is_modifying_relations().clear();
    }

    /// `field_inverses` (registry.py:602, cached_property): the inverse
    /// fields of every relational field, as a `Collector`.
    pub fn field_inverses(self: &Arc<Self>) -> OdooResult<Arc<Collector<FieldKey, FieldKey>>> {
        {
            let cached = self.field_inverses_cache();
            if let Some(result) = &*cached {
                return Ok(Arc::clone(result));
            }
        }
        let mut result = Collector::new();
        for model in self.models() {
            for field in model.fields.values() {
                // `Field.setup_inverses(registry, result)`: the base
                // `_Relational` has none; One2many and Many2many register
                // their inverses (fields_relational.py:88, 947, 1366)
                match field.ty {
                    FieldType::One2many => {
                        crate::fields_relational::one2many_setup_inverses(field, self, &mut result)?;
                    }
                    FieldType::Many2many => {
                        crate::fields_relational::many2many_setup_inverses(field, self, &mut result)?;
                    }
                    _ => {}
                }
            }
        }
        let result = Arc::new(result);
        *self.field_inverses_cache() = Some(Arc::clone(&result));
        Ok(result)
    }

    /// `field_computed` (registry.py:611, cached_property): a dict mapping
    /// each field to the fields computed by the same method.
    pub fn field_computed(self: &Arc<Self>) -> OdooResult<Arc<FieldComputed>> {
        {
            let cached = self.field_computed_cache();
            if let Some(result) = &*cached {
                return Ok(Arc::clone(result));
            }
        }
        let mut computed = FieldComputed::default();
        for (model_name, model) in self.models.iter() {
            // groups: the fields computed by the same method, in field order
            let mut groups: IndexMap<&'static str, Vec<FieldKey>> = IndexMap::new();
            for field in model.fields.values() {
                if let Some(compute) = field.compute.as_ref().and_then(|compute| compute.as_name()) {
                    let key = field_key(model_name, &field.name);
                    computed.insert(key.clone(), Vec::new());
                    groups.entry(compute).or_default().push(key);
                }
            }
            for (compute, group) in groups {
                if group.len() < 2 {
                    for key in &group {
                        computed.get_mut(key).expect("inserted above").push(key.clone());
                    }
                    continue;
                }
                for key in &group {
                    computed
                        .get_mut(key)
                        .expect("inserted above")
                        .extend(group.iter().cloned());
                }
                let fields = group
                    .iter()
                    .filter_map(|key| {
                        self.get_model(&key.0)
                            .and_then(|class| class.get_field(&key.1).map(|field| field.clone()))
                            .ok()
                    })
                    .collect::<Vec<_>>();
                if fields.iter().map(|field| field.compute_sudo).collect::<Vec<_>>().windows(2).any(|pair| pair[0] != pair[1]) {
                    let fnames = fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>().join(", ");
                    log::warn!(
                        "{model_name}: inconsistent 'compute_sudo' for computed fields {fnames}. \
                         Either set 'compute_sudo' to the same value on all those fields, or \
                         use distinct compute methods for sudoed and non-sudoed fields. (method {compute})"
                    );
                }
                if fields.iter().map(|field| field.precompute).collect::<Vec<_>>().windows(2).any(|pair| pair[0] != pair[1]) {
                    let fnames = fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>().join(", ");
                    log::warn!(
                        "{model_name}: inconsistent 'precompute' for computed fields {fnames}. \
                         Either set all fields as precompute=True (if possible), or \
                         use distinct compute methods for precomputed and non-precomputed fields."
                    );
                }
                if fields.iter().map(|field| field.store).collect::<Vec<_>>().windows(2).any(|pair| pair[0] != pair[1]) {
                    let fnames1 = fields
                        .iter()
                        .filter(|field| field.store != Some(true))
                        .map(|field| field.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let fnames2 = fields
                        .iter()
                        .filter(|field| field.store == Some(true))
                        .map(|field| field.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    log::warn!(
                        "{model_name}: inconsistent 'store' for computed fields, \
                         accessing {fnames1} may recompute and update {fnames2}. \
                         Use distinct compute methods for stored and non-stored fields."
                    );
                }
            }
        }
        let computed = Arc::new(computed);
        *self.field_computed_cache() = Some(Arc::clone(&computed));
        Ok(computed)
    }

    /// `_field_triggers` (registry.py:740, cached_property).
    pub fn field_triggers(self: &Arc<Self>) -> OdooResult<Arc<FieldTriggers>> {
        {
            let cached = self.field_triggers_cache();
            if let Some(result) = &*cached {
                return Ok(Arc::clone(result));
            }
        }
        let mut triggers: FieldTriggers = IndexMap::new();
        for (model_name, model) in self.models.iter() {
            if model.is_abstract() {
                continue;
            }
            for field in model.fields.values() {
                let dependencies = match resolve_depends(model_name, field, self) {
                    Ok(dependencies) => dependencies,
                    Err(err) => {
                        // dependencies of custom fields may not exist; ignore
                        // that case
                        if !field.manual {
                            return Err(err);
                        }
                        continue;
                    }
                };
                let key = field_key(model_name, &field.name);
                for dependency in dependencies {
                    let (dep_field, path) = dependency.split_last().expect("non-empty chain");
                    let path: TriggerPath = path.iter().rev().cloned().collect();
                    triggers
                        .entry(dep_field.clone())
                        .or_default()
                        .entry(path)
                        .or_default()
                        .insert(key.clone());
                }
            }
        }
        let triggers = Arc::new(triggers);
        *self.field_triggers_cache() = Some(Arc::clone(&triggers));
        Ok(triggers)
    }

    /// `get_field_trigger_tree(field)` (registry.py:690): return the trigger
    /// tree of a field by computing it from the transitive closure of field
    /// triggers.
    pub fn get_field_trigger_tree(self: &Arc<Self>, field: &FieldKey) -> OdooResult<Arc<TriggerTree>> {
        {
            let trees = self.field_trigger_trees();
            if let Some(tree) = trees.get(field) {
                return Ok(Arc::clone(tree));
            }
        }

        let triggers = self.field_triggers()?;

        if !triggers.contains_key(field) {
            return Ok(Arc::new(TriggerTree::default()));
        }

        // transitive_triggers(field, prefix=(), seen=()) (registry.py:704)
        fn transitive_triggers(
            registry: &Registry,
            triggers: &FieldTriggers,
            field: &FieldKey,
            prefix: &[FieldKey],
            seen: &[FieldKey],
            out: &mut Vec<(TriggerPath, Vec<FieldKey>)>,
        ) -> OdooResult<()> {
            if seen.contains(field) {
                return Ok(());
            }
            let Some(paths) = triggers.get(field) else { return Ok(()) };
            for (path, targets) in paths {
                let full_path = concat(registry, prefix, path)?;
                out.push((full_path.clone(), targets.iter().cloned().collect()));
                for target in targets {
                    let mut seen = seen.to_vec();
                    seen.push(field.clone());
                    transitive_triggers(registry, triggers, target, &full_path, &seen, out)?;
                }
            }
            Ok(())
        }

        /// `concat(seq1, seq2)` (registry.py:713): concatenate two paths,
        /// collapsing a trailing many2one followed by its direct one2many
        /// inverse (the pair designates the same records).
        fn concat(registry: &Registry, seq1: &[FieldKey], seq2: &[FieldKey]) -> OdooResult<TriggerPath> {
            if !seq1.is_empty() && !seq2.is_empty() {
                let f1 = registry
                    .get_model(&seq1[seq1.len() - 1].0)
                    .and_then(|class| class.get_field(&seq1[seq1.len() - 1].1).cloned());
                let f2 = registry.get_model(&seq2[0].0).and_then(|class| class.get_field(&seq2[0].1).cloned());
                if let (Ok(f1), Ok(f2)) = (&f1, &f2) {
                    let f2_inverse = match &f2.args {
                        crate::fields::FieldArgs::One2many { inverse_name, .. } => inverse_name.clone().unwrap_or_default(),
                        _ => String::new(),
                    };
                    if f1.ty == FieldType::Many2one
                        && f2.ty == FieldType::One2many
                        && f1.name == f2_inverse
                        && f1.model_name == f2.comodel().unwrap_or_default()
                        && f1.comodel().unwrap_or_default() == f2.model_name
                    {
                        return concat(registry, &seq1[..seq1.len() - 1], &seq2[1..]);
                    }
                }
            }
            let mut result = seq1.to_vec();
            result.extend(seq2.iter().cloned());
            Ok(result)
        }

        let mut tree = TriggerTree::default();
        let mut paths = Vec::new();
        transitive_triggers(self, &triggers, field, &[], &[], &mut paths)?;
        for (path, targets) in paths {
            let mut current = &mut tree;
            for label in &path {
                current = current.increase(label.clone());
            }
            if !targets.is_empty() {
                current.root.extend(targets);
            }
        }

        let tree = Arc::new(tree);
        self.field_trigger_trees().insert(field.clone(), Arc::clone(&tree));
        Ok(tree)
    }

    /// `get_trigger_tree(fields, select)` (registry.py:651): return the
    /// trigger tree to traverse when ``fields`` have been modified. The
    /// function ``select`` is called on every field to determine which fields
    /// should be kept in the tree nodes; this enables to discard some
    /// unnecessary fields from the tree nodes.
    pub fn get_trigger_tree(
        self: &Arc<Self>,
        fields: &[FieldDef],
        select: impl Fn(&FieldDef) -> bool,
    ) -> OdooResult<TriggerTree> {
        let mut trees = Vec::new();
        let triggers = self.field_triggers()?;
        for field in fields {
            let key = field_key(&field.model_name, &field.name);
            if triggers.contains_key(&key) {
                trees.push(self.get_field_trigger_tree(&key)?);
            }
        }
        let trees: Vec<&TriggerTree> = trees.iter().map(Arc::as_ref).collect();
        Ok(TriggerTree::merge(self, &trees, &select))
    }

    /// `get_dependent_fields(field)` (registry.py:664): return the fields
    /// that depend on ``field``.
    pub fn get_dependent_fields(self: &Arc<Self>, field: &FieldKey) -> OdooResult<Vec<FieldKey>> {
        let triggers = self.field_triggers()?;
        if !triggers.contains_key(field) {
            return Ok(Vec::new());
        }
        let tree = self.get_field_trigger_tree(field)?;
        let mut result = Vec::new();
        for tree in tree.depth_first() {
            for key in &tree.root {
                if !result.contains(key) {
                    result.push(key.clone());
                }
            }
        }
        Ok(result)
    }

    /// `is_modifying_relations(field)` (registry.py:770): return whether
    /// ``field`` has dependent fields on some records, and that modifying it
    /// might change the dependent records.
    ///
    /// Named `is_modifying_relation` here: the `is_modifying_relations`
    /// (plural) name is the accessor of the memo map.
    pub fn is_modifying_relation(self: &Arc<Self>, field: &FieldKey) -> OdooResult<bool> {
        {
            let memo = self.is_modifying_relations();
            if let Some(result) = memo.get(field) {
                return Ok(*result);
            }
        }
        let triggers = self.field_triggers()?;
        let result = triggers.contains_key(field)
            && (field_relational(self, field)?
                || !self.field_inverses()?.get(field).is_empty()
                || self
                    .get_dependent_fields(field)?
                    .iter()
                    .any(|dep| {
                        field_relational(self, dep).unwrap_or(false)
                            || !self.field_inverses().map(|inverses| inverses.get(dep).is_empty()).unwrap_or(true)
                    }));
        self.is_modifying_relations().insert(field.clone(), result);
        Ok(result)
    }

    /// `_discard_fields(fields)` (registry.py:672): discard the given fields
    /// from the registry's internal data structures.
    pub fn discard_fields(&mut self, fields: &[FieldKey]) {
        for key in fields {
            self.field_depends.shift_remove(key);
            self.field_depends_context.shift_remove(key);
            self.not_null_fields.remove(key);
        }
        // discard fields from all cached properties
        self.reset_cached_properties();
        self.field_setup_dependents.retain(|_, dependents| {
            dependents.retain(|dependent| !fields.contains(dependent));
            !dependents.is_empty()
        });
        for key in fields {
            self.field_setup_dependents.shift_remove(key);
        }
    }

    /// `registry.load(module)` (registry.py:435): load a module in the
    /// registry, and return the names of the directly modified models.
    ///
    /// Deviation from Python: the definitions come from the caller (the
    /// module loader passes the `AddonDef.models` of the module, the port's
    /// equivalent of `models.MetaModel._module_to_models__`).
    ///
    /// This is the body of the `Registry::load` stub of `registry.rs`; the
    /// integrator points the stub at it.
    pub fn load_module(&mut self, module: &str, model_defs: &[Arc<dyn ModelDef>]) -> OdooResult<Vec<String>> {
        // clear cache to ensure consistency, but do not signal it
        if self.ready {
            return Err(OdooError::internal("Cannot load() when registry is ready"));
        }
        for (_seq, cache) in self.registry_caches().values() {
            cache.clear();
        }
        self.reset_cached_properties();

        // instantiate the definitions and add them to the pool
        let mut model_names = Vec::with_capacity(model_defs.len());
        for model_def in model_defs {
            let model_cls = crate::model_classes::add_to_registry(self, Arc::clone(model_def))?;
            model_names.push(model_cls.name.clone());
        }
        let _ = module;
        Ok(model_names)
    }

    /// `registry._setup_models__(cr, model_names=None)` (registry.py:467):
    /// perform the setup of models. This must be called after loading modules
    /// and before using the ORM.
    ///
    /// When given ``model_names``, it performs an incremental setup: only the
    /// models impacted by the given ``model_names`` and all the
    /// already-marked models will be set up. Otherwise, all models are set
    /// up.
    ///
    /// Deviations from Python: the environment is built from the transaction
    /// of the cursor (the port's loading keeps a snapshot registry in it —
    /// see porting/status/modules-loading.md); when the cursor has no
    /// transaction, the env-dependent steps (the registry hooks) are skipped.
    pub async fn _setup_models(&mut self, cr: &Cursor, model_names: Option<&[String]>) -> OdooResult<()> {
        let transaction = Transaction::current(cr);
        let env = match &transaction {
            Some(transaction) => Some(Environment::new(
                cr.clone(),
                SUPERUSER_ID,
                Object::new(),
                false,
                transaction.registry(),
            )?),
            None => None,
        };
        if let Some(env) = &env {
            env.invalidate_all(true).await?;
        }

        // Uninstall registry hooks. Because of the condition, this only
        // happens on a fully loaded registry, and not on a registry being
        // loaded.
        match (&transaction, self.ready) {
            (Some(transaction), true) => {
                transaction.will_change_registry();
                if let Some(env) = &env {
                    for name in env.model_names() {
                        if let Ok(model) = env.try_model(name) {
                            let _ = model.call("_unregister_hook", &[], &Object::new()).await;
                        }
                    }
                }
                // clear cache to ensure consistency, we are ready, so it will
                // signal the change anyways because the registry changes
                transaction.invalidate_ormcache("stable");
            }
            (Some(transaction), false) => {
                // loading the registry, or running at_install tests: clear
                // cache to ensure consistency, but do not signal it
                transaction.invalidate_ormcache("stable");
                // the layers opened before the setup get a parent holding the
                // invalidation, so that the values cached during the loading
                // are hidden (registry.py:493-497)
                let ormcaches = transaction.lock().ormcaches.clone();
                for (name, layer) in ormcaches {
                    let mut layer = layer.lock().expect("ormcache layer lock");
                    if layer.parent.is_none() {
                        let parent = CacheData::new(CacheLayer::COUNT);
                        parent.insert(crate::environments::CacheKey::raw("invalidated_in_setup"), Value::from(true));
                        let parent = Arc::new(parent);
                        layer.parent = Some(CacheParent::RegistryData(Arc::clone(&parent)));
                        let mut data = transaction.lock();
                        let sequence = data.registry_caches.get(&name).map(|(sequence, _)| *sequence).unwrap_or(0);
                        data.registry_caches.insert(name, (sequence, parent));
                    }
                }
                log::debug!("skip signaling for previous invalidations");
            }
            (None, _) => {
                // no transaction on the cursor (a unit-test registry): the
                // ormcache layers do not exist yet
                log::debug!("setup_models without a transaction: skipping the ormcache invalidation");
            }
        }

        self.reset_cached_properties();

        // model classes on which to *not* recompute field_depends[_context]
        let mut models_field_depends_done: IndexSet<String> = IndexSet::new();

        match model_names {
            None => {
                self.many2many_relations.clear();
                self.field_setup_dependents.clear();

                // mark all models for setup
                {
                    let mut compositions = self.models_meta();
                    for name in self.models.keys() {
                        if let Some(composition) = compositions.get_mut(name) {
                            composition.setup_done = false;
                        }
                    }
                }
                self.field_depends.clear();
                self.field_depends_context.clear();
            }
            Some(model_names) => {
                // only mark impacted models for setup and invalidate related fields
                let model_names_to_setup = {
                    let names = model_names.to_vec();
                    crate::model_classes::descendants_of(self, &names, &["_inherit", "_inherits"])?
                };
                for fields in self.many2many_relations.values_mut() {
                    fields.retain(|pair| !model_names_to_setup.contains(&pair.0));
                }

                {
                    let mut compositions = self.models_meta();
                    for model_name in &model_names_to_setup {
                        if let Some(composition) = compositions.get_mut(model_name) {
                            composition.setup_done = false;
                        }
                    }
                }

                // recursively mark fields to re-setup (registry.py:528-571);
                // the port has no `_base_fields__` on fields (the merged
                // fields are rebuilt at setup), so the partial restore of
                // Python reduces to marking the impacted models for a full
                // re-setup
                let mut todo: Vec<FieldKey> = Vec::new();
                for (model_name, model) in self.models.iter() {
                    let (custom, setup_done) = {
                        let compositions = self.models_meta();
                        match compositions.get(model_name) {
                            Some(composition) => (composition.custom, composition.setup_done),
                            None => continue,
                        }
                    };
                    if custom {
                        // custom models are going to be reloaded and set up below
                        self.models_meta().get_mut(model_name).expect("checked above").setup_done = false;
                        continue;
                    }
                    if setup_done {
                        models_field_depends_done.insert(model_name.clone());
                        continue;
                    }
                    if model.is_abstract() {
                        continue;
                    }
                    for field in model.fields.values() {
                        todo.push(field_key(model_name, &field.name));
                    }
                }
                let mut done: HashSet<FieldKey> = HashSet::new();
                while let Some(key) = todo.pop() {
                    if done.contains(&key) {
                        continue;
                    }
                    let model_name = &key.0;
                    if self
                        .models_meta()
                        .get(model_name)
                        .map(|composition| composition.setup_done)
                        .unwrap_or(false)
                    {
                        // a set-up model whose field must be re-set up: the
                        // port marks it for a full re-setup (Python restores
                        // the merged field in place)
                        if let Some(composition) = self.models_meta().get_mut(model_name) {
                            composition.setup_done = false;
                        }
                        models_field_depends_done.shift_remove(model_name);
                    }
                    // partial invalidation of field_depends[_context]
                    self.field_depends.shift_remove(&key);
                    self.field_depends_context.shift_remove(&key);
                    done.insert(key.clone());
                    if let Some(dependents) = self.field_setup_dependents.shift_remove(&key) {
                        todo.extend(dependents);
                    }
                }
            }
        }

        self.many2one_company_dependents.clear();

        self.setup_model_classes(cr, env.as_ref()).await?;

        // determine field_depends and field_depends_context
        for (model_name, model) in self.models.iter() {
            if model.is_abstract() {
                continue;
            }
            if models_field_depends_done.contains(model_name) {
                continue;
            }
            for field in model.fields.values() {
                let (depends, depends_context) = field.get_depends(model, self)?;
                self.field_depends.insert(field_key(model_name, &field.name), depends);
                self.field_depends_context
                    .insert(field_key(model_name, &field.name), depends_context);
            }
        }

        // clean the lazy_property again in case they are cached by another
        // ongoing registry readonly request
        self.reset_cached_properties();

        // Reinstall registry hooks. Because of the condition, this only
        // happens on a fully loaded registry, and not on a registry being
        // loaded.
        if self.ready {
            if let Some(env) = &env {
                for name in env.model_names() {
                    if let Ok(model) = env.try_model(name) {
                        let _ = model.call("_register_hook", &[], &Object::new()).await;
                    }
                }
                env.cr().flush().await?;
                if let Some(transaction) = &transaction {
                    transaction.clear()?;
                }
            }
            self.check_null_constraints(cr).await?;
        }
        Ok(())
    }

    /// `setup_model_classes(env)` (model_classes.py:321): prepare and run the
    /// setup of every model of the registry.
    pub async fn setup_model_classes(&mut self, cr: &Cursor, env: Option<&Environment>) -> OdooResult<()> {
        // we must setup ir.model before adding manual fields because
        // _add_manual_models may depend on behavior that is implemented
        // through overrides (model_classes.py:324-327)
        self._prepare_setup("ir.model")?;

        // add manual models
        if !self.init_modules.is_empty() {
            self.add_manual_models(cr, env).await?;
        }

        // prepare the setup on all models
        let model_names: Vec<String> = self.models.keys().cloned().collect();
        for name in &model_names {
            self._prepare_setup(name)?;
        }

        // do the actual setup
        for name in &model_names {
            self._setup_model(cr, env, name).await?;
        }

        for name in &model_names {
            self._setup_fields_model(cr, name).await?;
        }

        // the `_fields_update_order__` map of Python (field update order) is
        // handled by `Records::update_cache` in the port; the setup still
        // calls the post-setup hook of every model
        for name in &model_names {
            if let Some(env) = env {
                if env.contains_model(name) {
                    let model = env.try_model(name)?;
                    model.call("_post_model_setup__", &[], &Object::new()).await?;
                }
            }
        }
        Ok(())
    }

    /// `_prepare_setup(model_cls)` (model_classes.py:353): prepare the setup
    /// of the model. Python resets the memoized attributes and the decorator
    /// method maps; the port recomputes them on every composition change and
    /// resolves the dynamic attributes on access, so preparing the setup only
    /// checks the flag.
    pub fn _prepare_setup(&self, name: &str) -> OdooResult<()> {
        let compositions = self.models_meta();
        if let Some(composition) = compositions.get(name) {
            if composition.setup_done {
                return Ok(());
            }
        }
        Ok(())
    }

    /// `_setup(model_cls, env)` (model_classes.py:373): determine all the
    /// fields of the model.
    pub async fn _setup_model(&mut self, cr: &Cursor, env: Option<&Environment>, name: &str) -> OdooResult<()> {
        {
            let compositions = self.models_meta();
            if compositions.get(name).map(|composition| composition.setup_done).unwrap_or(false) {
                return Ok(());
            }
        }

        // 1. determine the proper fields of the model: the fields defined on
        // the class and magic fields, not the inherited or custom ones. The
        // definitions are collected with the translated/company-dependent
        // patches of the database, merged parameter by parameter, and added
        // to the class (Python: `Field(_base_fields__=...)` + `add_field`).
        //
        // The class is rebuilt as an owned value and stored back: Python
        // mutates the class in place; the port's `add_field` reads the
        // registry (the `_inherits` models), so the class is not borrowed
        // from the registry while it is filled.
        let definitions = self.collect_field_definitions(cr, name).await?;
        {
            let mut model_cls = self
                .get(name)
                .ok_or_else(|| OdooError::internal(format!("Model {name:?} not found in registry")))?
                .as_ref()
                .clone();
            model_cls.fields.clear();
            for (field_name, defs) in definitions {
                let field = merge_field_defs(&defs);
                let shareable = defs.len() == 1;
                add_field(self, &mut model_cls, &field_name, field, shareable)?;
            }
            self.set_model(name, Arc::new(model_cls));
        }

        // 2. add manual fields
        if !self.init_modules.is_empty() {
            self._add_manual_fields(env, name).await?;
        }

        // 3. make sure that parent models determine their own fields, then
        // add inherited fields to the model class
        let class = self
            .get(name)
            .ok_or_else(|| OdooError::internal(format!("Model {name:?} not found in registry")))?
            .clone();
        _check_inherits(&class)?;
        let parent_names: Vec<String> = class.inherits.keys().cloned().collect();
        for parent_name in parent_names {
            Box::pin(self._setup_model(cr, env, &parent_name)).await?;
        }
        {
            let mut model_cls = self
                .get(name)
                .ok_or_else(|| OdooError::internal(format!("Model {name:?} not found in registry")))?
                .as_ref()
                .clone();
            _add_inherited_fields(self, &mut model_cls)?;
            self.set_model(name, Arc::new(model_cls));
        }

        // 4. initialize more field metadata (`field.prepare_setup()`: the
        // fields of the port are plain values, nothing to reset)
        self.models_meta().get_mut(name).expect("model registered").setup_done = true;

        // 5-7. determine and validate rec_name, then the table objects
        {
            let mut model_cls = self
                .get(name)
                .ok_or_else(|| OdooError::internal(format!("Model {name:?} not found in registry")))?
                .as_ref()
                .clone();
            if let Some(rec_name) = model_cls.meta.rec_name.clone() {
                if !model_cls.fields.contains_key(&rec_name) {
                    return Err(OdooError::internal(format!(
                        "Invalid _rec_name={rec_name:?} for model {name:?}"
                    )));
                }
            } else if model_cls.fields.contains_key("name") {
                model_cls.meta.rec_name = Some("name".to_string());
            } else {
                let custom = self.models_meta().get(name).map(|composition| composition.custom).unwrap_or(false);
                if custom && model_cls.fields.contains_key("x_name") {
                    model_cls.meta.rec_name = Some("x_name".to_string());
                }
            }

            // 6. determine and validate active_name: the port resolves it on
            // access (`ModelClass::active_name`), Python's explicit
            // `_active_name` has no equivalent (see model_class.rs)

            // 7. determine table objects
            let composition_defs = self
                .models_meta()
                .get(name)
                .map(|composition| composition.defs.clone())
                .unwrap_or_default();
            let table_objects = collect_table_objects(&composition_defs, &model_cls);
            self.set_model(name, Arc::new(model_cls));
            self.models_meta().get_mut(name).expect("model registered").table_objects = table_objects;
        }
        Ok(())
    }

    /// `_setup_fields(model_cls, env)` (model_classes.py:543): setup the
    /// fields, except for recomputation triggers.
    ///
    /// The port's `FieldDef::setup_attrs` (run by `add_field`) is the
    /// equivalent of Python's `field.setup(model)`: the related-field
    /// derivations it covers are the ones the composition needs (the deeper
    /// `_setup_related` copying belongs to the field machinery, see the
    /// status file).
    pub async fn _setup_fields_model(&mut self, _cr: &Cursor, name: &str) -> OdooResult<()> {
        let model = self
            .get(name)
            .ok_or_else(|| OdooError::internal(format!("Model {name:?} not found in registry")))?
            .clone();
        // Python wraps `field.setup(model)` in try/except and drops the
        // broken manual fields; the port's `setup_attrs` (run by
        // `add_field`) is infallible, so `bad_fields` stays empty unless a
        // future setup step reports one
        let bad_fields: Vec<String> = Vec::new();
        for field in model.fields.values() {
            if field.ty == FieldType::Many2one && field.company_dependent {
                let comodel = field.comodel().unwrap_or_default().to_string();
                self.many2one_company_dependents
                    .entry(comodel)
                    .or_default()
                    .push(field_key(name, &field.name));
            }
        }

        for field_name in bad_fields {
            let mut model_cls = self
                .get(name)
                .ok_or_else(|| OdooError::internal(format!("Model {name:?} not found in registry")))?
                .as_ref()
                .clone();
            crate::model_classes::pop_field(self, &mut model_cls, &field_name);
            self.set_model(name, Arc::new(model_cls));
        }
        Ok(())
    }

    /// The field definitions of the model, per field name, least derived
    /// first (`_setup` step 1, model_classes.py:394-447): the magic fields of
    /// `BaseModel`, then the fields of each definition, patched with the
    /// translated/company-dependent overrides found in the database.
    pub async fn collect_field_definitions(
        &self,
        cr: &Cursor,
        name: &str,
    ) -> OdooResult<IndexMap<String, Vec<FieldDef>>> {
        let defs: Vec<Arc<dyn ModelDef>> = {
            let compositions = self.models_meta();
            compositions
                .get(name)
                .map(|composition| composition.defs.clone())
                .unwrap_or_default()
        };
        let mut definitions = crate::model_classes::collect_definitions(name, &defs);

        // the translated/company-dependent overrides found in the database
        // (model_classes.py:402-434)
        for (field_name, defs) in definitions.iter_mut() {
            let key = format!("{name}.{field_name}");
            let database_translated = self.database_translated_fields().contains_key(&key);
            if database_translated {
                // the field is currently translated in the database; ensure
                // the field is translated to avoid converting its column to
                // varchar and losing data
                let translated = defs.iter().rev().any(|field| match &field.args {
                    crate::fields::FieldArgs::Char { translate, .. } => translate.is_some(),
                    crate::fields::FieldArgs::Text { translate } => translate.is_some(),
                    crate::fields::FieldArgs::Html { translate, .. } => translate.is_some(),
                    _ => false,
                });
                if !translated {
                    // patch the field definition by adding an override
                    // (the port stores the translate function name; the
                    // callable form is rebuilt by the string fields)
                    log::debug!("Patching {name}.{field_name} with translate=True");
                    let mut override_field = defs.last().expect("non-empty").clone();
                    set_field_translate(&mut override_field, TranslateSpec::Bool(true));
                    defs.push(override_field);
                }
            }
            let database_company_dependent = self.database_company_dependent_fields().contains(&key);
            if database_company_dependent {
                let company_dependent = defs.iter().rev().any(|field| field.company_dependent);
                if !company_dependent {
                    // validate column type again in case the column type is
                    // changed by upgrade script
                    cr.execute(
                        "SELECT data_type FROM information_schema.columns WHERE table_name = %s AND column_name = %s AND table_schema = current_schema",
                        &[Value::from(model_table(self, name)?), Value::from(field_name.as_str())],
                    )
                    .await?;
                    let rows = cr.fetchall().await?;
                    if rows.first().and_then(|row| row.first()).and_then(Value::as_str) == Some("jsonb") {
                        // patch the field definition by adding an override
                        log::debug!("Patching {name}.{field_name} with company_dependent=True");
                        let mut override_field = defs.last().expect("non-empty").clone();
                        override_field.company_dependent = true;
                        defs.push(override_field);
                    }
                }
            }
        }
        Ok(definitions)
    }

    /// `_add_manual_models(env)` (model_classes.py:567): add extra models to
    /// the registry.
    pub async fn add_manual_models(&mut self, cr: &Cursor, env: Option<&Environment>) -> OdooResult<()> {
        // clean up registry first
        let mut removed_fields: Vec<FieldKey> = Vec::new();
        let custom_models: Vec<String> = {
            let compositions = self.models_meta();
            compositions
                .iter()
                .filter(|(_, composition)| composition.custom)
                .map(|(name, _)| name.clone())
                .collect()
        };
        for name in custom_models {
            if let Some(class) = self.get(&name) {
                for field_name in class.fields.keys() {
                    removed_fields.push(field_key(&name, field_name));
                }
            }
            self.remove_model(&name).ok();
            self.models_meta().shift_remove(&name);
            // the custom model can inherit from mixins: remove its name from
            // the parents' _inherit_children
            let mut compositions = self.models_meta();
            for (_, composition) in compositions.iter_mut() {
                composition.inherit_children.shift_remove(&name);
            }
        }
        if !removed_fields.is_empty() {
            self.discard_fields(&removed_fields);
        }

        // we cannot use self._fields to determine translated fields, as it
        // has not been set up yet
        cr.execute("SELECT *, name->>'en_US' AS name FROM ir_model WHERE state = 'manual'", &[])
            .await?;
        for model_data in cr.dictfetchall().await? {
            // Python builds a `CustomDefinitionModel` from
            // `env['ir.model']._instanciate_attrs(model_data)`; the attrs
            // builder belongs to the ir.model unit
            let _ = env;
            let model_name = model_data.get("model").and_then(Value::as_str).unwrap_or_default().to_string();
            let _ = &model_name;
            todo!("TODO(port): model_classes.py:586 uses ir.model._instanciate_attrs (unit base-ir-model)")
        }
        Ok(())
    }

    /// `_add_manual_fields(model_cls, env)` (model_classes.py:612): add
    /// extra fields on the model.
    pub async fn _add_manual_fields(&mut self, _env: Option<&Environment>, name: &str) -> OdooResult<()> {
        let _ = name;
        todo!("TODO(port): model_classes.py:614 uses ir.model.fields._get_manual_field_data (unit base-ir-model-fields)")
    }
}

/// Set the `translate` parameter of a field definition (the port keeps it in
/// the type-specific args of the string fields).
fn set_field_translate(field: &mut FieldDef, translate: TranslateSpec) {
    match &mut field.args {
        crate::fields::FieldArgs::Char { translate: slot, .. }
        | crate::fields::FieldArgs::Text { translate: slot }
        | crate::fields::FieldArgs::Html { translate: slot, .. } => *slot = Some(translate),
        _ => log::warn!(
            "field {}: translate is not a parameter of type {}",
            field.name,
            field.ty.python_name()
        ),
    }
}

/// The `_table` of a model (`name.replace('.', '_')` unless declared).
fn model_table(registry: &Registry, name: &str) -> OdooResult<String> {
    let class = registry
        .get(name)
        .ok_or_else(|| OdooError::internal(format!("Model {name:?} not found in registry")))?;
    Ok(class.table())
}

/// `field.relational` (fields.py:244).
fn field_relational(registry: &Registry, key: &FieldKey) -> OdooResult<bool> {
    let class = registry
        .get_model(&key.0)
        .map_err(|_| OdooError::internal(format!("Model {:?} not found in registry", key.0)))?;
    let field = class.get_field(&key.1)?;
    Ok(field.ty.is_relational())
}

/// `resolve_depends(registry)` (fields.py:927): return the dependencies of
/// ``field`` as a collection of field chains.
///
/// The port keys the fields by `(model, name)`; the two in-place mutations of
/// Python (`self.recursive = True`, `self.precompute = False` on the shared
/// field object) become warnings here — the fields are values shared by
/// every registry.
pub fn resolve_depends(model_name: &str, field: &FieldDef, registry: &Arc<Registry>) -> OdooResult<Vec<Vec<FieldKey>>> {
    // Python names the model of the field `Model0`
    let model0_is_transient = registry.get_model(model_name)?.is_transient();
    let self_key = field_key(model_name, &field.name);
    let mut result = Vec::new();

    let depends = registry.field_depends.get(&self_key).cloned().unwrap_or_default();
    for dotnames in depends {
        let mut field_seq: Vec<FieldKey> = Vec::new();
        let mut model_name = model_name.to_string();
        let mut check_precompute = field.precompute == Some(true);

        for (index, fname) in dotnames.split('.').enumerate() {
            if model_name.is_empty() {
                return Err(OdooError::internal(format!(
                    "Field {fname} in {}'s dependencies is not reachable.",
                    field.display_name(),
                )));
            }
            let model = registry.get_model(&model_name)?;
            if model0_is_transient && !model.is_transient() {
                // modifying fields on regular models should not trigger
                // recomputations of fields on transient models
                break;
            }
            let Some(dep_field) = model.field(fname) else {
                return Err(OdooError::internal(format!(
                    "Wrong @depends on '{compute}' (compute method of field {model_name}.{self_name}). \
                     Dependency field '{fname}' not found in model {model_name}.",
                    compute = field.compute.as_ref().and_then(|compute| compute.as_name()).unwrap_or(""),
                    self_name = field.name,
                )));
            };
            let dep_key = field_key(&model_name, fname);
            if dep_key == self_key && index > 0 && field.recursive != Some(true) {
                log::warn!("Field {} should be declared with recursive=True", field.display_name());
            }
            // precomputed fields can depend on non-precomputed ones, as long
            // as they are reachable through at least one many2one field
            if check_precompute && dep_field.store == Some(true) && dep_field.compute.is_some() && dep_field.precompute != Some(true)
            {
                log::warn!(
                    "Field {} cannot be precomputed as it depends on non-precomputed field {}",
                    field.display_name(),
                    dep_field.display_name(),
                );
            }
            if let Some(last) = field_seq.last() {
                let last_searchable = registry
                    .get_model(&last.0)
                    .and_then(|class| class.get_field(&last.1).cloned())
                    .map(|last| last.store == Some(true) || last.search.is_some())
                    .unwrap_or(false);
                if !last_searchable {
                    log::warn!(
                        "Field {last:?} in dependency of {} should be searchable. \
                         This is necessary to determine which records to recompute when {} is modified. \
                         You should either make the field searchable, or simplify the field dependency.",
                        field.display_name(),
                        dep_field.display_name(),
                    );
                }
            }
            field_seq.push(dep_key.clone());

            // do not make self trigger itself: for instance, a one2many
            // field line_ids with domain [('foo', ...)] will have
            // 'line_ids.foo' as a dependency
            if !(dep_key == self_key && index == 0) {
                result.push(field_seq.clone());
            }

            if dep_field.ty == FieldType::One2many {
                for inv_field in registry.field_inverses()?.get(&dep_key) {
                    let mut chain = field_seq.clone();
                    chain.push(inv_field.clone());
                    result.push(chain);
                }
            }

            if check_precompute && dep_field.ty == FieldType::Many2one {
                check_precompute = false;
            }

            model_name = dep_field.comodel().unwrap_or_default().to_string();
            if dep_field.ty.is_relational() && model_name.is_empty() {
                // a relational field without comodel cannot be traversed
                model_name.clear();
            } else if !dep_field.ty.is_relational() {
                model_name.clear();
            }
        }
    }
    Ok(result)
}

crate::method! {
    /// The registered `_post_model_setup__` (models.py:525): a no-op hook the
    /// setup calls on every model, so that overriding models may extend it.
    /// The orm-records unit left it to this unit (see
    /// porting/status/orm-records.md).
    pub async fn _post_model_setup__(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

/// The composition seeds of this unit: the base no-op hook above, appended to
/// the method chains the registry builds (see `compose_methods` of
/// `model_classes.rs`).
pub fn base_methods() -> Vec<Method> {
    vec![Method::new("_post_model_setup__", _post_model_setup__).model()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::ModelDef;
    use crate::method::{MethodCtx, MethodFn};
    use crate::model_class::ModelMeta;
    use crate::records::Records;

    /// A `method!`-shaped no-op for the fixtures.
    fn dummy<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx) -> crate::method::BoxedMethod<'a> {
        Box::pin(async { Ok(Ret::None) })
    }
    const DUMMY: MethodFn = dummy;

    /// `a` with `size` computed from `name`, and the o2m to `b`; `b` has the
    /// inverse many2one and a stored computed field depending on
    /// `a_id.size`.
    struct A;
    impl ModelDef for A {
        fn module(&self) -> &'static str {
            "test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("a").description("A")
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![
                FieldDef::char("name"),
                FieldDef::integer("size").compute("_compute_size").store(true).depends(&["name"]),
                FieldDef::integer("double").compute("_compute_double").store(true).depends(&["size"]),
                FieldDef::one2many("b_ids", "b", "a_id"),
            ]
        }
        fn methods(&self) -> Vec<Method> {
            vec![
                Method::new("_compute_size", DUMMY).depends(&["name"]),
                Method::new("_compute_double", DUMMY).depends(&["size"]),
            ]
        }
    }

    struct B;
    impl ModelDef for B {
        fn module(&self) -> &'static str {
            "test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("b").description("B")
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![
                FieldDef::char("label"),
                FieldDef::many2one("a_id", "a"),
                FieldDef::integer("total").compute("_compute_total").store(true).depends(&["a_id.size"]),
            ]
        }
        fn methods(&self) -> Vec<Method> {
            vec![Method::new("_compute_total", DUMMY).depends(&["a_id.size"])]
        }
    }

    /// The `base` model, registered first (every model but `base` implicitly
    /// inherits from it; the model is abstract, like `base.models.Base`).
    struct BaseDef;
    impl ModelDef for BaseDef {
        fn module(&self) -> &'static str {
            "base"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("base").description("Base").abstract_()
        }
    }

    /// The registry of the fixtures, with the dependencies computed like the
    /// setup does.
    fn registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());
        crate::model_classes::add_to_registry(&mut registry, Arc::new(BaseDef)).unwrap();
        crate::model_classes::add_to_registry(&mut registry, Arc::new(A)).unwrap();
        crate::model_classes::add_to_registry(&mut registry, Arc::new(B)).unwrap();
        // field_depends, as `_setup_models` computes them
        for (name, model) in registry.models.clone() {
            for field in model.fields.values() {
                let (depends, depends_context) = field.get_depends(&model, &registry).unwrap();
                registry
                    .field_depends
                    .insert(field_key(&name, &field.name), depends);
                registry
                    .field_depends_context
                    .insert(field_key(&name, &field.name), depends_context);
            }
        }
        let registry = Arc::new(registry);
        // the setup, without a database: the field maps and the trigger trees
        registry.field_inverses().unwrap();
        registry
    }

    #[test]
    fn test_field_computed_groups_by_method() {
        let registry = registry();
        let computed = registry.field_computed().unwrap();
        // `size` and `double` are computed by distinct methods
        let size = field_key("a", "size");
        let double = field_key("a", "double");
        assert_eq!(computed.get(&size), Some(&vec![size.clone()]));
        assert_eq!(computed.get(&double), Some(&vec![double.clone()]));
    }

    #[test]
    fn test_field_inverses_one2many_many2one() {
        let registry = registry();
        let inverses = registry.field_inverses().unwrap();
        let a_id = field_key("b", "a_id");
        let b_ids = field_key("a", "b_ids");
        assert_eq!(inverses.get(&b_ids), &[a_id.clone()]);
        assert_eq!(inverses.get(&a_id), &[b_ids.clone()]);
    }

    #[test]
    fn test_field_triggers_transitive_closure() {
        let registry = registry();
        let triggers = registry.field_triggers().unwrap();
        // `name` triggers `a.size` directly (path []); `b.total` depends on
        // `a_id.size`, so `size` triggers it through the path `[a_id]`
        let name = field_key("a", "name");
        let size = field_key("a", "size");
        let total = field_key("b", "total");
        let a_id = field_key("b", "a_id");
        let name_paths = triggers.get(&name).expect("name is a dependency");
        assert!(name_paths.get(&vec![]).map(|targets| targets.contains(&size)).unwrap_or(false), "{name_paths:?}");
        let size_paths = triggers.get(&size).expect("size is a dependency");
        assert!(
            size_paths
                .get(&vec![a_id.clone()])
                .map(|targets| targets.contains(&total))
                .unwrap_or(false),
            "{size_paths:?}"
        );
    }

    #[test]
    fn test_get_field_trigger_tree() {
        let registry = registry();
        let name = field_key("a", "name");
        let tree = registry.get_field_trigger_tree(&name).unwrap();
        // the root has the direct dependents of `name`; the edge for the
        // `a_id.size` dependency is keyed by the many2one to inverse
        let total = field_key("b", "total");
        let size = field_key("a", "size");
        assert!(tree.root.contains(&size), "{tree:?}");
        let a_id = field_key("b", "a_id");
        let subtree = tree.items().find(|(label, _)| **label == a_id).map(|(_, subtree)| subtree);
        let subtree = subtree.expect("no subtree under a_id");
        assert!(subtree.root.contains(&total), "{tree:?}");
        // cached: the same Arc comes back
        let tree2 = registry.get_field_trigger_tree(&name).unwrap();
        assert!(Arc::ptr_eq(&tree, &tree2));
    }

    #[test]
    fn test_get_trigger_tree_merges_and_selects() {
        let registry = registry();
        let class_a = registry.get_model("a").unwrap();
        let fields = vec![
            class_a.get_field("name").unwrap().clone(),
            class_a.get_field("size").unwrap().clone(),
        ];
        // select keeps the stored computed fields
        let tree = registry
            .get_trigger_tree(&fields, |field: &FieldDef| field.store == Some(true))
            .unwrap();
        // the root has the stored fields selected among the dependents of
        // `name` and `size`; `total` stays under the `[a_id]` edge
        let total = field_key("b", "total");
        let double = field_key("a", "double");
        assert!(tree.root.contains(&double), "{tree:?}");
        let a_id = field_key("b", "a_id");
        let subtree = tree.items().find(|(label, _)| **label == a_id).map(|(_, subtree)| subtree);
        let subtree = subtree.expect("no subtree under a_id");
        assert!(subtree.root.contains(&total), "{tree:?}");
    }

    #[test]
    fn test_get_dependent_fields_and_modifying_relations() {
        let registry = registry();
        let name = field_key("a", "name");
        let dependents = registry.get_dependent_fields(&name).unwrap();
        assert!(dependents.contains(&field_key("a", "size")));
        assert!(dependents.contains(&field_key("b", "total")));
        // `name` is not relational and none of its dependents is: modifying
        // it does not change other records
        assert!(!registry.is_modifying_relation(&name).unwrap());
        // the many2one is relational itself
        assert!(registry.is_modifying_relation(&field_key("b", "a_id")).unwrap());
        // a field nothing depends on
        let label = field_key("b", "label");
        assert!(!registry.is_modifying_relation(&label).unwrap());
    }

    #[test]
    fn test_reset_cached_properties() {
        let registry = registry();
        let name = field_key("a", "name");
        let tree = registry.get_field_trigger_tree(&name).unwrap();
        registry.reset_cached_properties();
        // the trees are dropped and recomputed (a fresh Arc)
        let tree2 = registry.get_field_trigger_tree(&name).unwrap();
        assert!(!Arc::ptr_eq(&tree, &tree2));
    }

    #[test]
    fn test_resolve_depends_chains() {
        let registry = registry();
        let class = registry.get_model("b").unwrap();
        let total = class.get_field("total").unwrap();
        let chains = resolve_depends("b", total, &registry).unwrap();
        // `a_id.size` resolves to the prefix chain [a_id] (a dependency on
        // the many2one itself) and the full chain [a_id, size], like the
        // Python `yield tuple(field_seq)` at every step
        let a_id = field_key("b", "a_id");
        let size = field_key("a", "size");
        assert_eq!(chains, vec![vec![a_id.clone()], vec![a_id, size]]);
    }

    /// `load_module` refuses a ready registry and registers the definitions.
    #[test]
    fn test_load_module() {
        let mut registry = Registry::init("test_db", Vec::new());
        // the `base` module loads first (every model implicitly inherits it)
        registry.load_module("base", &[Arc::new(BaseDef) as Arc<dyn ModelDef>]).unwrap();
        let names = registry.load_module("test", &[Arc::new(A) as Arc<dyn ModelDef>]).unwrap();
        assert_eq!(names, vec!["a".to_string()]);
        assert!(registry.contains("a"));
        registry.ready = true;
        let err = registry.load_module("test", &[]).unwrap_err();
        assert!(err.to_string().contains("Cannot load() when registry is ready"), "{err}");
    }

    /// The method composition: the definitions' methods are the most derived,
    /// the base methods close the chains, and `_post_model_setup__` exists.
    #[test]
    fn test_method_composition() {
        let mut registry = Registry::init("test_db", Vec::new());
        crate::model_classes::add_to_registry(&mut registry, Arc::new(BaseDef)).unwrap();
        crate::model_classes::add_to_registry(&mut registry, Arc::new(A)).unwrap();
        let class = registry.get("a").unwrap().clone();
        // `_compute_size` chain: the definition's implementation, then none
        let chain = class.method_chain("_compute_size").expect("registered");
        assert_eq!(chain.len(), 1);
        // the base methods are seeded (`create` was declared by the fixture
        // in model_classes' tests only; here `modified` comes from the base)
        assert!(class.method_chain("modified").is_some());
        // the decorator maps: `total` is computed by a method depending on
        // `a_ids.size`; `A` has no onchange/constrains methods
        assert!(class.onchange_methods.is_empty());
        assert!(class.constraint_methods.is_empty());
    }

    /// The ids the fixtures browse with (kept for the future DB-less record
    /// checks).
    #[allow(dead_code)]
    fn db_id(i: i64) -> crate::identifiers::Id {
        crate::identifiers::Id::Db(i)
    }

    /// The incremental setup flags: `descendants` marks the impacted models.
    #[test]
    fn test_setup_flags_propagation() {
        let mut registry = Registry::init("test_db", Vec::new());
        crate::model_classes::add_to_registry(&mut registry, Arc::new(BaseDef)).unwrap();
        crate::model_classes::add_to_registry(&mut registry, Arc::new(A)).unwrap();
        crate::model_classes::add_to_registry(&mut registry, Arc::new(B)).unwrap();
        for name in ["a", "b"] {
            registry.models_meta().get_mut(name).unwrap().setup_done = true;
        }
        // re-registering an extension of `a` flags `a` for setup again
        struct ExtA;
        impl ModelDef for ExtA {
            fn module(&self) -> &'static str {
                "ext"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::extending(&["a"])
            }
        }
        crate::model_classes::add_to_registry(&mut registry, Arc::new(ExtA)).unwrap();
        assert!(!registry.models_meta()["a"].setup_done);
        // `b` is not a descendant by _inherit of `a` (b extends nothing)
        let descendants = crate::model_classes::descendants_of(&registry, &["a".to_string()], &["_inherit"]).unwrap();
        assert_eq!(descendants, vec!["a".to_string()]);
    }
}
