//! Port of `odoo/addons/mail/models/ir_ui_view.py` (unit
//! mail-mdl-ir_ui_menu): the `IrUiView` extension of `ir.ui.view`.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldArgs, FieldDef};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class IrUiView(models.Model)` (ir_ui_view.py:5): `_inherit = 'ir.ui.view'`.
pub struct IrUiView;

impl ModelDef for IrUiView {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.ui.view"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // type = fields.Selection(selection_add=[('activity', 'Activity')])
            // — the extension only carries the `selection_add`; the selection
            // itself comes from the base definition (the composition keeps it,
            // then applies the add).
            selection_add_only("type", vec![("activity".to_string(), Some("Activity".to_string()))]),
            // technical_usage = fields.Selection(selection_add=[("mail_post_source",
            // "Message Post Source")])
            selection_add_only(
                "technical_usage",
                vec![("mail_post_source".to_string(), Some("Message Post Source".to_string()))],
            ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_is_qweb_based_view", _is_qweb_based_view),
            Method::new("_get_view_info", _get_view_info),
        ]
    }
}

/// A `Selection` extension field that only redeclares `selection_add` (the
/// base definition provides the selection list; `FieldDef::selection` always
/// sets one, so the slot is cleared after construction).
fn selection_add_only(name: &str, selection_add: Vec<(String, Option<String>)>) -> FieldDef {
    let mut field = FieldDef::selection(name, odoo_orm::fields::SelectionSpec::Static(Vec::new()));
    field.args = FieldArgs::Selection {
        selection: None, // the base definition provides the list
        selection_add: Some(selection_add),
        order_by_key: None,
        validate: None,
        ondelete: None,
    };
    field
}

method! {
    /// `_is_qweb_based_view(view_type)` (ir_ui_view.py:11): the `activity`
    /// view type is qweb based, like the base ones.
    pub async fn _is_qweb_based_view(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_type: String = p.get("view_type", String::new())?;
        p.done()?;
        // return view_type == "activity" or super()._is_qweb_based_view(view_type)
        if view_type == "activity" {
            return Ok(Ret::Value(v!(true)));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_view_info(self)` (ir_ui_view.py:14): the view-type info of the
    /// base plus the `activity` entry.
    pub async fn _get_view_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // return {'activity': {'icon': 'schedule'}} | super()._get_view_info()
        let super_info = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value.as_object().cloned().ok_or_else(|| {
                OdooError::internal("ir.ui.view._get_view_info did not return a dict")
            })?,
            _ => {
                return Err(OdooError::internal(
                    "ir.ui.view._get_view_info did not return a value",
                ))
            }
        };
        // the dict union: the right operand (the super info) wins on conflicts
        let mut info = odoo::value::Object::new();
        info.insert("activity".to_string(), v!({"icon": "schedule"}));
        for (key, value) in super_info {
            info.insert(key, value);
        }
        Ok(Ret::Value(Value::Object(info)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = IrUiView;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.ui.view".to_string()]);
    }

    #[test]
    fn test_fields_carry_only_the_selection_add() {
        let fields = IrUiView.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["type", "technical_usage"]);
        for field in &fields {
            let FieldArgs::Selection { selection, selection_add, .. } = &field.args else {
                panic!("{} is a Selection", field.name);
            };
            assert!(selection.is_none(), "{}: the selection comes from the base definition", field.name);
            assert!(selection_add.is_some(), "{}: the extension carries selection_add", field.name);
        }
        let FieldArgs::Selection { selection_add: Some(add), .. } = &fields[0].args else {
            panic!("type is a Selection");
        };
        assert_eq!(add, &[("activity".to_string(), Some("Activity".to_string()))]);
        let FieldArgs::Selection { selection_add: Some(add), .. } = &fields[1].args else {
            panic!("technical_usage is a Selection");
        };
        assert_eq!(
            add,
            &[("mail_post_source".to_string(), Some("Message Post Source".to_string()))]
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = IrUiView.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_is_qweb_based_view", "_get_view_info"]);
    }

    /// `_get_view_info` (ir_ui_view.py:14): the union puts the mail entry in
    /// and lets the super info win on conflicts.
    #[tokio::test]
    async fn test_get_view_info_unions_the_super_info() {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::{MethodChain, ModelClass};
        use odoo_orm::registry::Registry;
        use std::sync::Arc;

        // The base implementation standing for `ir.ui.view._get_view_info`.
        method! {
            async fn base_get_view_info(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Value(v!({
                    "list": v!({"icon": "th-list"}),
                    // the super info wins on the 'activity' key (dict `a | b`)
                    "activity": v!({"icon": "overridden"}),
                })))
            }
        }

        let mut class = ModelClass::new("ir.ui.view", ModelMeta::new("ir.ui.view"));
        class.fields.insert("id".to_string(), FieldDef::id());
        for method in odoo_orm::models::base_model_methods() {
            let name = method.name.to_string();
            let entry = class
                .methods
                .entry(name)
                .or_insert_with(|| Arc::new(MethodChain::from_methods(Vec::new())));
            let mut methods = vec![method];
            methods.extend(entry.0.iter().map(|m| (**m).clone()));
            *entry = Arc::new(MethodChain::from_methods(methods));
        }
        // the `_get_view_info` chain, most-derived first: the mail extension,
        // then the base implementation
        class.methods.insert(
            "_get_view_info".to_string(),
            Arc::new(MethodChain::from_methods(vec![
                Method::new("_get_view_info", _get_view_info),
                Method::new("_get_view_info", base_get_view_info),
            ])),
        );
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("ir.ui.view", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));
        let recs = env.model("ir.ui.view");

        let Ret::Value(info) = recs.call("_get_view_info", &[], &Object::new()).await.unwrap() else {
            panic!("expected a value");
        };
        assert_eq!(info.get("activity").and_then(|v| v.get("icon")).and_then(Value::as_str), Some("overridden"));
        assert_eq!(info.get("list").and_then(|v| v.get("icon")).and_then(Value::as_str), Some("th-list"));
    }
}
