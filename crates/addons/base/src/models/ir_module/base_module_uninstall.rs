//! Port of `odoo/addons/base/wizard/base_module_uninstall.py` (unit
//! base-ir-module).

use odoo_orm::addon::ModelDef;
use odoo_orm::prelude::*;


/// `BaseModuleUninstall(models.TransientModel)`: `_name =
/// 'base.module.uninstall'`.
pub struct BaseModuleUninstall;

impl ModelDef for BaseModuleUninstall {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.module.uninstall")
            .description("Module Uninstall")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2many("module_ids", "ir.module.module", "", "", "")
                .string("Module(s)")
                .required(true)
                .domain(v!([v!(["state", "in", v!(["installed", "to upgrade", "to install"])])]))
                .ondelete("cascade")
                .readonly(true),
            FieldDef::integer("impacted_application_count").compute("_compute_impacted_module_ids"),
            FieldDef::many2many("impacted_application_ids", "ir.module.module", "", "", "")
                .string("Impacted applications")
                .compute("_compute_impacted_module_ids"),
            FieldDef::integer("impacted_module_count").compute("_compute_impacted_module_ids"),
            FieldDef::many2many("impacted_module_ids", "ir.module.module", "", "", "")
                .string("Impacted modules")
                .compute("_compute_impacted_module_ids"),
            FieldDef::integer("model_count").compute("_compute_model_ids"),
            FieldDef::many2many("model_ids", "ir.model", "", "", "")
                .string("Models to be deleted")
                .compute("_compute_model_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_modules", _get_modules),
            Method::new("_compute_impacted_module_ids", _compute_impacted_module_ids)
                .depends(&["module_ids"]),
            Method::new("_get_models", _get_models),
            Method::new("_compute_model_ids", _compute_model_ids).depends(&["module_ids"]),
            Method::new("action_uninstall", action_uninstall),
        ]
    }
}

odoo_orm::method! {
    /// `_get_modules(self)` (base_module_uninstall.py:26): return all the
    /// modules impacted by self.
    async fn _get_modules(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let module_ids = recs.recs("module_ids").await?;
        // Python: self.module_ids.downstream_dependencies(self.module_ids)
        let deps = super::module::downstream_dependencies(
            &module_ids,
            Some(&module_ids),
            &["uninstalled".to_string(), "uninstallable".to_string(), "to remove".to_string()],
        )
        .await?;
        Ok(Ret::Records(deps))
    }
}

odoo_orm::method! {
    /// `_compute_impacted_module_ids(self)` (base_module_uninstall.py:31,
    /// `@api.depends('module_ids')`).
    async fn _compute_impacted_module_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for wizard in recs.iter() {
            let modules = match wizard.call("_get_modules", &[], &Object::new()).await? {
                Ret::Records(modules) => modules,
                _ => return Err(OdooError::internal("_get_modules() did not return a recordset")),
            };
            // Python: .sorted(lambda m: (m.sequence, m.name))
            let modules = modules
                .sorted_by(
                    |module| {
                        Box::pin(async move {
                            let sequence = module.get("sequence").await?;
                            let name = module.get("name").await?;
                            Ok(Value::from((sequence, name)))
                        })
                    },
                    false,
                )
                .await?;
            let applications = modules.filtered_field("application").await?;
            wizard.set("impacted_application_ids", ids_of(&applications)).await?;
            wizard.set("impacted_application_count", Value::Int(applications.len() as i64)).await?;
            let impacted_modules = modules.difference(&applications)?;
            wizard.set("impacted_module_ids", ids_of(&impacted_modules)).await?;
            wizard.set("impacted_module_count", Value::Int(impacted_modules.len() as i64)).await?;
        }
        Ok(Ret::None)
    }
}

/// The ids of a recordset as a many2many cache value.
fn ids_of(records: &Records) -> Value {
    Value::from_vec(records.ids().iter().map(Id::to_value).collect::<Vec<_>>())
}

odoo_orm::method! {
    /// `_get_models(self)` (base_module_uninstall.py:39): return the models
    /// (ir.model) to consider for the impact.
    async fn _get_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let models = recs
            .model("ir.model")
            .search(&v!([v!(["transient", "=", false])]), 0, None, None)
            .await?;
        Ok(Ret::Records(models))
    }
}

