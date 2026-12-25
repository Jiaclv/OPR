//! Port of `odoo/addons/html_editor/models/` (unit html_editor-mdl-diff_utils):
//! the HTML diff/patch toolkit (`diff_utils.py`) and the models that build on
//! it: `html_field_history_mixin.py`, `ir_attachment.py`, `ir_http.py`,
//! `ir_qweb_fields.py`, `ir_ui_view.py`, `ir_websocket.py` and `models.py`.
//!
//! One Rust submodule per Python file under `diff_utils/`; `defs()` lists the
//! model classes in the order of the Python files (`diff_utils.py` holds no
//! model class — it is pure string algorithm, ported with its Python doctest
//! shapes as tests).

#[path = "diff_utils/diff_utils.rs"]
pub mod diff_utils;
#[path = "diff_utils/html_field_history_mixin.rs"]
pub mod html_field_history_mixin;
#[path = "diff_utils/ir_attachment.rs"]
pub mod ir_attachment;
#[path = "diff_utils/ir_http.rs"]
pub mod ir_http;
#[path = "diff_utils/ir_qweb_fields.rs"]
pub mod ir_qweb_fields;
#[path = "diff_utils/ir_ui_view.rs"]
pub mod ir_ui_view;
#[path = "diff_utils/ir_websocket.rs"]
pub mod ir_websocket;
#[path = "diff_utils/models.rs"]
pub mod models;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The model classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    let mut defs: Vec<Arc<dyn ModelDef>> = Vec::new();
    // diff_utils.py: pure functions, no model class
    defs.extend(html_field_history_mixin::defs());
    defs.extend(ir_attachment::defs());
    defs.extend(ir_http::defs());
    defs.extend(ir_qweb_fields::defs());
    defs.extend(ir_ui_view::defs());
    defs.extend(ir_websocket::defs());
    defs.extend(models::defs());
    defs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of the classes `defs()` registers, `_inherit` extensions
    /// included (the Python `_name` of each class, in file order).
    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let names: Vec<Option<String>> = defs()
            .iter()
            .map(|def| def.meta().name.clone())
            .collect();
        let some = |name: &str| Some(name.to_string());
        assert_eq!(
            names,
            vec![
                some("html.field.history.mixin"),
                None, // ir.attachment (_inherit only)
                None, // ir.http (_inherit only)
                None, // ir.qweb (_inherit only)
                some("ir.qweb.field"),
                some("ir.qweb.field.integer"),
                some("ir.qweb.field.float"),
                some("ir.qweb.field.many2one"),
                some("ir.qweb.field.contact"),
                some("ir.qweb.field.date"),
                some("ir.qweb.field.datetime"),
                some("ir.qweb.field.text"),
                some("ir.qweb.field.selection"),
                some("ir.qweb.field.html"),
                some("ir.qweb.field.image"),
                None, // ir.qweb.field.monetary (_inherit only)
                some("ir.qweb.field.duration"),
                None, // ir.ui.view (_inherit only)
                None, // ir.websocket (_inherit only)
                None, // base (_inherit only)
            ]
        );
        assert_eq!(defs().len(), 20);
    }
}
