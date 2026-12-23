//! Port of `odoo/addons/portal/models/ir_ui_view.py` (unit portal-mdl-ir_http):
//! the `ir.ui.view` extension adding the `customize_show` field.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `class IrUiView(models.Model)`, `_inherit = "ir.ui.view"`
/// (ir_ui_view.py:7).
pub struct IrUiView;

impl ModelDef for IrUiView {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.ui.view"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // customize_show = fields.Boolean("Show As Optional Inherit", default=False)
            FieldDef::boolean("customize_show").string("Show As Optional Inherit").default(v!(false)),
        ]
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(IrUiView)]
}
