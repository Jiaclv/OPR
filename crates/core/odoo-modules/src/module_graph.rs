//! Port of `odoo/modules/module_graph.py` (unit: modules-graph): the modules
//! dependency graph.
//!
//! Deviations from the Python source (also in the unit status file):
//! - `ModuleNode.depends` is an `OrderedSet<String>` of dependency *names*;
//!   the Python set holds the sibling `ModuleNode` objects, which the graph
//!   owns — every node method therefore takes the graph as an explicit
//!   `graph` argument where the Python node used its `module_graph`
//!   back-reference.
//! - the `functools.cached_property` values (`order_name`, `depth`, `phase`,
//!   `_imported_modules`) are explicit cache fields; Python's
//!   `reset_cached_properties` becomes [`ModuleNode::reset_cached_properties`],
//!   called by [`ModuleGraph::extend`].
//! - a dependency loop makes `depth`/`phase` fail with the message of
//!   Python's `RecursionError`; `_update_depth` matches on it exactly like
//!   the Python `except RecursionError` (re-entry detection instead of a
//!   1000-frame recursion limit, so only true loops are caught).

use std::cell::RefCell;

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo::sql_db;
use odoo_tools::misc::OrderedSet;
use odoo_tools::sql::column_exists;

use crate::module::{manifest_for_addon, AddonManifest};

/// The loading modes of the graph (`Literal['load', 'update']`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphMode {
    /// for simply loading modules without updating them
    Load,
    /// for loading and updating modules
    Update,
}

impl GraphMode {
    pub fn as_str(self) -> &'static str {
        match self {
            GraphMode::Load => "load",
            GraphMode::Update => "update",
        }
    }
}

/// `STATES = Literal['uninstallable', 'uninstalled', 'installed',
/// 'to upgrade', 'to remove', 'to install']`: the values of the
/// `ir_module_module.state` column a node may hold.
pub type States = String;

/// The message of Python's `RecursionError`, which `depth` / `phase` fail
/// with when a module is in a dependency loop (`_update_depth` matches on it,
/// like the Python `except RecursionError`).
const RECURSION_ERROR: &str = "maximum recursion depth exceeded";

fn recursion_error() -> OdooError {
    OdooError::internal(RECURSION_ERROR.to_string())
}

/// `except RecursionError`
fn is_recursion_error(e: &OdooError) -> bool {
    matches!(e, OdooError::Internal(message) if message == RECURSION_ERROR)
}

/// A dependency name that is not in the graph: impossible for a live node
/// (`_remove` prunes the dependents, `_update_depends` drops the modules with
/// missing dependencies). The Python node holds sibling objects, so it cannot
/// even express this lookup.
fn dependency_not_in_graph(name: &str) -> OdooError {
    OdooError::internal(format!("dependency {name:?} of a module node is not in the module graph"))
}

/// The state of a cached property (Python: `functools.cached_property` on the
/// instance): not computed, being computed (a re-entry is a dependency loop)
/// or computed.
#[derive(Clone, Copy, Debug)]
enum Cached<T> {
    NotComputed,
    InProgress,
    Done(T),
}

