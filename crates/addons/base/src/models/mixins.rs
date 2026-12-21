//! Port of `odoo/addons/base/models` mixin files (unit base-mixins):
//! `ir_binary.py`, `avatar_mixin.py`, `image_mixin.py`, `ir_embedded_actions.py`,
//! `clearing_label.py`, `properties_base_definition.py`,
//! `properties_base_definition_mixin.py`, `website.py` and `ir_asset.py`.
//!
//! One submodule per Python file; `defs()` lists the model classes of all of
//! them in the order of the Python tree.

// Explicit `#[path]` so the submodules resolve the same way both in the real
// crate (`src/models/mixins.rs`) and in the unit scratch crate, which loads
// this file through `#[path = ".../mixins.rs"]`.
#[path = "mixins/ir_binary.rs"]
pub mod ir_binary;
#[path = "mixins/avatar_mixin.rs"]
pub mod avatar_mixin;
#[path = "mixins/image_mixin.rs"]
pub mod image_mixin;
#[path = "mixins/clearing_label.rs"]
pub mod clearing_label;
#[path = "mixins/ir_embedded_actions.rs"]
pub mod ir_embedded_actions;
#[path = "mixins/properties_base_definition.rs"]
pub mod properties_base_definition;
#[path = "mixins/properties_base_definition_mixin.rs"]
pub mod properties_base_definition_mixin;
#[path = "mixins/website.rs"]
pub mod website;
#[path = "mixins/ir_asset.rs"]
pub mod ir_asset;

/// The model classes of the unit, in the order of the Python files.
pub fn defs() -> Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>> {
    let mut defs = Vec::new();
    defs.extend(ir_binary::defs());
    defs.extend(avatar_mixin::defs());
    defs.extend(image_mixin::defs());
    defs.extend(clearing_label::defs());
    defs.extend(ir_embedded_actions::defs());
    defs.extend(properties_base_definition::defs());
    defs.extend(properties_base_definition_mixin::defs());
    defs.extend(website::defs());
    defs.extend(ir_asset::defs());
    defs
}
