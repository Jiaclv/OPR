//! Port of `odoo/addons/base/models/ir_qweb.py` lines 3125-3216 (unit
//! base-ir-qweb-render): the module-level `render` function.
//!
//! `render` renders a qweb template *without database and outside the
//! registry*: the Python version builds a `MockIrQWeb` subclass of `IrQweb`
//! over a `MockRegistry` / `MockEnv` and calls `_render` on it. The Rust port
//! builds the same sandbox out of the ORM structures -- a scratch [`Registry`]
//! holding an `ir.qweb` [`ModelClass`] whose method chains carry the mock
//! overrides first and the engine's `ir.qweb` methods behind them (the
//! Python subclassing order), an [`Environment`] on a detached cursor.
//!
//! Python executes the generated code with `eval`; Rust cannot, so the
//! rendering itself runs on the interpreter of [`super::interpreter`] (same
//! directive order, same text buffer, same compiled expressions through
//! safe_eval). The engine's `_render` (unit base-ir-qweb) stays a `todo!` for
//! the registry-backed renders; the mock overrides `_load` / `_preload_trees`
//! stay `todo!` as well (the loader cannot travel through the `Object`
//! context -- the interpreter carries it), and are unreachable from
//! [`render`].

use std::collections::HashMap;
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
use odoo_tools::safe_eval;

use crate::models::ir_qweb_2::T_CALL_SLOT;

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
/// `(template source, xmlid)` -- trees travel serialized at this boundary
/// (the engine's `_get_template` convention), the interpreter parses them.
pub type LoadFn = Arc<dyn Fn(&str) -> OdooResult<(Value, String)> + Send + Sync>;

/// The `NotImplementedError` of the mock (ir_qweb.py:3178-3185):
/// ``{fields|widgets|assets} are not allowed in this rendering mode. Please
/// use "env['ir.qweb']._render" method``. Shared with the interpreter.
pub(crate) fn mock_mode_error(what: &str) -> OdooError {
    OdooError::internal(format!(
        "{what} are not allowed in this rendering mode. Please use \"env['ir.qweb']._render\" method"
    ))
}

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
        // interpreter of `render` carries the loader and performs the same
        // loads itself; this override stays for the class surface.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb.py:3151 uses self.env.context['load'] (the callable cannot travel through the Object context; the render() interpreter carries the loader)")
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
        todo!("TODO(port): ir_qweb.py:3163 uses self.env.context['load'] (the callable cannot travel through the Object context; the render() interpreter carries the loader)")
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
        Err(mock_mode_error("Fields"))
    }
}

method! {
    /// `MockIrQWeb._get_widget(*args)` -- widgets are not allowed in this
    /// rendering mode.
    async fn mock_get_widget(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Err(mock_mode_error("Widgets"))
    }
}

method! {
    /// `MockIrQWeb._get_asset_nodes(*args)` -- assets are not allowed in this
    /// rendering mode.
    async fn mock_get_asset_nodes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Err(mock_mode_error("Assets"))
    }
}

/// A required argument (`TypeError` when missing, as in Python).
fn required_arg<T: FromValue>(name: &str, value: Option<T>) -> OdooResult<T> {
    value.ok_or_else(|| OdooError::internal(format!("missing required argument: {name}")))
}

/// The `MockIrQWeb` class of [`render`]: the mock overrides chained ahead of
/// the engine's `ir.qweb` methods (part 1, unit base-ir-qweb, and part 2,
/// unit base-ir-qweb-2) -- the Python subclassing order, where the mock wins.
fn mock_ir_qweb_class() -> ModelClass {
    let mut ir_qweb = ModelClass::new("ir.qweb", ModelMeta::new("ir.qweb").abstract_());

    // the chains: name -> mock override first, engine implementations behind
    let mut chains: HashMap<&'static str, Vec<Arc<Method>>> = HashMap::new();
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
        chains.entry(name).or_default().push(Arc::new(method));
    }
    // class MockIrQWeb(IrQweb): the engine's ir.qweb methods
    for method in crate::models::ir_qweb::engine::methods() {
        chains.entry(method.name).or_default().push(Arc::new(method));
    }
    let part2 = crate::models::ir_qweb_2::IrQweb;
    for method in ModelDef::methods(&part2) {
        chains.entry(method.name).or_default().push(Arc::new(method));
    }
    for (name, methods) in chains {
        ir_qweb.methods.insert(name.to_string(), Arc::new(MethodChain(methods.into())));
    }
    ir_qweb
}

/// Port of `render(template_name, values, load, **options)` (ir_qweb.py:3125):
/// rendering of a qweb template without database and outside the registry.
/// (Widget, field, or asset rendering is not implemented.)
///
/// * `template_name`: template identifier;
/// * `values`: template values to be used for rendering;
/// * `load`: function like `load(template_name)` which returns a tuple
///   `(template source, xmlid)` from the given template name (from initial
///   rendering or template `t-call`);
/// * `options`: used to compile the template.
///
/// Returns the rendered bytes marked as markup-safe (a `String` in the port --
/// the Python `Markup` marker is the caller's business). The interpreter is
/// synchronous; the function is async for the `_prepare_environment` chain
/// call (and the async callers), with nothing awaited beyond it.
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
    registry.models.insert("ir.qweb".to_string(), Arc::new(mock_ir_qweb_class()));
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

    // renderer._render(template_name, values, load=load, minimal_qcontext=True,
    //     **options) -- the `_render` preamble (ir_qweb.py:739-759):
    let mut values = values;
    if values.contains_key(T_CALL_SLOT) {
        // _logger.warning of the Python module (logger `odoo.addons.base.models.ir_qweb`)
        odoo::logging::Logger::new("odoo.addons.base.models.ir_qweb").warning(
            "values[0] should be unset when call the _render method and only set into the template.",
        );
        values.shift_remove(T_CALL_SLOT);
    }

    // irQweb = self.with_context(**options)._prepare_environment(values):
    // the mock override wins over the engine method (chain order), it sets
    // `true`/`false` only -- `minimal_qcontext=True` of `render` skips the
    // other defaults.
    let irqweb = renderer.with_context(options);
    let prepared = irqweb
        .call("_prepare_environment", &[Value::Object(values.clone())], &Object::new())
        .await?;
    let Ret::Value(Value::Object(values)) = prepared else {
        return Err(OdooError::internal(
            "MockIrQWeb._prepare_environment must return the values dict",
        ));
    };

    // irQweb = irQweb.with_context(_qweb_error_path_xml=[None, None, None])
    // and _prepare_environment's `context = {'dev_mode': 'qweb' in dev_mode}`
    // (`dev_mode` stays False: the interpreter flags come from the context the
    // caller built, `_qweb_error_path_xml` is only debug state)
    let preserve_comments =
        irqweb.env().context().get("preserve_comments").map(|v| v.is_truthy()).unwrap_or(false);

    safe_eval::check_values(Some(&values))?;

    // root_values = frozendict(values.copy()); process = {...}
    let root_values = values.clone();
    let mut interpreter =
        super::interpreter::Interpreter::new(&load, root_values, false, preserve_comments);

    // return Markup(''.join(iterator))
    let html = interpreter.render_template(&template_name, values)?;
    Ok(Value::from(html))
}