// THE LOADING ORDER
//
// Dependency Graph:
//      +---------+
//      |  base   |
//      +---------+
//        ^
//        |
//        |
//      +---------+
//      | module1 | <-----+
//      +---------+       |
//        ^               |
//        |               |
//        |               |
//      +---------+     +---------+
//   +> | module2 |     | module3 |
//   |  +---------+     +---------+
//   |    ^               ^     ^
//   |    |               |     |
//   |    |               |     |
//   |  +---------+       |     |  +---------+
//   |  | module4 | ------+     +- | module5 |
//   |  +---------+                +---------+
//   |    ^
//   |    |
//   |    |
//   |  +---------+
//   +- | module6 |
//      +---------+
//
//
// We always load module base in the zeroth phase, because
// 1. base should always be the single drain of the dependency graph
// 2. we need to use models in the base to upgrade other modules
//
// If the ModuleGraph is in the 'load' mode
// all non-base modules are loaded in the same phase
// the loading order of modules in the same phase are sorted by the (depth, order_name)
// where depth is the longest distance from the module to the base module along the dependency graph.
// For example: the depth of module6 is 4 (path: module6 -> module4 -> module2 -> module1 -> base)
// As a result, the loading order is
// phase 0: base
// phase 1: module1 -> module2 -> module3 -> module4 -> module5 -> module6
//
// If the ModuleGraph is in the 'update' mode
// For example,
// 'installed' : base, module1, module2, module3
// 'to upgrade': module4, module6
// 'to install': module5
// the updating order is
// phase 0: base
// phase 1: module1 -> module2 -> module3 -> module4 -> module6
// phase 2: module5
//
// In summary:
// phase 0: base
// phase odd: (modules: 1. don't need init; 2. all depends modules have been loaded or going to be loaded in this phase)
// phase even: (modules: 1. need init; 2. all depends modules have been loaded or going to be loaded in this phase)
//
//
// Test modules
// For a module starting with 'test_', we want it to be loaded right after its last loaded dependency in the 'load' mode,
// let's call that module 'xxx'.
// Therefore, the depth will be 'xxx.depth' and the name will be prefixed by 'xxx ' as its order_name.
//
//
// Corner case
// Sometimes the dependency may be changed for sake of upgrade
// For example
//      BEFORE UPGRADE                                       UPGRADING
//
//      +---------+                                          +---------+
//      |  base   |                                          |  base   |
//      +---------+                                          +---------+
//        ^   installed                                        ^    to upgrade
//        |                                                    |
//        |                                                    |
//      +---------+                                          +---------+
//      | module1 |                                          | module1 | <-----+
//      +---------+                                          +---------+       |
//        ^   installed                                        ^    to upgrade |
//        |                         ==>                        |               |
//        |                                                    |               |
//      +---------+                                          +---------+     +---------+
//      | module2 |                                          | module2 |     | module3 |
//      +---------+                                          +---------+     +---------+
//        ^   installed                                        ^    to upgrade ^    to install
//        |                                                    |               |
//        |                                                    |               |
//      +---------+                                          +---------+       |
//      | module4 |                                          | module4 | ------+
//      +---------+                                          +---------+
//            installed                                             to upgrade
//
// Because of the new dependency module4 -> module3
// The module3 will be marked 'to install' while upgrading, and module4 should be loaded after module3
// As a result, the updating order is
// phase 0: base
// phase 1: module1 -> module2
// phase 2: module3
// phase 3: module4

/// Loading and upgrade info for an Odoo module.
#[derive(Debug)]
pub struct ModuleNode {
    /// manifest data
    pub name: String,
    /// Python: `self.manifest`, the module's `Manifest`, or an empty dict
    /// when there is none — `None` here. (`ModuleNode.__init__` calls
    /// `manifest.raw_value('')` to parse the manifest now; the port
    /// normalizes it while reading the file.)
    pub manifest: Option<AddonManifest>,

    // ir_module_module data                     (column_name)
    /// `id`
    pub id: i64,
    /// `state`
    pub state: States,
    /// `demo`
    pub demo: bool,
    /// `latest_version` (attention: Incorrect field names !! in ir_module.py)
    pub installed_version: Option<String>,

    // info for upgrade
    /// the state when added to module_graph
    pub load_state: States,
    /// the version when added to module_graph
    pub load_version: Option<String>,

    /// dependency — Python: `OrderedSet[ModuleNode]` of sibling nodes; the
    /// graph owns the nodes, so the names are stored here.
    depends: OrderedSet<String>,

    // cached properties (`order_name`, `depth`, `phase`), reset by
    // [`ModuleNode::reset_cached_properties`] in [`ModuleGraph::extend`]
    order_name_cache: RefCell<Option<String>>,
    depth_cache: RefCell<Cached<i64>>,
    phase_cache: RefCell<Cached<i64>>,
}

impl ModuleNode {
    /// Python `ModuleNode(name, module_graph)` (module_graph.py:141). The
    /// `module_graph` back-reference is an explicit `graph` argument on the
    /// methods that need it, so the node carries no self-referential pointer.
    pub fn new(name: &str) -> OdooResult<ModuleNode> {
        // manifest data
        // manifest = Manifest.for_addon(name, display_warning=False)
        let manifest = manifest_for_addon(name, false)?;
        Ok(ModuleNode {
            name: name.to_string(),
            manifest,
            // ir_module_module data
            id: 0,
            state: "uninstalled".to_string(),
            demo: false,
            installed_version: None,
            // info for upgrade
            load_state: "uninstalled".to_string(),
            load_version: None,
            // dependency
            depends: OrderedSet::new(Vec::new()),
            // cached properties
            order_name_cache: RefCell::new(None),
            depth_cache: RefCell::new(Cached::NotComputed),
            phase_cache: RefCell::new(Cached::NotComputed),
        })
    }

    /// The direct dependencies, by node name (Python: `OrderedSet[ModuleNode]`).
    pub fn depends(&self) -> &OrderedSet<String> {
        &self.depends
    }

