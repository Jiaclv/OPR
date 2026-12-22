//! Port of `odoo/addons/base/models/ir_demo.py` (unit base-ir-misc).

#[allow(unused_imports)] // the file convention: start with the odoo prelude
use odoo::prelude::*;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;

/// `ir.demo` (a `models.TransientModel`): the demo-data installation button.
pub struct IrDemo;

impl ModelDef for IrDemo {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.demo").description("Demo").transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("install_demo", install_demo)]
    }
}

method! {
    /// `install_demo(self)` (ir_demo.py:12): load the demo data of every
    /// installed module, then redirect to the backend.
    async fn install_demo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        // Python:
        //     @assert_log_admin_access
        //     def install_demo(self):
        //         import odoo.modules.loading
        //         odoo.modules.loading.force_demo(self.env)
        //         return {'type': 'ir.actions.act_url', 'target': 'self', 'url': '/odoo'}
        // `assert_log_admin_access` lives in ir_module.py and
        // `modules.loading.force_demo` in odoo/modules/loading.py.
        todo!("TODO(port): ir_demo.py:12 uses ir_module.assert_log_admin_access (unit base-ir-module) and modules.loading.force_demo (unit modules-loading)")
    }
}
