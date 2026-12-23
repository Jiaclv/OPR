//! Port of `odoo/addons/digest/models/res_config_settings.py` (unit
//! digest-mdl-digest): `class ResConfigSettings` (`_inherit =
//! 'res.config.settings'`).

use std::sync::Arc;

// no `use odoo::prelude::*;` here: the file declares fields only, and the
// unused import would warn
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `class ResConfigSettings(models.TransientModel)` (res_config_settings.py:6).
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "digest"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.config.settings'`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.config.settings"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // digest_emails = fields.Boolean(string="Digest Emails",
            //                                 config_parameter='digest.default_digest_emails')
            // digest_id = fields.Many2one('digest.digest', string="Digest Email",
            //                             config_parameter='digest.default_digest_id')
            // Deviation: the `config_parameter` attribute has no slot in
            // `FieldDef` (see the status file) — the fields are declared
            // without it.
            FieldDef::boolean("digest_emails").string("Digest Emails"),
            FieldDef::many2one("digest_id", "digest.digest").string("Digest Email"),
        ]
    }
}

/// The classes of this unit file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResConfigSettings)]
}