    /// Python `reset_cached_properties(module)` (tools/func.py): the cached
    /// properties are explicit fields here, reset explicitly.
    pub fn reset_cached_properties(&mut self) {
        *self.order_name_cache.borrow_mut() = None;
        *self.depth_cache.borrow_mut() = Cached::NotComputed;
        *self.phase_cache.borrow_mut() = Cached::NotComputed;
    }

    /// `order_name` (cached_property, module_graph.py:165). For a `test_`
    /// module: the order name of its last loaded dependency plus its own
    /// name, so that it loads right after that dependency.
    pub fn order_name(&self, graph: &ModuleGraph) -> OdooResult<String> {
        if let Some(order_name) = self.order_name_cache.borrow().clone() {
            return Ok(order_name);
        }
        let order_name = self.compute_order_name(graph)?;
        *self.order_name_cache.borrow_mut() = Some(order_name.clone());
        Ok(order_name)
    }

    fn compute_order_name(&self, graph: &ModuleGraph) -> OdooResult<String> {
        if self.name.starts_with("test_") {
            // The 'space' was chosen because it's smaller than any character
            // that can be used by the module name.
            let last_installed_dependency = self.last_loaded_dependency(graph)?;
            return Ok(format!("{} {}", last_installed_dependency.order_name(graph)?, self.name));
        }
        Ok(self.name.clone())
    }

    /// `max(self.depends, key=lambda m: (m.depth, m.order_name))` — the first
    /// maximal element, like Python's `max`.
    fn last_loaded_dependency<'a>(&self, graph: &'a ModuleGraph) -> OdooResult<&'a ModuleNode> {
        let mut best: Option<((i64, String), &ModuleNode)> = None;
        for dep_name in self.depends.iter() {
            let dependency = graph.get(dep_name).ok_or_else(|| dependency_not_in_graph(dep_name))?;
            let key = (dependency.depth(graph)?, dependency.order_name(graph)?);
            match &best {
                Some((best_key, _)) if key <= *best_key => {}
                _ => best = Some((key, dependency)),
            }
        }
        best.map(|(_, node)| node)
            .ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))
    }

    /// `depth` (cached_property, module_graph.py:174): return the longest
    /// distance from self to module 'base' along dependencies.
    ///
    /// A dependency loop fails with the error Python's `RecursionError`
    /// carries; `_update_depth` catches it.
    pub fn depth(&self, graph: &ModuleGraph) -> OdooResult<i64> {
        match &*self.depth_cache.borrow() {
            Cached::Done(depth) => return Ok(*depth),
            Cached::InProgress => return Err(recursion_error()),
            Cached::NotComputed => {}
        }
        *self.depth_cache.borrow_mut() = Cached::InProgress;
        let result = self.compute_depth(graph);
        match result {
            Ok(depth) => {
                *self.depth_cache.borrow_mut() = Cached::Done(depth);
                Ok(depth)
            }
            // a failed cached_property is not cached
            Err(error) => {
                *self.depth_cache.borrow_mut() = Cached::NotComputed;
                Err(error)
            }
        }
    }

    fn compute_depth(&self, graph: &ModuleGraph) -> OdooResult<i64> {
        if self.name.starts_with("test_") {
            let last_installed_dependency = self.last_loaded_dependency(graph)?;
            return last_installed_dependency.depth(graph);
        }
        let mut max_depth: Option<i64> = None;
        for dep_name in self.depends.iter() {
            let dependency = graph.get(dep_name).ok_or_else(|| dependency_not_in_graph(dep_name))?;
            let depth = dependency.depth(graph)?;
            max_depth = Some(match max_depth {
                Some(current) => current.max(depth),
                None => depth,
            });
        }
        // max(module.depth for module in self.depends) + 1 if self.depends else 0
        Ok(max_depth.map_or(0, |depth| depth + 1))
    }

    /// `phase` (cached_property, module_graph.py:183).
    pub fn phase(&self, graph: &ModuleGraph) -> OdooResult<i64> {
        match &*self.phase_cache.borrow() {
            Cached::Done(phase) => return Ok(*phase),
            Cached::InProgress => return Err(recursion_error()),
            Cached::NotComputed => {}
        }
        *self.phase_cache.borrow_mut() = Cached::InProgress;
        let result = self.compute_phase(graph);
        match result {
            Ok(phase) => {
                *self.phase_cache.borrow_mut() = Cached::Done(phase);
                Ok(phase)
            }
            // a failed cached_property is not cached
            Err(error) => {
                *self.phase_cache.borrow_mut() = Cached::NotComputed;
                Err(error)
            }
        }
    }

    fn compute_phase(&self, graph: &ModuleGraph) -> OdooResult<i64> {
        if self.name == "base" {
            return Ok(0);
        }
        if graph.mode == GraphMode::Load {
            return Ok(1);
        }
        // not_in_the_same_phase: the module is to install while its dependency
        // is not, or the other way around
        let mut max_phase: Option<i64> = None;
        for dep_name in self.depends.iter() {
            let dependency = graph.get(dep_name).ok_or_else(|| dependency_not_in_graph(dep_name))?;
            let not_in_the_same_phase = (self.state == "to install") ^ (dependency.state == "to install");
            let phase = dependency.phase(graph)?
                + i64::from(not_in_the_same_phase)
                + i64::from(dependency.name == "base");
            max_phase = Some(match max_phase {
                Some(current) => current.max(phase),
                None => phase,
            });
        }
        max_phase.ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))
    }

    /// `demo_installable` (property, module_graph.py:201): demo data can be
    /// installed only when every dependency was loaded with demo data.
    pub fn demo_installable(&self, graph: &ModuleGraph) -> bool {
        self.depends.iter().all(|dep_name| {
            let dependency = graph
                .get(dep_name)
                .expect("dependency of a live module node is in the module graph");
            dependency.demo
        })
    }
}

