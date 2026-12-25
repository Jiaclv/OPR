//! Port of `odoo/addons/html_editor/models/ir_http.py` (unit
//! html_editor-mdl-diff_utils): the editor context the http layer seeds into
//! the request environment.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `CONTEXT_KEYS` (ir_http.py:4): the query-string flags of the website
/// editor.
pub const CONTEXT_KEYS: &[&str] = &["editable", "edit_translations", "translatable"];

/// `ir.http` extension (`models.AbstractModel`, `_inherit = "ir.http"`).
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.http"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @classmethod
            Method::new("_get_editor_context", _get_editor_context).model(),
            // @classmethod
            Method::new("_pre_dispatch", _pre_dispatch).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@classmethod _get_editor_context(cls)` (ir_http.py:11): check for
    /// ?editable and stuff in the query-string.
    ///
    /// A key of [`CONTEXT_KEYS`] found in the query-string (and not already in
    /// the environment context) becomes a `True` context entry. The current
    /// request is read through `odoo_http::root` like the ported controllers
    /// do; the Python reads `request.httprequest.args` and
    /// `request.env.context`.
    async fn _get_editor_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::Object(editor_context()?)))
    }
}

/// The body of `_get_editor_context` (shared with `_pre_dispatch`).
fn editor_context() -> OdooResult<Object> {
    let Some(request) = odoo_http::root::request_opt() else {
        // like the Python: `request` of odoo.http — the hooks only run inside
        // a request
        return Err(OdooError::internal("no request bound (ir.http._get_editor_context)"));
    };
    let http_args = request.http_args();
    let env = request.env()?;
    let mut context = Object::new();
    for key in CONTEXT_KEYS {
        if http_args.contains_key(*key) && !env.context().contains_key(*key) {
            context.insert(key.to_string(), Value::Bool(true));
        }
    }
    Ok(context)
}

odoo_orm::method! {
    /// `@classmethod _pre_dispatch(cls, rule, args)` (ir_http.py:20): seed the
    /// editor context into the request environment after the base hook.
    ///
    /// The port keeps the `rule` / `args` values opaque (the routing data they
    /// carry crosses as values; the base implementation reads the typed
    /// `MatchedRoute` from the request — see the base-ir-http unit) and
    /// forwards them to `super()._pre_dispatch(rule, args)` unchanged.
    async fn _pre_dispatch(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _rule: Value = p.get("rule", Value::Object(Object::new()))?;
        let _path_args: Value = p.get("args", Value::Object(Object::new()))?;
        p.done()?;

        // super()._pre_dispatch(rule, args)
        cx.call_super(recs, args, kwargs).await?;
        // ctx = cls._get_editor_context()
        let context = editor_context()?;
        // request.update_context(**ctx)
        if let Some(request) = odoo_http::root::request_opt() {
            request.update_context(context)?;
        }
        Ok(Ret::None)
    }
}

/// The classes of this Python file, for `models::all()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(IrHttp)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `CONTEXT_KEYS` keeps the Python list.
    #[test]
    fn test_context_keys() {
        assert_eq!(
            CONTEXT_KEYS,
            &["editable", "edit_translations", "translatable"]
        );
    }

    /// The registration: both methods are classmethods (`@api.model` in the
    /// port), the extension is a pure `_inherit`.
    #[test]
    fn test_registration() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.http".to_string()]);
        assert!(meta.abstract_);
        let methods = IrHttp.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_get_editor_context", "_pre_dispatch"]);
        for method in &methods {
            assert!(method.flags.model, "{} is a classmethod", method.name);
        }
    }
}
