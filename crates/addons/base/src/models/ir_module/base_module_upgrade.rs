//! Port of `odoo/addons/base/wizard/base_module_upgrade.py` (unit
//! base-ir-module).

use odoo_orm::addon::ModelDef;
use odoo_orm::prelude::*;

use super::RetExt;

/// `BaseModuleUpgrade(models.TransientModel)`: `_name = 'base.module.upgrade'`.
pub struct BaseModuleUpgrade;

impl ModelDef for BaseModuleUpgrade {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.module.upgrade")
            .description("Upgrade Module")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::text("module_info")
            .string("Apps to Update")
            .readonly(true)
            .default("_default_module_info")]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_module_list", get_module_list).model(),
            Method::new("_default_module_info", _default_module_info).model(),
            Method::new("get_view", get_view).model(),
            Method::new("upgrade_module_cancel", upgrade_module_cancel),
            Method::new("upgrade_module", upgrade_module),
            Method::new("config", config),
        ]
    }
}

odoo_orm::method! {
    /// `get_module_list(self)` (base_module_upgrade.py:13, `@api.model`).
    async fn get_module_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let states = v!(["to upgrade", "to remove", "to install"]);
        let found = recs
            .model("ir.module.module")
            .search(&v!([v!(["state", "in", states])]), 0, None, None)
            .await?;
        Ok(Ret::Records(found))
    }
}

odoo_orm::method! {
    /// `_default_module_info(self)` (base_module_upgrade.py:18, `@api.model`):
    /// the default of the `module_info` field.
    async fn _default_module_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: "\n".join("%s: %s" % (mod.name, mod.state) for mod in self.get_module_list())
        let list = recs.call("get_module_list", &[], &Object::new()).await?;
        let Ret::Records(list) = list else {
            return Err(OdooError::internal("get_module_list() did not return a recordset"));
        };
        let mut lines = Vec::new();
        for module in list.iter() {
            let name = module.get("name").await?.to_string();
            let state = module.get("state").await?.to_string();
            lines.push(format!("{name}: {state}"));
        }
        Ok(Ret::Value(Value::from(lines.join("\n"))))
    }
}

odoo_orm::method! {
    /// `get_view(self, view_id=None, view_type='form', **options)`
    /// (base_module_upgrade.py:24, `@api.model`): when there is nothing left
    /// to upgrade, replace the form with the "Upgrade Completed" one.
    async fn get_view(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _view_id: Option<i64> = p.opt("view_id")?;
        let view_type: String = p.get("view_type", "form".to_string())?;
        let _options = p.remaining();
        let res = cx.call_super(recs, args, kwargs).await?;
        let mut res = res.into_value()?;
        if view_type != "form" {
            return Ok(Ret::Value(res));
        }

        let list = recs.call("get_module_list", &[], &Object::new()).await?;
        let Ret::Records(list) = list else {
            return Err(OdooError::internal("get_module_list() did not return a recordset"));
        };
        if list.is_empty() {
            if let Some(result) = res.as_object_mut() {
                result.insert("arch".to_string(), v!("<form string=\"Upgrade Completed\">\n                                <separator string=\"Upgrade Completed\" colspan=\"4\"/>\n                                <footer>\n                                    <button name=\"config\" string=\"Start Configuration\" type=\"object\" class=\"btn-primary\" data-hotkey=\"q\"/>\n                                    <button special=\"cancel\" data-hotkey=\"x\" string=\"Close\" class=\"btn-secondary\"/>\n                                </footer>\n                             </form>"));
            }
        }

        Ok(Ret::Value(res))
    }
}

odoo_orm::method! {
    /// `upgrade_module_cancel(self)` (base_module_upgrade.py:40).
    async fn upgrade_module_cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let module_model = recs.model("ir.module.module");
        let to_install = module_model
            .search(&v!([v!(["state", "in", v!(["to upgrade", "to remove"])])]), 0, None, None)
            .await?;
        to_install.write(vals! {"state": "installed"}).await?;
        let to_uninstall = module_model
            .search(&v!([v!(["state", "=", "to install"])]), 0, None, None)
            .await?;
        to_uninstall.write(vals! {"state": "uninstalled"}).await?;
        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

odoo_orm::method! {
    /// `upgrade_module(self)` (base_module_upgrade.py:48).
    async fn upgrade_module(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let module_model = recs.model("ir.module.module");

        // install/upgrade: double-check preconditions
        let mods = module_model
            .search(&v!([v!(["state", "in", v!(["to upgrade", "to install"])])]), 0, None, None)
            .await?;
        if !mods.is_empty() {
            let query = " SELECT d.name \
                       \n FROM ir_module_module m \
                       \n JOIN ir_module_module_dependency d ON (m.id = d.module_id) \
                       \n LEFT JOIN ir_module_module m2 ON (d.name = m2.name) \
                       \n WHERE m.id = any(%s) and (m2.state IS NULL or m2.state = %s) ";
            let cr = recs.env().cr();
            let ids = Value::from_vec(mods.ids().iter().map(Id::to_value).collect::<Vec<_>>());
            cr.execute(query, &[ids, v!("uninstalled")]).await?;
            let unmet_packages: Vec<String> = cr
                .fetchall()
                .await?
                .iter()
                .filter_map(|row| row.first().and_then(Value::as_str).map(str::to_string))
                .collect();
            if !unmet_packages.is_empty() {
                return Err(OdooError::user(format!(
                    "The following modules are not installed or unknown: \n\n{}",
                    unmet_packages.join("\n"),
                )));
            }
        }

        // terminate transaction before re-creating cursor below
        // Python: odoo.modules.registry.Registry.new(self.env.cr.dbname,
        // update_module=True) -- the port's `new_registry` derives
        // update_module from the module states in the database (see the
        // status file of the unit).
        let cr = recs.env().cr();
        cr.commit().await?;
        odoo_orm::registry::Registry::new_registry(
            cr.dbname().to_string(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
            15,
        )
        .await?;
        cr.rollback().await?;

        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

odoo_orm::method! {
    /// `config(self)` (base_module_upgrade.py:71).
    async fn config(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // pylint: disable=next-method-called
        Ok(recs.model("res.config").call("next", &[], &Object::new()).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wizard shape: the transient model, its single field and the
    /// registered methods.
    #[test]
    fn test_meta_and_fields() {
        let wizard = BaseModuleUpgrade;
        let meta = wizard.meta();
        assert_eq!(meta.name.as_deref(), Some("base.module.upgrade"));
        assert!(meta.transient);
        let fields = wizard.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["module_info"]);
        let methods = wizard.methods();
        let method_names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            method_names,
            vec![
                "get_module_list",
                "_default_module_info",
                "get_view",
                "upgrade_module_cancel",
                "upgrade_module",
                "config",
            ]
        );
        // get_module_list and get_view are @api.model
        for name in ["get_module_list", "_default_module_info", "get_view"] {
            let method = methods.iter().find(|m| m.name == name).expect(name);
            assert!(method.flags.model, "{name} is a model method");
        }
    }
}
