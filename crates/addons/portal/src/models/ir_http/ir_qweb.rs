//! Port of `odoo/addons/portal/models/ir_qweb.py` (unit portal-mdl-ir_http):
//! the `ir.qweb` extension feeding the portal layout rendering values.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class IrQweb(models.AbstractModel)`, `_inherit = "ir.qweb"`
/// (ir_qweb.py:8).
pub struct IrQweb;

impl ModelDef for IrQweb {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb"]).abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_prepare_environment", _prepare_environment)]
    }
}

odoo_orm::method! {
    /// `_prepare_environment(self, values)` (ir_qweb.py:11): Returns ir.qweb
    /// with context and update values with portal specific value (required to
    /// render portal layout template).
    async fn _prepare_environment(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut values: Object = p.get("values", Object::new())?;
        p.done()?;
        // irQweb = super()._prepare_environment(values)
        let ir_qweb = match cx.call_super(recs, args, kwargs).await? {
            Ret::Records(ir_qweb) => ir_qweb,
            _ => return Err(OdooError::internal(
                "ir.qweb._prepare_environment() did not return a recordset",
            )),
        };
        // if not irQweb.env.context.get('minimal_qcontext'):
        if !ir_qweb.env().context().get("minimal_qcontext").is_some_and(Value::is_truthy) {
            // values.update(
            //     is_html_empty=is_html_empty,
            //     frontend_languages=lazy(irQweb.env['res.lang']._get_frontend))
            // -- callables cannot cross the `Value` dict; the entries go
            // through [`update_callable_values`].
            update_callable_values(&mut values)?;
            // for key in irQweb.env.context:
            //     values.setdefault(key, irQweb.env.context[key])
            for (key, value) in ir_qweb.env().context() {
                values.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        // Python mutates the caller's `values` dict in place; through the
        // port's dynamic call the mutated copy stays local (the recordset is
        // the only thing that crosses back) -- see the status file.
        let _ = values;
        Ok(Ret::Records(ir_qweb))
    }
}

/// The `values.update(is_html_empty=..., frontend_languages=lazy(...))` of
/// ir_qweb.py:19-21: the QWeb helpers cannot cross the `Value` boundary of a
/// dynamic call, so the two entries keep a `todo!()`.
fn update_callable_values(_values: &mut Object) -> OdooResult<()> {
    todo!("TODO(port): ir_qweb.py:19 values.update(is_html_empty=odoo.tools.is_html_empty, frontend_languages=lazy(env['res.lang']._get_frontend)) -- callables cannot cross the Value boundary (the ir.qweb render-values convention)")
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(IrQweb)]
}
