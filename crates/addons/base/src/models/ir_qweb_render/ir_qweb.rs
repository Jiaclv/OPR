//! Port of `odoo/addons/base/models/ir_qweb.py` lines 3125-3216 (unit
//! base-ir-qweb-render): the module-level `render` function.
//!
//! `render` renders a qweb template *without database and outside the
//! registry*: the Python version builds a `MockIrQWeb` subclass of `IrQweb`
//! over a `MockRegistry` / `MockEnv` and calls `_render` on it. The Rust port
//! builds the same sandbox out of the ORM structures -- a scratch [`Registry`]
//! holding an `ir.qweb` [`ModelClass`] whose method chains start with the
//! mock overrides, an [`Environment`] on a detached cursor -- and the final
//! `renderer._render(...)` call is a `todo!()` for the integrator: the QWeb
//! engine itself lives in the units `base-ir-qweb` / `base-ir-qweb-2`, and a
//! unit may not call another unit's methods. See "For the integrator" in
//! `porting/status/base-ir-qweb-render.md` for the exact wiring.
//!
//! STATUS: partial -- the engine call and the two loader-backed mock methods
//! are `todo!()` at their call site.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;

/// The model classes of this file: the Python file defines no model class --
/// `render` is a module-level function. The port still registers the pure
/// `ir.qweb` extension so the unit's contribution is visible in the registry
/// (no method is attached to the real `ir.qweb`: the mock overrides below are
/// local to [`render`], exactly like the Python `MockIrQWeb` class).
pub struct IrQwebRender;

impl ModelDef for IrQwebRender {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb"])
    }
}

/// The classes of this unit file (the pure `ir.qweb` extension; `render` is a
/// module-level function in the Python source, not a model method).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrQwebRender)]
}

/// The loader passed to [`render`]: `load(template_name)` returns the tuple
/// `(etree, xmlid)` -- the tree representation is the one the QWeb engine
/// (`_render`, unit base-ir-qweb) uses.
pub type LoadFn = Arc<dyn Fn(&str) -> OdooResult<(Value, String)> + Send + Sync>;

method! {
    /// `MockIrQWeb._get_template_info(id_or_xmlid)`:
    /// `defaultdict(lambda: None, id=id_or_xmlid)`.
    async fn mock_get_template_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let id_or_xmlid: Value = required_arg("id_or_xmlid", p.opt("id_or_xmlid")?)?;
        p.done()?;
        let _ = recs;
        Ok(Value::Object(vals!({"id": id_or_xmlid})).into())
    }
}

method! {
    /// `MockIrQWeb._preload_trees(refs)` -- loads every ref through the
    /// `load` callable of the mock environment context.
    async fn mock_preload_trees(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: values[ref] = values[vid] = {'tree': tree,
        //     'template': etree.tostring(tree, encoding='unicode'),
        //     'xmlid': vid, 'ref': None}
        // with `tree, vid = self.env.context['load'](ref)` -- a callable
        // cannot travel through the `Object` context of the port, so the
        // loader protocol is left to the engine wiring.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb.py:3151 uses self.env.context['load'] (unit base-ir-qweb: the engine must define how the render() loader reaches the mock methods)")
    }
}

method! {
    /// `MockIrQWeb._load(ref)` -- load the template referenced by ``ref``:
    /// returns `(self.env.context['load'](ref))`.
    async fn mock_load(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Same loader protocol gap as `_preload_trees`.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb.py:3163 uses self.env.context['load'] (unit base-ir-qweb: the engine must define how the render() loader reaches the mock methods)")
    }
}

method! {
    /// `MockIrQWeb._prepare_environment(values)` -- sets the ``true``/``false``
    /// qweb values and returns the renderer itself.
    async fn mock_prepare_environment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Value = required_arg("values", p.opt("values")?)?;
        p.done()?;
        let _ = recs;
        let mut values = match values {
            Value::Object(values) => values,
            _ => Object::new(),
        };
        values.insert("true".to_string(), Value::Bool(true));
        values.insert("false".to_string(), Value::Bool(false));
        Ok(Value::Object(values).into())
    }
}

method! {
    /// `MockIrQWeb._get_field(*args)` -- fields are not allowed in this
    /// rendering mode.
    async fn mock_get_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Err(OdooError::internal(
            "Fields are not allowed in this rendering mode. Please use \"env['ir.qweb']._render\" method",
        ))
    }
}

method! {
    /// `MockIrQWeb._get_widget(*args)` -- widgets are not allowed in this
    /// rendering mode.
    async fn mock_get_widget(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Err(OdooError::internal(
            "Widgets are not allowed in this rendering mode. Please use \"env['ir.qweb']._render\" method",
        ))
    }
}

