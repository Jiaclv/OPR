//! Port of `odoo/addons/base/models/ir_module.py` lines 1044-1150 --
//! `IrModuleModuleDependency` and `IrModuleModuleExclusion` (unit
//! base-ir-module).

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::prelude::*;

use odoo_orm::fields::SelectionSpec;
use super::dep_states;

// ---------------------------------------------------------------------------
// IrModuleModuleDependency (ir_module.py:1047-1110).
// ---------------------------------------------------------------------------

/// `IrModuleModuleDependency(models.Model)`: `_name =
/// 'ir.module.module.dependency'`.
pub struct IrModuleModuleDependency;

impl ModelDef for IrModuleModuleDependency {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.module.module.dependency")
            .description("Module dependency")
            // _log_access = False: inserts are done manually, create and write
            // uid, dates are always null
            .log_access(false)
            .allow_sudo_commands(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // the dependency name
            FieldDef::char("name").index(true),
            // the module that depends on it
            FieldDef::many2one("module_id", "ir.module.module")
                .string("Module")
                .ondelete("cascade"),
            // the module corresponding to the dependency, and its status
            FieldDef::many2one("depend_id", "ir.module.module")
                .string("Dependency")
                .compute("_compute_depend")
                .search("_search_depend"),
            FieldDef::selection("state", SelectionSpec::Static(dep_states()))
                .string("Status")
                .compute("_compute_state"),
            FieldDef::boolean("auto_install_required")
                .default(v!(true))
                .help("Whether this dependency blocks automatic installation of the dependent"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_depend", dependency::compute_depend).depends(&["name"]),
            Method::new("_search_depend", dependency::search_depend),
            Method::new("_compute_state", dependency::compute_state).depends(&["depend_id.state"]),
            Method::new("all_dependencies", dependency::all_dependencies).model(),
        ]
    }
}

/// The implementations of the dependency model, in a module named after the
/// Python class (the Rust `Method` items cannot clash with the `MethodDef`
/// struct names).
mod dependency {
    use super::*;

    odoo_orm::method! {
        /// `_compute_depend(self)` (ir_module.py:1070, `@api.depends('name')`):
        /// retrieve all modules corresponding to the dependency names and
        /// assign them.
        pub(super) async fn compute_depend(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let p = Params::new(args, kwargs);
            p.done()?;
            // retrieve all modules corresponding to the dependency names
            let mut names: Vec<Value> = Vec::new();
            for dep in recs.iter() {
                let name = dep.get("name").await?;
                if !names.iter().any(|n| n.py_eq(&name)) {
                    names.push(name);
                }
            }
            let mods = recs
                .model("ir.module.module")
                .search(&v!([v!(["name", "in", Value::from_vec(names)])]), 0, None, None)
                .await?;

            // index modules by name, and assign dependencies
            let mut name_mod: std::collections::HashMap<String, Records> = std::collections::HashMap::new();
            for module in mods.iter() {
                let name = module.get("name").await?.to_string();
                name_mod.insert(name, module);
            }
            for dep in recs.iter() {
                let name = dep.get("name").await?.to_string();
                let depend_id = name_mod
                    .get(&name)
                    .and_then(|module| module.id().ok().map(|id| id.to_value()))
                    .unwrap_or(Value::Bool(false));
                dep.set("depend_id", depend_id).await?;
            }
            Ok(Ret::None)
        }
    }

    odoo_orm::method! {
        /// `_search_depend(self, operator, value)` (ir_module.py:1080): the
        /// dependency names of the given modules.
        pub(super) async fn search_depend(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let operator: String = p.get("operator", String::new())?;
            let value: Value = p.get("value", Value::Bool(false))?;
            p.done()?;
            if operator != "in" && operator != "any" {
                // Python: return NotImplemented -- the search machinery turns
                // it into a TypeError; the port raises the equivalent.
                return Err(OdooError::internal(format!(
                    "Invalid operator {operator:?} for _search_depend, only 'in' and 'any' are supported"
                )));
            }
            let modules = recs
                .model("ir.module.module")
                .browse(value.to_ids().unwrap_or_default());
            let names = modules.mapped("name").await?;
            Ok(Ret::Value(v!([v!(["name", "in", Value::from_vec(names)])])))
        }
    }

