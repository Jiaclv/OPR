//! Port of `odoo/addons/web/models/ir_ui_view.py` (unit web-extensions).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `ir.ui.view` extension (`models.Model`, `_inherit = 'ir.ui.view'`).
pub struct IrUiView;

impl ModelDef for IrUiView {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.ui.view"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_view_info", get_view_info),
            Method::new("_get_view_info", _get_view_info),
        ]
    }
}

odoo_orm::method! {
    /// `get_view_info(self)` (ir_ui_view.py:9): the display name, icon and
    /// `multi_record` flag of the view types the user can select on this
    /// model (`self.fields_get(['type'], ['selection'])`).
    async fn get_view_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // _view_info = self._get_view_info()
        let view_info = match recs.call("_get_view_info", &[], &Object::new()).await? {
            Ret::Value(view_info) => view_info,
            _ => return Err(OdooError::internal("_get_view_info did not return a value")),
        };
        let field_type = recs
            .fields_get(Some(&["type".to_string()]), Some(&["selection".to_string()]))
            .await?;
        let selection = field_type
            .get("type")
            .and_then(Value::as_object)
            .and_then(|type_data| type_data.get("selection"))
            .and_then(Value::as_slice)
            .ok_or_else(|| OdooError::internal("fields_get() did not return the selection of 'type'"))?;

        // {
        //     type_: {
        //         'display_name': display_name,
        //         'icon': _view_info[type_]['icon'],
        //         'multi_record': _view_info[type_].get('multi_record', True),
        //     }
        //     for (type_, display_name) in ...['type']['selection']
        //     if type_ != 'qweb' and type_ in _view_info
        // }
        let mut result = Object::new();
        for pair in selection {
            let Some(pair) = pair.as_slice() else {
                return Err(OdooError::internal("selection entries must be pairs"));
            };
            let Some(type_) = pair.first().and_then(Value::as_str) else {
                return Err(OdooError::internal("selection entries must be (value, label) pairs"));
            };
            let display_name = pair.get(1).cloned().unwrap_or(null);
            if type_ == "qweb" || !view_info.get(type_).is_some_and(Value::is_truthy) {
                continue;
            }
            let type_info = view_info.get(type_).and_then(Value::as_object).cloned().unwrap_or_default();
            let mut info = Object::new();
            info.insert("display_name".to_string(), display_name);
            info.insert("icon".to_string(), type_info.get("icon").cloned().unwrap_or(null));
            info.insert(
                "multi_record".to_string(),
                type_info.get("multi_record").cloned().unwrap_or(v!(true)),
            );
            result.insert(type_.to_string(), Value::Object(info));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `_get_view_info(self)` (ir_ui_view.py:22): the icon and multi-record
    /// flag of the non-qweb view types.
    async fn _get_view_info(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        Ok(Ret::Value(v!({
            "list": v!({"icon": "reorder"}),
            "form": v!({"icon": "contact_mail", "multi_record": false}),
            "graph": v!({"icon": "bar_chart"}),
            "pivot": v!({"icon": "oi_view-pivot"}),
            "kanban": v!({"icon": "oi_view-kanban"}),
            "calendar": v!({"icon": "calendar_today"}),
            "search": v!({"icon": "search"}),
        })))
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrUiView)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldDef, SelectionSpec};
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;
    use std::sync::Arc as StdArc;

    /// A registry with an `ir.ui.view` class carrying the `type` selection
    /// field and this unit's two methods (no database involved).
    fn view_env() -> odoo_orm::environments::Environment {
        let mut class = ModelClass::new("ir.ui.view", ModelMeta::new("ir.ui.view"));
        class.fields.insert(
            "type".to_string(),
            FieldDef::selection(
                "type",
                SelectionSpec::Static(vec![
                    ("list".to_string(), "List".to_string()),
                    ("form".to_string(), "Form".to_string()),
                    ("graph".to_string(), "Graph".to_string()),
                    ("search".to_string(), "Search".to_string()),
                    ("qweb".to_string(), "QWeb".to_string()),
                ]),
            ),
        );
        class.methods.insert(
            "get_view_info".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new(
                "get_view_info",
                get_view_info,
            )])),
        );
        class.methods.insert(
            "_get_view_info".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new(
                "_get_view_info",
                _get_view_info,
            )])),
        );
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("ir.ui.view", StdArc::new(class));
        // `fields_get` translates the selection labels through
        // `ir.model.fields.get_field_selection` (an empty translations dict
        // here, like the fixture of the ORM's own fields_get tests)
        let mut ir_fields = ModelClass::new("ir.model.fields", ModelMeta::new("ir.model.fields"));
        ir_fields.fields.insert("id".to_string(), FieldDef::id());
        ir_fields.methods.insert(
            "get_field_selection".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new(
                "get_field_selection",
                get_field_selection_empty,
            )])),
        );
        registry.set_model("ir.model.fields", StdArc::new(ir_fields));
        odoo_orm::environments::Environment::detached(StdArc::new(registry))
    }

    odoo_orm::method! {
        /// `get_field_selection(model, field)` of `ir.model.fields`: no
        /// translation for the fixture (empty dict).
        async fn get_field_selection_empty(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::object()))
        }
    }

    /// `futures::executor::block_on` for the tests: the unit crate has no
    /// async runtime, and the futures under test never actually await I/O (a
    /// detached environment and a complete method chain).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        struct Notify;
        impl std::task::Wake for Notify {
            fn wake(self: std::sync::Arc<Self>) {}
        }
        let mut future = std::pin::pin!(future);
        let waker = std::task::Waker::from(std::sync::Arc::new(Notify));
        let mut cx = std::task::Context::from_waker(&waker);
        loop {
            match future.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(output) => return output,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    #[test]
    fn test_get_view_info_skips_qweb_and_keeps_defaults() {
        let env = view_env();
        let recs = env.model("ir.ui.view");
        let Ret::Value(view_info) =
            block_on(recs.call("get_view_info", &[], &Object::new())).unwrap()
        else {
            panic!("expected a value");
        };
        // qweb is excluded (it is not a user-selectable type)
        assert!(view_info.get("qweb").is_none(), "{}", view_info);
        // every remaining type keeps its icon
        assert_eq!(view_info.get("list").unwrap().get("icon").unwrap(), &v!("reorder"));
        assert_eq!(view_info.get("form").unwrap().get("icon").unwrap(), &v!("contact_mail"));
        assert_eq!(view_info.get("graph").unwrap().get("icon").unwrap(), &v!("bar_chart"));
        assert_eq!(view_info.get("search").unwrap().get("icon").unwrap(), &v!("search"));
        // multi_record defaults to True, False on form
        assert_eq!(view_info.get("list").unwrap().get("multi_record").unwrap(), &v!(true));
        assert_eq!(view_info.get("form").unwrap().get("multi_record").unwrap(), &v!(false));
        // display_name comes from the field selection
        assert_eq!(view_info.get("form").unwrap().get("display_name").unwrap(), &v!("Form"));
    }

    #[test]
    fn test_get_view_info_drops_unknown_types() {
        let env = view_env();
        let recs = env.model("ir.ui.view");
        let ret = block_on(recs.call("_get_view_info", &[], &Object::new())).unwrap();
        let Ret::Value(view_info) = ret else { panic!("expected a value") };
        // the exact dict of the Python source (ir_ui_view.py:23)
        assert_eq!(
            view_info,
            v!({
                "list": v!({"icon": "reorder"}),
                "form": v!({"icon": "contact_mail", "multi_record": false}),
                "graph": v!({"icon": "bar_chart"}),
                "pivot": v!({"icon": "oi_view-pivot"}),
                "kanban": v!({"icon": "oi_view-kanban"}),
                "calendar": v!({"icon": "calendar_today"}),
                "search": v!({"icon": "search"}),
            })
        );
    }
}