method! {
    /// `MockIrQWeb._get_asset_nodes(*args)` -- assets are not allowed in this
    /// rendering mode.
    async fn mock_get_asset_nodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Err(OdooError::internal(
            "Assets are not allowed in this rendering mode. Please use \"env['ir.qweb']._render\" method",
        ))
    }
}

/// A required argument (`TypeError` when missing, as in Python).
fn required_arg<T: FromValue>(name: &str, value: Option<T>) -> OdooResult<T> {
    value.ok_or_else(|| OdooError::internal(format!("missing required argument: {name}")))
}

/// Port of `render(template_name, values, load, **options)` (ir_qweb.py:3125):
/// rendering of a qweb template without database and outside the registry.
/// (Widget, field, or asset rendering is not implemented.)
///
/// * `template_name`: template identifier;
/// * `values`: template values to be used for rendering;
/// * `load`: function like `load(template_name)` which returns a tuple
///   `(etree, xmlid)` from the given template name (from initial rendering or
///   template `t-call`);
/// * `options`: used to compile the template.
///
/// Returns the rendered bytes marked as markup-safe (a `String` in the port --
/// the Python `Markup` marker is the caller's business).
///
/// NOTE(integrator): the mock sandbox below mirrors `MockRegistry` /
/// `MockIrQWeb` / `MockCr` / `MockTransaction` / `MockEnv`; the final
/// `renderer._render(...)` needs the QWeb engine (unit base-ir-qweb /
/// base-ir-qweb-2) composed into the mock `ir.qweb` class -- see the `todo!`
/// at the end of this function for the exact steps.
pub async fn render(
    template_name: Value,
    values: Object,
    load: LoadFn,
    options: Object,
) -> OdooResult<Value> {
    // class MockRegistry: db_name = None, _template_code__ = LRU(...)
    // (the Registry's ormcache layers are created from _REGISTRY_CACHES like
    // the Python MockTransaction's ormcaches__)
    let mut registry = Registry::init("", Vec::new());

    // class MockIrQWeb(IrQWeb): the mock overrides, chained ahead of the
    // engine's methods (the integrator appends the engine's ir.qweb methods
    // -- `_render`, `_render_iterall`, `_compile`, ... -- after these).
    let mut ir_qweb = ModelClass::new("ir.qweb", ModelMeta::new("ir.qweb").abstract_());
    let mock_methods: [(&'static str, Method); 7] = [
        ("_get_template_info", Method::new("_get_template_info", mock_get_template_info)),
        ("_preload_trees", Method::new("_preload_trees", mock_preload_trees)),
        ("_load", Method::new("_load", mock_load)),
        ("_prepare_environment", Method::new("_prepare_environment", mock_prepare_environment)),
        ("_get_field", Method::new("_get_field", mock_get_field)),
        ("_get_widget", Method::new("_get_widget", mock_get_widget)),
        ("_get_asset_nodes", Method::new("_get_asset_nodes", mock_get_asset_nodes)),
    ];
    for (name, method) in mock_methods {
        ir_qweb.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
    }
    registry.models.insert("ir.qweb".to_string(), Arc::new(ir_qweb));
    let registry = Arc::new(registry);

    // class MockCr / MockTransaction / MockEnv: an environment on a detached
    // cursor (no connection), superuser, empty context -- `MockEnv.context`.
    let env = Environment::new(
        odoo::sql_db::Cursor::detached(""),
        SUPERUSER_ID,
        Object::new(),
        true,
        Arc::clone(&registry),
    )?;

    // renderer = MockIrQWeb(MockEnv(), tuple(), tuple())
    let renderer: Records = env.model("ir.qweb");

    // return renderer._render(template_name, values, load=load,
    //     minimal_qcontext=True, **options)
    let _ = (&renderer, &template_name, &values, &load, &options);
    todo!(
        "TODO(port): ir_qweb.py:3216 uses ir.qweb._render (unit base-ir-qweb): compose the engine's \
         ir.qweb methods into the mock class above (loader through the env context), then call \
         renderer._render(template_name, values, load=load, minimal_qcontext=True, **options)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noop_loader() -> LoadFn {
        Arc::new(|_template_name: &str| Ok((Value::Null, String::new())))
    }

    /// Minimal `block_on` for the test futures (the unit crate has no async
    /// runtime in its dependency list).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        use std::sync::Arc as StdArc;
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWaker;
        impl Wake for NoopWaker {
            fn wake(self: StdArc<Self>) {}
        }
        let waker = Waker::from(StdArc::new(NoopWaker));
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    #[test]
    #[should_panic(expected = "TODO(port): ir_qweb.py:3216")]
    fn test_render_reaches_the_engine_todo() {
        // The sandbox builds fine; the engine call is the documented gap.
        block_on(async {
            let _ = render(v!("abc"), vals!({"vv": 42}), noop_loader(), Object::new()).await;
        });
    }
}
