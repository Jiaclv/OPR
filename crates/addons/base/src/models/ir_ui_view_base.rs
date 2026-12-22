//! Port of `odoo/addons/base/models/ir_ui_view.py` lines 2810-3699
//! (unit base-ir-ui-view-base).
//!
//! This unit holds the extension of the abstract model `Base` with the
//! view-loading services (`get_views` / `get_view` / `_get_view` /
//! `_get_view_cache` / the default view generators) and the `NameManager`
//! helper class that collects and checks the field names used by a view
//! architecture.
//!
//! Layout:
//! - [`base_methods`]: the `method!` implementations of the `Base` extension;
//! - [`name_manager`]: the `NameManager` class and the `NodeRef` / `NodeInfo`
//!   helper types its API uses.
//!
//! Port-wide conventions of this unit (see the status file):
//! - a view architecture crossing a method / dynamic-call boundary is a
//!   string of serialized XML (`Value::Str`); the lxml trees are parsed and
//!   serialized at the call sites that need tree surgery;
//! - `NameManager` stores snapshots of lxml nodes ([`name_manager::NodeRef`])
//!   instead of node handles: the handles are not `Send`, and a model method
//!   may be suspended (`.await`) while holding a name manager.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

#[path = "ir_ui_view_base/base_methods.rs"]
pub mod base_methods;
#[path = "ir_ui_view_base/name_manager.rs"]
pub mod name_manager;

pub use name_manager::{NameManager, NodeInfo, NodeRef};

/// `_date_name = 'date'` (ir_ui_view.py:2813): the field the default calendar
/// view looks for first. The Python class attribute is overridden by addons to
/// change the default; the port has no per-model class attributes, so this is
/// a constant (see the status file, Deviations).
pub const DATE_NAME: &str = "date";

/// The `Base` extension of ir_ui_view.py (a `models.AbstractModel` with
/// `_inherit = 'base'`): the view-loading services shared by every model.
pub struct Base;

impl ModelDef for Base {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["base"])
    }

    fn fields(&self) -> Vec<odoo_orm::fields::FieldDef> {
        Vec::new()
    }

    /// The methods of `Base`, in the order of the Python file.
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_access_action", base_methods::_get_access_action),
            Method::new("get_empty_list_help", base_methods::get_empty_list_help).model(),
            Method::new("view_header_get", base_methods::view_header_get).model(),
            Method::new("_get_default_form_view", base_methods::_get_default_form_view).model(),
            Method::new("_get_default_search_view", base_methods::_get_default_search_view).model(),
            Method::new("_get_default_list_view", base_methods::_get_default_list_view).model(),
            Method::new("_get_default_pivot_view", base_methods::_get_default_pivot_view).model(),
            Method::new("_get_default_kanban_view", base_methods::_get_default_kanban_view).model(),
            Method::new("_get_default_graph_view", base_methods::_get_default_graph_view).model(),
            Method::new("_get_default_calendar_view", base_methods::_get_default_calendar_view).model(),
            Method::new("get_views", base_methods::get_views).model().readonly(),
            Method::new("_get_view", base_methods::_get_view).model(),
            Method::new("_get_view_postprocessed", base_methods::_get_view_postprocessed),
            Method::new("_get_view_cache_key", base_methods::_get_view_cache_key).model(),
            // Python: @api.model @tools.conditional('xml' not in
            // config['dev_mode'], api.ormcache('self._get_view_cache_key(
            // view_id, view_type, **options)', cache='templates')) -- the key
            // expression is kept verbatim for the ormcache dispatcher.
            Method::new("_get_view_cache", base_methods::_get_view_cache)
                .model()
                .ormcache("templates", &["_get_view_cache_key(view_id, view_type, **options)"]),
            Method::new("get_view", base_methods::get_view).model(),
            Method::new("_get_view_fields", base_methods::_get_view_fields).model(),
            Method::new("_get_view_field_attributes", base_methods::_get_view_field_attributes).model(),
            Method::new("get_formview_id", base_methods::get_formview_id).readonly(),
            Method::new("get_record_default_action", base_methods::get_record_default_action).readonly(),
            Method::new("_get_records_action", base_methods::_get_records_action),
            Method::new("_onchange_spec", base_methods::_onchange_spec).model(),
            Method::new("_get_fields_spec", base_methods::_get_fields_spec).model(),
        ]
    }
}

/// The classes of this unit file, for `models::all()` (ir_ui_view.py order:
/// the `Base` extension, then the `NameManager` plain class, which is not a
/// model and is not registered).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(Base)]
}

/// A minimal `block_on` for the unit tests (the scratch crate has no tokio
/// dev-dependency): park the thread on a `Wake` waker. The futures under test
/// never spawn tasks nor use timers, so this is enough.
#[cfg(test)]
pub fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake};

    struct ThreadWaker(std::thread::Thread);

    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let mut fut = Box::pin(fut);
    let waker = std::task::Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defs_lists_the_base_extension() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name, None, "the Base extension is a pure extension");
        assert_eq!(meta.inherit, vec!["base".to_string()]);
    }

    #[test]
    fn registered_methods_match_the_python_file() {
        let base = Base;
        let names: Vec<&str> = base.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_access_action",
                "get_empty_list_help",
                "view_header_get",
                "_get_default_form_view",
                "_get_default_search_view",
                "_get_default_list_view",
                "_get_default_pivot_view",
                "_get_default_kanban_view",
                "_get_default_graph_view",
                "_get_default_calendar_view",
                "get_views",
                "_get_view",
                "_get_view_postprocessed",
                "_get_view_cache_key",
                "_get_view_cache",
                "get_view",
                "_get_view_fields",
                "_get_view_field_attributes",
                "get_formview_id",
                "get_record_default_action",
                "_get_records_action",
                "_onchange_spec",
                "_get_fields_spec",
            ]
        );
    }
}
