//! Port of `odoo/addons/mail/models/ir_qweb.py` (unit mail-mdl-fetchmail):
//! the `ir.qweb` extension adding the
//! `raise_on_forbidden_code_for_model` option — when it is activated, only a
//! whitelist of expressions is allowed for the given model.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;

use super::call_value;

/// `class IrQweb(models.AbstractModel)` (ir_qweb.py:6): a pure extension of
/// `ir.qweb`.
pub struct IrQweb;

impl IrQweb {
    /// `allowed_directives = ("out", "inner-content", "att", "tag-open",
    /// "tag-close")` (ir_qweb.py:15), the class attribute of the Python
    /// class. Only the deferred `_compile_*` bodies read it, hence
    /// `dead_code` until the QWeb compile engine is callable from here.
    #[allow(dead_code)]
    pub const ALLOWED_DIRECTIVES: [&'static str; 5] =
        ["out", "inner-content", "att", "tag-open", "tag-close"];
}

impl ModelDef for IrQweb {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_template_cache_keys", _get_template_cache_keys),
            Method::new("_compile_directive", _compile_directive),
            Method::new("_compile_directive_att", _compile_directive_att),
            Method::new("_compile_expr", _compile_expr),
            Method::new("_compile_directive_out", _compile_directive_out),
            Method::new("_is_expression_allowed", _is_expression_allowed),
        ]
    }
}

odoo_orm::method! {
    /// `_get_template_cache_keys(self)` (ir_qweb.py:23): the context keys a
    /// rendered template's cache depends on, plus the rendering mode.
    pub(super) async fn _get_template_cache_keys(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let Ret::Value(keys) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal(
                "ir.qweb._get_template_cache_keys did not return a value",
            ));
        };
        let mut keys = keys.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        keys.push(v!("raise_on_forbidden_code_for_model"));
        Ok(Ret::Value(Value::from_vec(keys)))
    }
}

odoo_orm::method! {
    /// `_compile_directive(el, compile_context, directive, level)`
    /// (ir_qweb.py:26): refuse the directives outside the whitelist when the
    /// rendering mode forbids them.
    ///
    /// The QWeb compile pipeline of the port (unit base-ir-qweb) is a typed
    /// engine whose element/compile-context arguments cannot travel through
    /// `Value`s, so the override keeps its signature and defers.
    pub(super) async fn _compile_directive(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!(
            "TODO(port): ir_qweb.py:26 the QWeb compile engine (unit base-ir-qweb) does not \
             expose the _compile_directive chain through dynamic calls"
        );
    }
}

odoo_orm::method! {
    /// `_compile_directive_att(el, compile_context, level)` (ir_qweb.py:34):
    /// refuse any other attribute on `t-att` elements in the forbidden-code
    /// rendering mode.
    pub(super) async fn _compile_directive_att(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!(
            "TODO(port): ir_qweb.py:34 the QWeb compile engine (unit base-ir-qweb) does not \
             expose the _compile_directive chain through dynamic calls"
        );
    }
}

odoo_orm::method! {
    /// `_compile_expr(expr, compile_context, raise_on_missing=False)`
    /// (ir_qweb.py:40): refuse the expressions outside the whitelist of the
    /// model of the rendering mode.
    pub(super) async fn _compile_expr(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let expr: String = p.get("expr", String::new())?;
        let _compile_context: Value = p.get("compile_context", Value::Null)?;
        let _raise_on_missing: bool = p.get("raise_on_missing", false)?;
        p.done()?;
        // Python: model = self.env.context.get("raise_on_forbidden_code_for_model")
        let model = recs.env().context().get("raise_on_forbidden_code_for_model").cloned().unwrap_or(Value::Null);
        if model.is_truthy() && !call_value(
            recs,
            "_is_expression_allowed",
            &[Value::from(expr), model],
            &Object::new(),
        ).await?.is_truthy()
        {
            return Err(OdooError::internal(
                "This directive is not allowed for this rendering mode.",
            ));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_compile_directive_out(el, compile_context, level)` (ir_qweb.py:46):
    /// `t-out` accepts neither children nor other attributes in the
    /// forbidden-code rendering mode.
    pub(super) async fn _compile_directive_out(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!(
            "TODO(port): ir_qweb.py:46 the QWeb compile engine (unit base-ir-qweb) does not \
             expose the _compile_directive chain through dynamic calls"
        );
    }
}

odoo_orm::method! {
    /// `_is_expression_allowed(expression, model)` (ir_qweb.py:54): whether
    /// the expression is in the whitelist the given model declares.
    pub(super) async fn _is_expression_allowed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let expression: String = p.get("expression", String::new())?;
        let model: String = p.get("model", String::new())?;
        p.done()?;
        // Python: `return model and expression.strip() in
        // self.env[model].mail_allowed_qweb_expressions()` — a falsy model
        // makes the whole expression falsy
        if model.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let allowed = call_value(
            &recs.env().try_model(&model)?,
            "mail_allowed_qweb_expressions",
            &[],
            &Object::new(),
        )
        .await?;
        let stripped = Value::from(expression.trim());
        let found = allowed
            .as_slice()
            .unwrap_or_default()
            .iter()
            .any(|item| item.py_eq(&stripped));
        Ok(Ret::Value(Value::from(found)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_registration() {
        let meta = IrQweb.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.qweb".to_string()]);
        let methods = IrQweb.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_template_cache_keys",
                "_compile_directive",
                "_compile_directive_att",
                "_compile_expr",
                "_compile_directive_out",
                "_is_expression_allowed",
            ]
        );
    }

    #[test]
    fn test_allowed_directives_class_attribute() {
        assert_eq!(
            IrQweb::ALLOWED_DIRECTIVES,
            ["out", "inner-content", "att", "tag-open", "tag-close"]
        );
    }
}