/// Sorted Odoo modules ordered by (module.phase, module.depth, module.name).
#[derive(Debug)]
pub struct ModuleGraph {
    /// mode 'load': for simply loading modules without updating them
    /// mode 'update': for loading and updating modules
    pub mode: GraphMode,
    /// Python: `self._modules`
    modules: IndexMap<String, ModuleNode>,
    /// Python: `self._cr`
    cr: sql_db::Cursor,
    /// `_imported_modules` (cached_property)
    imported_modules_cache: RefCell<Option<OrderedSet<String>>>,
}

impl ModuleGraph {
    /// Python `ModuleGraph(cr, mode='load')` — the mode is explicit.
    pub fn new(cr: sql_db::Cursor, mode: GraphMode) -> ModuleGraph {
        ModuleGraph {
            mode,
            modules: IndexMap::new(),
            cr,
            imported_modules_cache: RefCell::new(None),
        }
    }

    /// `__contains__`
    pub fn contains(&self, name: &str) -> bool {
        self.modules.contains_key(name)
    }

    /// `__getitem__`
    pub fn get(&self, name: &str) -> Option<&ModuleNode> {
        self.modules.get(name)
    }

    /// A mutable view of one node (`&mut self._modules[name]`): the loading
    /// mutates `package.demo` / `package.state` (loading.py:214, 221, 252,
    /// 435); Python reaches through the node objects it holds, the port goes
    /// through the graph that owns them.
    pub fn node_mut(&mut self, name: &str) -> Option<&mut ModuleNode> {
        self.modules.get_mut(name)
    }

    /// `__len__`
    pub fn len(&self) -> usize {
        self.modules.len()
    }

    /// Insert a node directly (`extend` needs a live database to compute
    /// `_imported_modules`; the unit tests fill the graph node by node).
    #[cfg(test)]
    pub(crate) fn insert_node_for_tests(&mut self, node: ModuleNode) {
        self.modules.insert(node.name.clone(), node);
    }

    /// `__bool__`
    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    /// `__iter__`: the nodes, sorted by (phase, depth, order_name).
    pub fn iter(&self) -> OdooResult<Vec<&ModuleNode>> {
        let mut keyed: Vec<(i64, i64, String, &ModuleNode)> = Vec::with_capacity(self.modules.len());
        for module in self.modules.values() {
            keyed.push((module.phase(self)?, module.depth(self)?, module.order_name(self)?, module));
        }
        keyed.sort_by(|a, b| (&a.0, &a.1, &a.2).cmp(&(&b.0, &b.1, &b.2)));
        Ok(keyed.into_iter().map(|(_, _, _, module)| module).collect())
    }

    /// `extend(names)` (module_graph.py:230): add the modules to the graph.
    pub async fn extend(&mut self, names: &[String]) -> OdooResult<()> {
        // adding modules may change the dependencies/depth/phase of the
        // existing ones: reset their cached properties
        for module in self.modules.values_mut() {
            module.reset_cached_properties();
        }

        let names: Vec<String> =
            names.iter().filter(|name| !self.modules.contains_key(*name)).cloned().collect();

        for name in &names {
            let module = ModuleNode::new(name)?;
            let installable = module.manifest.as_ref().map_or(false, |m| m.manifest.installable);
            self.modules.insert(name.clone(), module);
            if !installable {
                // `module.manifest.get('installable')` is falsy
                if self.imported_modules().await?.contains(name) {
                    self._remove(name, false)?;
                } else {
                    log::warn!("module {name}: not installable, skipped");
                    self._remove(name, true)?;
                }
            }
        }

        self._update_depends(&names)?;
        self._update_depth(&names)?;
        self._update_from_database(&names).await?;
        Ok(())
    }

