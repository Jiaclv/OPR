//! Port of `odoo/addons/analytic/models/res_config_settings.py`: the
//! `res.config.settings` extension with the analytic accounting group
//! (res_config_settings.py:7-10).

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;

/// `res.config.settings` (`models.TransientModel`,
/// `_inherit = 'res.config.settings'`).
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> odoo_orm::model_class::ModelMeta {
        // `_inherit = 'res.config.settings'`, no `_name`: a pure extension.
        odoo_orm::model_class::ModelMeta::extending(&["res.config.settings"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // `implied_group='analytic.group_analytic_accounting'`: the port's
            // `FieldDef` has no slot for the settings-specific parameters yet
            // (the base res.config.settings port reads them through
            // `config_field_attrs`, which returns the default until the ORM
            // grows the slot) -- see the status file.
            FieldDef::boolean("group_analytic_accounting").string("Analytic Accounting"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extension_surface() {
        let meta = ResConfigSettings.meta();
        assert_eq!(meta.name, None, "_inherit only");
        assert_eq!(meta.inherit, vec!["res.config.settings".to_string()]);
        assert!(meta.transient, "models.TransientModel");
        let fields = ResConfigSettings.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["group_analytic_accounting"]);
        assert_eq!(fields[0].ty, odoo_orm::fields::FieldType::Boolean);
        assert_eq!(fields[0].string.as_deref(), Some("Analytic Accounting"));
    }
}
