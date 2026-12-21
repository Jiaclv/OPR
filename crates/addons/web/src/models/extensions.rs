//! Port of `odoo/addons/web/models`: `ir_qweb_fields.py`, `base_document_layout.py`,
//! `ir_attachment.py`, `ir_model.py`, `ir_ui_menu.py`, `ir_ui_view.py`,
//! `res_partner.py`, `res_users.py`, `res_users_settings.py`,
//! `res_users_settings_embedded_action.py`, `properties_base_definition.py`,
//! `res_config_settings.py` (unit web-extensions).
//!
//! One submodule per Python file; the submodules live in the `extensions/`
//! directory. Explicit paths keep the resolution local to this file whatever
//! crate includes it.

#[path = "extensions/ir_qweb_fields.rs"]
pub mod ir_qweb_fields;
#[path = "extensions/base_document_layout.rs"]
pub mod base_document_layout;
#[path = "extensions/ir_attachment.rs"]
pub mod ir_attachment;
#[path = "extensions/ir_model.rs"]
pub mod ir_model;
#[path = "extensions/ir_ui_menu.rs"]
pub mod ir_ui_menu;
#[path = "extensions/ir_ui_view.rs"]
pub mod ir_ui_view;
#[path = "extensions/res_partner.rs"]
pub mod res_partner;
#[path = "extensions/res_users.rs"]
pub mod res_users;
#[path = "extensions/res_users_settings.rs"]
pub mod res_users_settings;
#[path = "extensions/res_users_settings_embedded_action.rs"]
pub mod res_users_settings_embedded_action;
#[path = "extensions/properties_base_definition.rs"]
pub mod properties_base_definition;
#[path = "extensions/res_config_settings.rs"]
pub mod res_config_settings;

/// The model classes of this unit, in the order of the Python files.
pub fn defs() -> Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>> {
    let mut all = Vec::new();
    all.extend(ir_qweb_fields::defs());
    all.extend(base_document_layout::defs());
    all.extend(ir_attachment::defs());
    all.extend(ir_model::defs());
    all.extend(ir_ui_menu::defs());
    all.extend(ir_ui_view::defs());
    all.extend(res_partner::defs());
    all.extend(res_users::defs());
    all.extend(res_users_settings::defs());
    all.extend(res_users_settings_embedded_action::defs());
    all.extend(properties_base_definition::defs());
    all.extend(res_config_settings::defs());
    all
}
