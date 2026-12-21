//! Port of `odoo/addons/web/models/res_config_settings.py` (unit web-extensions).

use std::sync::Arc;

// no `use odoo::prelude::*;` here: the file declares fields only, and the
// unused import would warn
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::prelude::*;

/// `res.config.settings` extension (`models.TransientModel`,
/// `_inherit = 'res.config.settings'`).
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.config.settings"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // web_app_name = fields.Char('Web App Name', config_parameter='web.web_app_name')
            // Deviation: the `config_parameter` attribute has no slot in
            // `FieldDef` (see the status file) — the field is declared without
            // it.
            FieldDef::char("web_app_name").string("Web App Name"),
        ]
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResConfigSettings)]
}