    odoo_orm::method! {
        /// `_compute_state(self)` (ir_module.py:1087,
        /// `@api.depends('depend_id.state')`).
        pub(super) async fn compute_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let p = Params::new(args, kwargs);
            p.done()?;
            for dependency in recs.iter() {
                let state = dependency.recs("depend_id").await?.get("state").await?;
                dependency
                    .set("state", if state.is_truthy() { state } else { v!("unknown") })
                    .await?;
            }
            Ok(Ret::None)
        }
    }

    odoo_orm::method! {
        /// `all_dependencies(self, module_names)` (ir_module.py:1092,
        /// `@api.model`): the direct dependencies of the given modules, then
        /// of the dependencies, breadth first.
        pub(super) async fn all_dependencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let module_names: Vec<String> = p.get("module_names", Vec::new())?;
            p.done()?;
            let mut to_search: Object = Object::new();
            for name in &module_names {
                to_search.insert(name.clone(), v!(true));
            }
            let mut res = Object::new();
            search_direct_deps(recs, &mut to_search, &mut res).await?;
            while !to_search.is_empty() {
                search_direct_deps(recs, &mut to_search, &mut res).await?;
            }
            Ok(Ret::Value(Value::Object(res)))
        }
    }

    /// the `search_direct_deps` closure of `all_dependencies`
    /// (ir_module.py:1095-1106); the `web_search_read` of the loop body is a
    /// web addon method (web/models/models.py:131).
    async fn search_direct_deps(recs: &Records, to_search: &mut Object, res: &mut Object) -> OdooResult<()> {
        let to_search_list: Vec<Value> = to_search.keys().map(|name| Value::from(name.as_str())).collect();
        // dependencies = self.web_search_read(
        //     domain=[("module_id.name", "in", to_search_list)],
        //     specification={"module_id": {"fields": {"name": {}}}, "name": {}},
        // )["records"]
        let records = web_search_read_records(recs, &to_search_list).await?;
        to_search.clear();
        for dependency in &records {
            let dep_name = dependency.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let mod_name = dependency
                .get("module_id")
                .and_then(|module| module.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if !res.contains_key(&dep_name)
                && !to_search.contains_key(&dep_name)
                && !to_search_list.iter().any(|value| value.as_str() == Some(dep_name.as_str()))
            {
                to_search.insert(dep_name.clone(), v!(true));
            }
            if !res.contains_key(&mod_name) {
                res.insert(mod_name.clone(), Value::Array(Vec::new()));
            }
            if let Some(Value::Array(deps)) = res.get_mut(&mod_name) {
                deps.push(Value::from(dep_name));
            }
        }
        Ok(())
    }

    /// the `web_search_read` of `search_direct_deps` (ir_module.py:1097).
    async fn web_search_read_records(recs: &Records, to_search_list: &[Value]) -> OdooResult<Vec<Object>> {
        let _ = (recs, to_search_list);
        todo!("TODO(port): ir_module.py:1097 uses Records.web_search_read (web/models/models.py:131, unit web-base-1)")
    }
}

// ---------------------------------------------------------------------------
// IrModuleModuleExclusion (ir_module.py:1113-1150).
// ---------------------------------------------------------------------------

/// `IrModuleModuleExclusion(models.Model)`: `_name =
/// 'ir.module.module.exclusion'`.
pub struct IrModuleModuleExclusion;

impl ModelDef for IrModuleModuleExclusion {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.module.module.exclusion")
            .description("Module exclusion")
            .allow_sudo_commands(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // the exclusion name
            FieldDef::char("name").index(true),
            // the module that excludes it
            FieldDef::many2one("module_id", "ir.module.module")
                .string("Module")
                .ondelete("cascade"),
            // the module corresponding to the exclusion, and its status
            FieldDef::many2one("exclusion_id", "ir.module.module")
                .string("Exclusion Module")
                .compute("_compute_exclusion")
                .search("_search_exclusion"),
            FieldDef::selection("state", SelectionSpec::Static(dep_states()))
                .string("Status")
                .compute("_compute_state"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_exclusion", exclusion::compute_exclusion).depends(&["name"]),
            Method::new("_search_exclusion", exclusion::search_exclusion),
            Method::new("_compute_state", exclusion::compute_state).depends(&["exclusion_id.state"]),
        ]
    }
}

mod exclusion {
    use super::*;

    odoo_orm::method! {
        /// `_compute_exclusion(self)` (ir_module.py:1130,
        /// `@api.depends('name')`).
        pub(super) async fn compute_exclusion(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let p = Params::new(args, kwargs);
            p.done()?;
            // retrieve all modules corresponding to the exclusion names
            let mut names: Vec<Value> = Vec::new();
            for exclusion in recs.iter() {
                let name = exclusion.get("name").await?;
                if !names.iter().any(|n| n.py_eq(&name)) {
                    names.push(name);
                }
            }
            let mods = recs
                .model("ir.module.module")
                .search(&v!([v!(["name", "in", Value::from_vec(names)])]), 0, None, None)
                .await?;

            // index modules by name, and assign dependencies
            let mut name_mod: std::collections::HashMap<String, Records> = std::collections::HashMap::new();
            for module in mods.iter() {
                let name = module.get("name").await?.to_string();
                name_mod.insert(name, module);
            }
            for exclusion in recs.iter() {
                let name = exclusion.get("name").await?.to_string();
                let exclusion_id = name_mod
                    .get(&name)
                    .and_then(|module| module.id().ok().map(|id| id.to_value()))
                    .unwrap_or(Value::Bool(false));
                exclusion.set("exclusion_id", exclusion_id).await?;
            }
            Ok(Ret::None)
        }
    }