    /// `_imported_modules` (cached_property, module_graph.py:249): the names
    /// of the modules imported through the database (the Studio
    /// customization is always considered imported). Public because the
    /// loading reads it (`if m not in graph._imported_modules`,
    /// loading.py:420).
    pub async fn imported_modules(&self) -> OdooResult<OrderedSet<String>> {
        if let Some(cached) = self.imported_modules_cache.borrow().clone() {
            return Ok(cached);
        }
        let mut result = vec!["studio_customization".to_string()];
        if column_exists(&self.cr, "ir_module_module", "imported").await? {
            self.cr.execute("SELECT name FROM ir_module_module WHERE imported", &[]).await?;
            for row in self.cr.fetchall().await? {
                let name = row
                    .into_iter()
                    .next()
                    .and_then(|value| value.as_str().map(str::to_string))
                    .ok_or_else(|| OdooError::internal("expected a string module name"))?;
                result.push(name);
            }
        }
        let imported = OrderedSet::new(result);
        *self.imported_modules_cache.borrow_mut() = Some(imported.clone());
        Ok(imported)
    }

    /// `_update_depends(names)` (module_graph.py:257): set the `depends` of
    /// every module from its manifest, dropping the modules whose
    /// dependencies are not in the graph.
    fn _update_depends(&mut self, names: &[String]) -> OdooResult<()> {
        for name in names {
            let Some(module) = self.modules.get(name) else { continue };
            // `module.manifest['depends']` — the manifest of a node still in
            // the graph is always loaded: a manifest-less node was already
            // removed by extend as not installable
            let depends: Vec<String> = module
                .manifest
                .as_ref()
                .map(|manifest| manifest.manifest.depends.clone())
                .unwrap_or_default();
            let missing: Vec<String> =
                depends.iter().filter(|dep| !self.modules.contains_key(*dep)).cloned().collect();
            if missing.is_empty() {
                if let Some(module) = self.modules.get_mut(name) {
                    module.depends = OrderedSet::new(depends);
                }
            } else {
                let missing = missing.join(", ");
                log::warn!("module {name}: some depends are not loaded ({missing}), skipped");
                self._remove(name, true)?;
            }
        }
        Ok(())
    }

