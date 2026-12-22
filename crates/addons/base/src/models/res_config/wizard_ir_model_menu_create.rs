//! Port of `odoo/addons/base/wizard/wizard_ir_model_menu_create.py` (unit
//! base-res-config).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `wizard.ir.model.menu.create` (a `models.TransientModel`).
pub struct WizardIrModelMenuCreate;

impl ModelDef for WizardIrModelMenuCreate {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("wizard.ir.model.menu.create")
            .transient()
            .description("Create Menu Wizard")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("menu_id", "ir.ui.menu")
                .string("Parent Menu")
                .required(true)
                .ondelete("cascade"),
            FieldDef::char("name").string("Menu Name").required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("menu_create", menu_create)]
    }
}

odoo_orm::method! {
    /// `menu_create()` (wizard_ir_model_menu_create.py:11): create an action
    /// and a menu item for the model whose id is in the context.
    async fn menu_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for menu in recs.iter() {
            // Python: `self.env['ir.model'].browse(self.env.context.get('model_id'))`
            // -- a falsy id browses to an empty recordset
            let model_id = menu.env().context().opt::<i64>("model_id")?.unwrap_or(0);
            let ids = if model_id != 0 { vec![Id::Db(model_id)] } else { Vec::new() };
            let model = menu.model("ir.model").browse(ids);
            let model_name = model.get("model").await?;
            let action_vals = vals! {
                "name": menu.get("name").await?,
                "res_model": model_name,
                "view_mode": "list,form",
            };
            let actions = menu.model("ir.actions.act_window").create(vec![action_vals]).await?;
            let action_id = actions.int_ids()?.first().copied().unwrap_or(0);
            // Python: `'parent_id': menu.menu_id.id`
            let menu_id_recs = menu.recs("menu_id").await?;
            let parent_id = match menu_id_recs.ids().first() {
                Some(id) => id.to_value(),
                None => v!(false),
            };
            menu.model("ir.ui.menu")
                .create(vec![vals! {
                    "name": menu.get("name").await?,
                    "parent_id": parent_id,
                    "action": format!("ir.actions.act_window,{action_id}"),
                }])
                .await?;
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window_close",
        })))
    }
}

/// The model classes of this Python file, for `res_config::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(WizardIrModelMenuCreate)]
}