    odoo_orm::method! {
        /// `_search_exclusion(self, operator, value)` (ir_module.py:1140).
        pub(super) async fn search_exclusion(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let operator: String = p.get("operator", String::new())?;
            let value: Value = p.get("value", Value::Bool(false))?;
            p.done()?;
            if operator != "in" && operator != "any" {
                // Python: return NotImplemented -- see _search_depend
                return Err(OdooError::internal(format!(
                    "Invalid operator {operator:?} for _search_exclusion, only 'in' and 'any' are supported"
                )));
            }
            let modules = recs
                .model("ir.module.module")
                .browse(value.to_ids().unwrap_or_default());
            let names = modules.mapped("name").await?;
            Ok(Ret::Value(v!([v!(["name", "in", Value::from_vec(names)])])))
        }
    }

    odoo_orm::method! {
        /// `_compute_state(self)` (ir_module.py:1147,
        /// `@api.depends('exclusion_id.state')`).
        pub(super) async fn compute_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let p = Params::new(args, kwargs);
            p.done()?;
            for exclusion in recs.iter() {
                let state = exclusion.recs("exclusion_id").await?.get("state").await?;
                exclusion
                    .set("state", if state.is_truthy() { state } else { v!("unknown") })
                    .await?;
            }
            Ok(Ret::None)
        }
    }
}

/// The classes of this submodule, for the `defs()` of the unit.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrModuleModuleDependency), Arc::new(IrModuleModuleExclusion)]
}

#[cfg(test)]
mod tests {
    use super::super::RetExt;
    use super::*;

    /// The shapes of the two models: fields, log_access, the shared
    /// DEP_STATES selection.
    #[test]
    fn test_meta_and_fields() {
        let dependency = IrModuleModuleDependency;
        let meta = dependency.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.module.module.dependency"));
        assert_eq!(meta.description.as_deref(), Some("Module dependency"));
        // _log_access = False
        assert!(!meta.log_access);
        let fields = dependency.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["name", "module_id", "depend_id", "state", "auto_install_required"]);
        let state = fields.iter().find(|f| f.name == "state").expect("state");
        let odoo_orm::fields::FieldArgs::Selection { selection, .. } = &state.args else {
            panic!("a selection field");
        };
        let SelectionSpec::Static(selection) = selection.as_ref().expect("a static selection") else {
            panic!("a static selection");
        };
        // DEP_STATES = STATES + [('unknown', 'Unknown')]
        assert_eq!(selection.len(), 7);
        assert_eq!(selection.last().expect("non-empty").0, "unknown");
        // auto_install_required defaults to True (the static form)
        let auto = fields.iter().find(|f| f.name == "auto_install_required").expect("auto");
        assert!(matches!(auto.default, Some(odoo_orm::fields::MethodSpec::Static(ref value)) if value.is_truthy()));
        let module_id = fields.iter().find(|f| f.name == "module_id").expect("module_id");
        assert_eq!(module_id.args.comodel(), Some("ir.module.module"));

        let exclusion = IrModuleModuleExclusion;
        let meta = exclusion.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.module.module.exclusion"));
        assert_eq!(meta.description.as_deref(), Some("Module exclusion"));
        let exclusion_fields = exclusion.fields();
        let names: Vec<&str> = exclusion_fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["name", "module_id", "exclusion_id", "state"]);
    }

    /// The registered methods of both models.
    #[test]
    fn test_method_registration() {
        let dependency_methods = IrModuleModuleDependency.methods();
        assert_eq!(
            dependency_methods.iter().map(|m| m.name).collect::<Vec<_>>(),
            vec!["_compute_depend", "_search_depend", "_compute_state", "all_dependencies"]
        );
        let compute_state = dependency_methods
            .iter()
            .find(|m| m.name == "_compute_state")
            .expect("_compute_state");
        assert_eq!(compute_state.flags.depends, vec!["depend_id.state".to_string()]);
        let exclusion_methods = IrModuleModuleExclusion.methods();
        assert_eq!(
            exclusion_methods.iter().map(|m| m.name).collect::<Vec<_>>(),
            vec!["_compute_exclusion", "_search_exclusion", "_compute_state"]
        );
    }

    /// The names → modules index of `_compute_depend` /
    /// `_compute_exclusion`: the first matching module wins (the Python builds
    /// a dict keyed by name, so a later module replaces an earlier one -- the
    /// search order is `id ASC` by default).
    #[tokio::test]
    async fn test_search_depend_operator() {
        let env = crate::models::ir_module::tests::test_registry();
        let recs = env.model("ir.module.module.dependency").browse(vec![Id::Db(1)]);
        let mut cx = MethodCtx::new(
            Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(
                "_search_depend",
                dependency::search_depend,
            )])),
            0,
        );
        // a 'not in' operator is refused (Python returns NotImplemented)
        let err = dependency::search_depend(&recs, &[v!("not in"), v!([1])], &Object::new(), &mut cx)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Invalid operator"), "{err}");
        // 'any' is accepted like 'in'; with no module ids the domain is
        // ['name', 'in', []] (the empty browse reads nothing)
        let ret = dependency::search_depend(&recs, &[v!("any"), v!([])], &Object::new(), &mut cx)
            .await
            .unwrap();
        assert_eq!(ret.into_value().unwrap().py_repr(), "[['name', 'in', []]]");
    }
}