odoo_orm::method! {
    /// `_compute_model_ids(self)` (base_module_uninstall.py:44,
    /// `@api.depends('module_ids')`): find the models that have all their
    /// external ids in the modules about to be uninstalled.
    async fn _compute_model_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ir_models = match recs.call("_get_models", &[], &Object::new()).await? {
            Ret::Records(ir_models) => ir_models,
            _ => return Err(OdooError::internal("_get_models() did not return a recordset")),
        };
        // ir_models_xids = ir_models._get_external_ids() -- {id: [xmlid, ...]}
        let ir_models_xids = ir_models.call("_get_external_ids", &[], &Object::new()).await?;
        let ir_models_xids = match ir_models_xids {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_get_external_ids() did not return a value")),
        };
        for wizard in recs.iter() {
            let module_ids = wizard.recs("module_ids").await?;
            if !module_ids.is_empty() {
                let module_names: std::collections::HashSet<String> = super::module::downstream_dependencies(
                    &module_ids,
                    Some(&module_ids),
                    &["uninstalled".to_string(), "uninstallable".to_string(), "to remove".to_string()],
                )
                .await?
                .mapped("name")
                .await?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();

                // def lost(model): the model's xids are all in module_names
                // and there is at least one (Python: `xids and all(...)`)
                let lost = |xids: &[String]| -> bool {
                    // Python: `xids and all(xid.split('.')[0] in module_names for xid in xids)`
                    !xids.is_empty()
                        && xids.iter().all(|xid| {
                            xid.split('.').next().map(|module| module_names.contains(module)).unwrap_or(false)
                        })
                };
                let mut lost_models: Vec<Records> = Vec::new();
                for model in ir_models.iter() {
                    let model_id = model.id()?;
                    let xids = external_ids_of(&ir_models_xids, &model_id);
                    if lost(&xids) {
                        lost_models.push(model);
                    }
                }
                let lost_recs = ir_models.browse(lost_models.iter().flat_map(|m| m.ids().iter().cloned()).collect::<Vec<Id>>());
                let sorted = lost_recs.sorted(Some("name"), false).await?;
                wizard.set("model_ids", ids_of(&sorted)).await?;
                wizard.set("model_count", Value::Int(sorted.len() as i64)).await?;
            } else {
                wizard.set("model_ids", Value::Bool(false)).await?;
                wizard.set("model_count", Value::Int(0)).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The xml ids of one record, read from the `_get_external_ids()` mapping
/// (`{id: [xmlid, ...]}` keyed by the id as written in the value).
fn external_ids_of(xids_value: &Value, id: &Id) -> Vec<String> {
    let key = match id {
        Id::Db(id) => id.to_string(),
        Id::New(_) => return Vec::new(),
    };
    xids_value
        .get(&key)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

odoo_orm::method! {
    /// `action_uninstall(self)` (base_module_uninstall.py:62).
    async fn action_uninstall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let modules = recs.recs("module_ids").await?;
        Ok(modules.call("button_immediate_uninstall", &[], &Object::new()).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wizard shape: the transient model, its fields and the registered
    /// methods.
    #[test]
    fn test_meta_and_fields() {
        let wizard = BaseModuleUninstall;
        let meta = wizard.meta();
        assert_eq!(meta.name.as_deref(), Some("base.module.uninstall"));
        assert_eq!(meta.description.as_deref(), Some("Module Uninstall"));
        assert!(meta.transient);
        let fields = wizard.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "module_ids",
                "impacted_application_count",
                "impacted_application_ids",
                "impacted_module_count",
                "impacted_module_ids",
                "model_count",
                "model_ids",
            ]
        );
        let module_ids = fields.iter().find(|f| f.name == "module_ids").expect("module_ids");
        assert_eq!(module_ids.comodel(), Some("ir.module.module"));
        assert_eq!(module_ids.required, Some(true));
        assert_eq!(module_ids.readonly, Some(true));
        let computes: Vec<&str> = fields
            .iter()
            .filter_map(|f| f.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name))
            .collect();
        assert_eq!(
            computes,
            vec![
                "_compute_impacted_module_ids",
                "_compute_impacted_module_ids",
                "_compute_impacted_module_ids",
                "_compute_impacted_module_ids",
                "_compute_model_ids",
                "_compute_model_ids",
            ]
        );
    }

    /// `external_ids_of` reads the `_get_external_ids()` mapping shape
    /// (keyed by the id written as a string).
    #[test]
    fn test_external_ids_of() {
        let mut xids = Object::new();
        xids.insert("7".to_string(), v!(["base.foo", "sale.foo"]));
        xids.insert("8".to_string(), v!([]));
        let value = Value::Object(xids);
        assert_eq!(
            external_ids_of(&value, &Id::Db(7)),
            vec!["base.foo".to_string(), "sale.foo".to_string()]
        );
        assert!(external_ids_of(&value, &Id::Db(8)).is_empty());
        assert!(external_ids_of(&value, &Id::Db(9)).is_empty());
    }
}
