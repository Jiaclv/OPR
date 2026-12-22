//! Port of `odoo/addons/base/wizard/base_module_update.py` (unit
//! base-ir-module).

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::SelectionSpec;
use odoo_orm::prelude::*;

use super::RetExt;

/// `BaseModuleUpdate(models.TransientModel)`: `_name = 'base.module.update'`.
pub struct BaseModuleUpdate;

impl ModelDef for BaseModuleUpdate {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.module.update")
            .description("Update Module")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::integer("updated")
                .string("Number of modules updated")
                .readonly(true),
            FieldDef::integer("added")
                .string("Number of modules added")
                .readonly(true),
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![
                    ("init".to_string(), "init".to_string()),
                    ("done".to_string(), "done".to_string()),
                ]),
            )
            .string("Status")
            .readonly(true)
            .default(v!("init")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("update_module", update_module), Method::new("action_module_open", action_module_open)]
    }
}

odoo_orm::method! {
    /// `update_module(self)` (base_module_update.py:12).
    async fn update_module(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // updated, added = self.env['ir.module.module'].update_list()
        let res = recs
            .model("ir.module.module")
            .call("update_list", &[], &Object::new())
            .await?
            .into_value()?;
        let updated = res.idx(0).and_then(Value::as_i64).unwrap_or(0);
        let added = res.idx(1).and_then(Value::as_i64).unwrap_or(0);
        // Only load uninstalled modules' terms for the admin users' languages.
        // If an admin user changes languages, they can trigger `update_list` to load the missing terms.
        // langs = self.env.ref('base.group_system').all_user_ids.mapped('lang')
        let group_system = recs
            .env()
            .ref_("base.group_system", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID base.group_system."))?;
        let langs = group_system.recs("all_user_ids").await?.mapped("lang").await?;
        recs
            .model("ir.module.module")
            .call("_load_non_installed_modules_manifest_terms", &[Value::from_vec(langs)], &Object::new())
            .await?;
        recs.write(vals! {"updated": updated, "added": added, "state": "done"}).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_module_open(self)` (base_module_update.py:21).
    async fn action_module_open(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!({
            "domain": "[]",
            "name": "Modules",
            "view_mode": "list,form",
            "res_model": "ir.module.module",
            "view_id": false,
            "type": "ir.actions.act_window",
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wizard shape: a TransientModel with the three fields.
    #[test]
    fn test_meta_and_fields() {
        let wizard = BaseModuleUpdate;
        let meta = wizard.meta();
        assert_eq!(meta.name.as_deref(), Some("base.module.update"));
        assert_eq!(meta.description.as_deref(), Some("Update Module"));
        assert!(meta.transient);
        let fields = wizard.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["updated", "added", "state"]);
        let state = fields.iter().find(|f| f.name == "state").expect("state");
        assert!(matches!(
            state.default,
            Some(odoo_orm::fields::MethodSpec::Static(ref value)) if value.as_str() == Some("init")
        ));
    }
}
