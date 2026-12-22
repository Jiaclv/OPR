//! Port of `odoo/addons/base/models/ir_demo_failure.py` (unit base-ir-misc).

use odoo::prelude::*;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// IrDemo_Failure (ir_demo_failure.py:4-12)
// ---------------------------------------------------------------------------

/// `ir.demo_failure` (a `models.TransientModel`): stores modules for which we
/// could not install demo data. The struct keeps the Python class name.
#[allow(non_camel_case_types)]
pub struct IrDemo_Failure;

impl ModelDef for IrDemo_Failure {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.demo_failure").description("Demo failure").transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("module_id", "ir.module.module").required(true).string("Module"),
            FieldDef::char("error").string("Error"),
            FieldDef::many2one("wizard_id", "ir.demo_failure.wizard"),
        ]
    }
}

// ---------------------------------------------------------------------------
// IrDemo_FailureWizard (ir_demo_failure.py:15-32)
// ---------------------------------------------------------------------------

/// `ir.demo_failure.wizard` (a `models.TransientModel`): the dialog listing
/// the demo installation failures. The struct keeps the Python class name.
#[allow(non_camel_case_types)]
pub struct IrDemo_FailureWizard;

impl ModelDef for IrDemo_FailureWizard {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.demo_failure.wizard")
            .description("Demo Failure wizard")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::one2many("failure_ids", "ir.demo_failure", "wizard_id")
                .readonly(true)
                .string("Demo Installation Failures"),
            FieldDef::integer("failures_count").compute("_compute_failures_count"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_failures_count", _compute_failures_count).depends(&["failure_ids"]),
            Method::new("done", done),
        ]
    }
}

method! {
    /// `_compute_failures_count(self)` (ir_demo_failure.py:26).
    async fn _compute_failures_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for r in recs.iter() {
            let failures_count = r.recs("failure_ids").await?.len();
            r.set("failures_count", failures_count).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `done(self)` (ir_demo_failure.py:30): the wizard closes with the next
    /// step of the module loading.
    async fn done(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: return self.env['ir.module.module'].next()
        recs.model("ir.module.module").call("next", &[], &Object::new()).await
    }
}