    /// `_update_depth(names)` (module_graph.py:271): drop the modules in a
    /// dependency loop (`try: module.depth except RecursionError`).
    fn _update_depth(&mut self, names: &[String]) -> OdooResult<()> {
        for name in names {
            let Some(module) = self.modules.get(name) else { continue };
            match module.depth(self) {
                Ok(_) => {}
                // except RecursionError
                Err(error) if is_recursion_error(&error) => {
                    log::warn!("module {name}: in a dependency loop, skipped");
                    self._remove(name, true)?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// `_update_from_database(names)` (module_graph.py:280): update the
    /// modules with their `ir_module_module` values (when the rows exist).
    async fn _update_from_database(&mut self, names: &[String]) -> OdooResult<()> {
        let names: Vec<&String> = names.iter().filter(|name| self.modules.contains_key(*name)).collect();
        if names.is_empty() {
            return Ok(());
        }
        // update modules with values from the database (if exist)
        let query = r#"
            SELECT name, id, state, demo, latest_version AS installed_version
            FROM ir_module_module
            WHERE name IN %s
        "#;
        self.cr
            .execute(
                query,
                &[Value::Tuple(names.iter().map(|name| Value::from((*name).clone())).collect())],
            )
            .await?;
        for row in self.cr.fetchall().await? {
            let mut row = row.into_iter();
            let name = row_string(&mut row, "name")?;
            let id_ = row
                .next()
                .and_then(|value| value.to_i64())
                .ok_or_else(|| OdooError::internal("expected an int column value for id"))?;
            let state = row_string(&mut row, "state")?;
            // Python stores the raw value and reads it truthily; `None`
            // and `False` are both a plain false here
            let demo = row.next().and_then(|value| value.as_bool()).unwrap_or(false);
            let installed_version =
                row.next().filter(|value| !value.is_null()).map(|value| value.to_string());
            if state == "uninstallable" {
                log::warn!("module {name}: not installable, skipped");
                self._remove(&name, true)?;
                continue;
            }
            if self.mode == GraphMode::Load && (state == "to install" || state == "uninstalled") {
                log::info!("module {name}: not installed, skipped");
                self._remove(&name, true)?;
                continue;
            }
            // has been recursively removed for sake of not installable or not installed
            let Some(module) = self.modules.get_mut(&name) else { continue };
            module.id = id_;
            module.state = state.clone();
            module.demo = demo;
            module.installed_version = installed_version.clone();
            module.load_version = installed_version;
            module.load_state = state;
        }
        Ok(())
    }

    /// `_remove(name, log_dependents=True)` (module_graph.py:311): remove the
    /// module and, recursively, the modules that depend on it.
    fn _remove(&mut self, name: &str, log_dependents: bool) -> OdooResult<()> {
        // Python: module = self._modules.pop(name) — KeyError when absent
        let module = self.modules.shift_remove(name).ok_or_else(|| {
            OdooError::internal(format!("KeyError: {}", Value::from(name).py_repr()))
        })?;
        // the dependents are collected first (Python iterates a list() copy)
        let dependents: Vec<String> = self
            .modules
            .iter()
            .filter(|(_, another_module)| another_module.depends.contains(&module.name))
            .map(|(another, _)| another.clone())
            .collect();
        for another in dependents {
            // `another_module.name in self._modules`
            if self.modules.contains_key(&another) {
                if log_dependents {
                    log::info!("module {another}: its direct/indirect dependency is skipped, skipped");
                }
                self._remove(&another, log_dependents)?;
            }
        }
        Ok(())
    }
}

/// The first column of a row as a string (`name`, `state`).
fn row_string(row: &mut std::vec::IntoIter<Value>, column: &str) -> OdooResult<String> {
    row.next()
        .and_then(|value| value.as_str().map(str::to_string))
        .ok_or_else(|| OdooError::internal(format!("expected a string column value for {column}")))
}

// ---------------------------------------------------------------------------
// Tests (no database; `extend` needs a live cursor in Python too, so the
// graph is filled node by node and the update steps are called directly)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::addon::Manifest as ManifestData;

    /// Insert a node into the graph (test helper: `extend` needs a live
    /// database to compute `_imported_modules`).
    fn add_node(graph: &mut ModuleGraph, name: &str, state: &str, depends: &[&str], manifest_depends: &[&str]) {
        let mut manifest = ManifestData::default();
        manifest.name = name.to_string();
        manifest.depends = manifest_depends.iter().map(|dep| dep.to_string()).collect();
        let addon = AddonManifest { path: format!("/addons/{name}"), manifest, display_name: None };
        let mut node = ModuleNode {
            name: name.to_string(),
            manifest: Some(addon),
            id: 0,
            state: state.to_string(),
            demo: false,
            installed_version: None,
            load_state: state.to_string(),
            load_version: None,
            depends: OrderedSet::new(Vec::new()),
            order_name_cache: RefCell::new(None),
            depth_cache: RefCell::new(Cached::NotComputed),
            phase_cache: RefCell::new(Cached::NotComputed),
        };
        node.depends = OrderedSet::new(depends.iter().map(|dep| dep.to_string()));
        graph.modules.insert(name.to_string(), node);
    }

    fn graph(mode: GraphMode) -> ModuleGraph {
        ModuleGraph::new(sql_db::Cursor::detached("graph_test"), mode)
    }

    #[test]
    fn depth_order_and_iteration_in_load_mode() {
        let mut g = graph(GraphMode::Load);
        add_node(&mut g, "base", "installed", &[], &[]);
        add_node(&mut g, "module1", "installed", &["base"], &["base"]);
        add_node(&mut g, "module2", "installed", &["module1"], &["module1"]);
        add_node(&mut g, "module3", "installed", &["module1"], &["module1"]);
        add_node(&mut g, "module6", "installed", &["module4"], &["module4"]);
        add_node(&mut g, "module4", "installed", &["module2"], &["module2"]);

        // depth = longest distance to base
        assert_eq!(g.get("base").unwrap().depth(&g).unwrap(), 0);
        assert_eq!(g.get("module1").unwrap().depth(&g).unwrap(), 1);
        assert_eq!(g.get("module2").unwrap().depth(&g).unwrap(), 2);
        assert_eq!(g.get("module3").unwrap().depth(&g).unwrap(), 2);
        assert_eq!(g.get("module4").unwrap().depth(&g).unwrap(), 3);
        assert_eq!(g.get("module6").unwrap().depth(&g).unwrap(), 4);

        // in load mode everything but base is phase 1
        for name in ["base", "module1", "module2", "module3", "module4", "module6"] {
            assert_eq!(g.get(name).unwrap().phase(&g).unwrap(), if name == "base" { 0 } else { 1 });
        }

        // iteration: (phase, depth, order_name)
        let order: Vec<&str> = g.iter().unwrap().iter().map(|module| module.name.as_str()).collect();
        assert_eq!(order, vec!["base", "module1", "module2", "module3", "module4", "module6"]);

        // dunder shorthands
        assert!(g.contains("module1"));
        assert!(!g.contains("module7"));
        assert_eq!(g.len(), 6);
        assert!(!g.is_empty());
        assert_eq!(g.get("module1").unwrap().manifest.as_ref().unwrap().name(), "module1");
    }

    #[test]
    fn test_modules_follow_their_last_dependency() {
        let mut g = graph(GraphMode::Load);
        add_node(&mut g, "base", "installed", &[], &[]);
        add_node(&mut g, "module1", "installed", &["base"], &["base"]);
        add_node(&mut g, "module2", "installed", &["module1"], &["module1"]);
        add_node(&mut g, "test_module2", "uninstalled", &["module2"], &["module2"]);

        let test_node = g.get("test_module2").unwrap();
        // order_name = '<last dependency order_name> <test module name>'
        assert_eq!(test_node.order_name(&g).unwrap(), "module2 test_module2");
        // the depth is the one of that dependency
        assert_eq!(test_node.depth(&g).unwrap(), g.get("module2").unwrap().depth(&g).unwrap());
        // the plain module keeps its name as order name
        assert_eq!(g.get("module2").unwrap().order_name(&g).unwrap(), "module2");
    }

    #[test]
    fn phases_in_update_mode() {
        // the example of the module comment:
        // 'installed' : base, module1, module2, module3
        // 'to upgrade': module4, module6
        // 'to install': module5
        let mut g = graph(GraphMode::Update);
        add_node(&mut g, "base", "installed", &[], &[]);
        add_node(&mut g, "module1", "installed", &["base"], &["base"]);
        add_node(&mut g, "module2", "installed", &["module1"], &["module1"]);
        add_node(&mut g, "module3", "installed", &["module1"], &["module1"]);
        add_node(&mut g, "module4", "to upgrade", &["module2"], &["module2"]);
        add_node(&mut g, "module5", "to install", &["module3"], &["module3"]);
        add_node(&mut g, "module6", "to upgrade", &["module4"], &["module4"]);

        assert_eq!(g.get("base").unwrap().phase(&g).unwrap(), 0);
        assert_eq!(g.get("module1").unwrap().phase(&g).unwrap(), 1);
        assert_eq!(g.get("module2").unwrap().phase(&g).unwrap(), 1);
        assert_eq!(g.get("module3").unwrap().phase(&g).unwrap(), 1);
        assert_eq!(g.get("module4").unwrap().phase(&g).unwrap(), 1);
        assert_eq!(g.get("module6").unwrap().phase(&g).unwrap(), 1);
        // module5 is to install while its dependency is not: next phase
        assert_eq!(g.get("module5").unwrap().phase(&g).unwrap(), 2);

        // phase 0: base
        // phase 1: module1 -> module2 -> module3 -> module4 -> module6
        // phase 2: module5
        let order: Vec<&str> = g.iter().unwrap().iter().map(|module| module.name.as_str()).collect();
        assert_eq!(order, vec!["base", "module1", "module2", "module3", "module4", "module6", "module5"]);
    }

    #[test]
    fn phases_with_a_newly_installed_dependency() {
        // the corner case of the module comment: upgrading module4 adds the
        // dependency on module3, which becomes 'to install'
        let mut g = graph(GraphMode::Update);
        add_node(&mut g, "base", "to upgrade", &[], &[]);
        add_node(&mut g, "module1", "to upgrade", &["base"], &["base"]);
        add_node(&mut g, "module2", "to upgrade", &["module1"], &["module1"]);
        add_node(&mut g, "module3", "to install", &["base"], &["base"]);
        add_node(&mut g, "module4", "to upgrade", &["module2", "module3"], &["module2", "module3"]);

        assert_eq!(g.get("base").unwrap().phase(&g).unwrap(), 0);
        assert_eq!(g.get("module1").unwrap().phase(&g).unwrap(), 1);
        assert_eq!(g.get("module2").unwrap().phase(&g).unwrap(), 1);
        assert_eq!(g.get("module3").unwrap().phase(&g).unwrap(), 2);
        assert_eq!(g.get("module4").unwrap().phase(&g).unwrap(), 3);

        // phase 0: base; phase 1: module1 -> module2; phase 2: module3;
        // phase 3: module4
        let order: Vec<&str> = g.iter().unwrap().iter().map(|module| module.name.as_str()).collect();
        assert_eq!(order, vec!["base", "module1", "module2", "module3", "module4"]);
    }

    #[test]
    fn dependency_loop_is_removed() {
        // `try: module.depth except RecursionError: skipped`
        let mut g = graph(GraphMode::Load);
        add_node(&mut g, "base", "installed", &[], &[]);
        add_node(&mut g, "loop_a", "installed", &["loop_b"], &["loop_b"]);
        add_node(&mut g, "loop_b", "installed", &["loop_a"], &["loop_a"]);
        // standalone module in the same batch
        add_node(&mut g, "lonely", "installed", &["base"], &["base"]);

        g._update_depends(&["base".into(), "loop_a".into(), "loop_b".into(), "lonely".into()]).unwrap();
        g._update_depth(&["base".into(), "loop_a".into(), "loop_b".into(), "lonely".into()]).unwrap();
        // the two loop modules (and their dependents) are gone
        assert!(!g.contains("loop_a"));
        assert!(!g.contains("loop_b"));
        assert!(g.contains("base"));
        assert!(g.contains("lonely"));
        assert_eq!(g.len(), 2);
    }

    #[test]
    fn missing_depends_are_removed() {
        let mut g = graph(GraphMode::Load);
        add_node(&mut g, "base", "installed", &[], &[]);
        add_node(&mut g, "good", "installed", &["base"], &["base"]);
        add_node(&mut g, "needy", "installed", &["base", "nowhere"], &["base", "nowhere"]);
        add_node(&mut g, "dependent", "installed", &["needy"], &["needy"]);

        g._update_depends(&["base".into(), "good".into(), "needy".into(), "dependent".into()]).unwrap();
        // needy misses 'nowhere': it and its dependent are skipped
        assert!(!g.contains("needy"));
        assert!(!g.contains("dependent"));
        assert!(g.contains("good"));
    }

    #[test]
    fn remove_is_recursive_and_ordered() {
        let mut g = graph(GraphMode::Load);
        add_node(&mut g, "base", "installed", &[], &[]);
        add_node(&mut g, "m1", "installed", &["base"], &["base"]);
        add_node(&mut g, "m2", "installed", &["m1"], &["m1"]);
        add_node(&mut g, "m3", "installed", &["m2"], &["m2"]);
        add_node(&mut g, "other", "installed", &["base"], &["base"]);

        g._remove("m1", true).unwrap();
        assert!(!g.contains("m1"));
        assert!(!g.contains("m2"));
        assert!(!g.contains("m3"));
        assert!(g.contains("base") && g.contains("other"));

        // removing an absent module is a KeyError in Python
        let error = g._remove("m1", true).unwrap_err();
        assert!(error.to_string().contains("KeyError"), "{error}");
    }

    #[test]
    fn demo_installable_follows_the_dependencies() {
        let mut g = graph(GraphMode::Load);
        add_node(&mut g, "base", "installed", &[], &[]);
        add_node(&mut g, "m1", "installed", &["base"], &["base"]);
        add_node(&mut g, "m2", "installed", &["m1"], &["m1"]);
        add_node(&mut g, "m3", "installed", &["m2"], &["m2"]);
        // base and m1 were loaded with demo data, m2 without
        g.modules.get_mut("base").unwrap().demo = true;
        g.modules.get_mut("m1").unwrap().demo = true;
        g.modules.get_mut("m2").unwrap().demo = false;

        // all(p.demo for p in self.depends) — the dependencies' demo flags
        assert!(g.get("base").unwrap().demo_installable(&g));
        assert!(g.get("m1").unwrap().demo_installable(&g));
        assert!(g.get("m2").unwrap().demo_installable(&g));
        // m2 itself was not demo, so m3 cannot load demo data
        assert!(!g.get("m3").unwrap().demo_installable(&g));
    }

    #[test]
    fn reset_cached_properties_recomputes() {
        let mut g = graph(GraphMode::Load);
        add_node(&mut g, "base", "installed", &[], &[]);
        add_node(&mut g, "m1", "installed", &["base"], &["base"]);
        assert_eq!(g.get("m1").unwrap().depth(&g).unwrap(), 1);
        // extend resets the cached properties of every module; here the same
        // reset is applied directly after rewiring m1
        let module = g.modules.get_mut("m1").unwrap();
        module.reset_cached_properties();
        module.depends = OrderedSet::new(vec!["base".to_string(), "base".to_string()]);
        // still depth 1 (OrderedSet deduplicates), recomputed after the reset
        assert_eq!(g.get("m1").unwrap().depth(&g).unwrap(), 1);
    }
}
