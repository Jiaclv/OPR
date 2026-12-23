//! Port of `odoo/addons/portal/models/res_config_settings.py` (unit
//! portal-mdl-ir_http): the `res.config.settings` extension of `portal`.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `res.config.settings` extension of `portal`
/// (`res_config_settings.py:7`).
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        // _inherit = 'res.config.settings', models.TransientModel
        ModelMeta::extending(&["res.config.settings"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // portal_allow_api_keys = fields.Boolean(
            //     string='Customer API Keys',
            //     config_parameter='portal.allow_api_keys',
            // )
            // Deviation: the `config_parameter` attribute has no slot in
            // `FieldDef` — the field is declared without it.
            FieldDef::boolean("portal_allow_api_keys").string("Customer API Keys"),
        ]
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(ResConfigSettings)]
}
