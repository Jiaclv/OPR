//! Port of `odoo/addons/portal/models` (unit portal-mdl-ir_http): the model
//! files of the portal addon, one submodule per Python file, in the order the
//! Python `models/__init__.py` imports them:
//!
//! | submodule | Python file |
//! |---|---|
//! | [`ir_http`] | `ir_http.py` |
//! | [`ir_ui_view`] | `ir_ui_view.py` |
//! | [`ir_qweb`] | `ir_qweb.py` |
//! | [`mail_thread`] | `mail_thread.py` |
//! | [`mail_message`] | `mail_message.py` |
//! | [`portal_mixin`] | `portal_mixin.py` |
//! | [`res_config_settings`] | `res_config_settings.py` |
//! | [`res_country`] | `res_country.py` |
//! | [`res_partner`] | `res_partner.py` |
//! | [`res_users_apikeys_description`] | `res_users_apikeys_description.py` |
//! | [`portal_entry`] | `portal_entry.py` |
//!
//! The bodies live in the submodules; this file carries their `defs()` for
//! `models::all()`.

// The submodule of the unit: the scratch crate includes this file through a
// `#[path]` attribute, under which the child-module lookup does not use the
// `ir_http/` subdirectory -- name the files explicitly (this is also where
// the real crate resolves them).
#[path = "ir_http/ir_http.rs"]
pub mod ir_http;
#[path = "ir_http/ir_ui_view.rs"]
pub mod ir_ui_view;
#[path = "ir_http/ir_qweb.rs"]
pub mod ir_qweb;
#[path = "ir_http/mail_thread.rs"]
pub mod mail_thread;
#[path = "ir_http/mail_message.rs"]
pub mod mail_message;
#[path = "ir_http/portal_mixin.rs"]
pub mod portal_mixin;
#[path = "ir_http/res_config_settings.rs"]
pub mod res_config_settings;
#[path = "ir_http/res_country.rs"]
pub mod res_country;
#[path = "ir_http/res_partner.rs"]
pub mod res_partner;
#[path = "ir_http/res_users_apikeys_description.rs"]
pub mod res_users_apikeys_description;
#[path = "ir_http/portal_entry.rs"]
pub mod portal_entry;

/// The classes of this unit, in the order of the Python `models/__init__.py`,
/// for `models::all()`.
pub fn defs() -> Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>> {
    let mut defs = Vec::new();
    defs.extend(ir_http::defs());
    defs.extend(ir_ui_view::defs());
    defs.extend(ir_qweb::defs());
    defs.extend(mail_thread::defs());
    defs.extend(mail_message::defs());
    defs.extend(portal_mixin::defs());
    defs.extend(res_config_settings::defs());
    defs.extend(res_country::defs());
    defs.extend(res_partner::defs());
    defs.extend(res_users_apikeys_description::defs());
    defs.extend(portal_entry::defs());
    defs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The eleven classes of the unit, in the import order of the Python
    /// `models/__init__.py`, with their Python metas.
    #[test]
    fn defs_lists_the_eleven_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                None, // ir_http.py: _inherit = 'ir.http'
                None, // ir_ui_view.py: _inherit = 'ir.ui.view'
                None, // ir_qweb.py: _inherit = 'ir.qweb'
                None, // mail_thread.py: _inherit = 'mail.thread'
                None, // mail_message.py: _inherit = 'mail.message'
                Some("portal.mixin".to_string()), // portal_mixin.py
                None, // res_config_settings.py: _inherit = 'res.config.settings'
                None, // res_country.py: _inherit = 'res.country'
                None, // res_partner.py: _inherit = 'res.partner'
                None, // res_users_apikeys_description.py
                Some("portal.entry".to_string()), // portal_entry.py
            ]
        );
        // the model kinds: ir.http, ir.qweb, mail.thread and portal.mixin are
        // abstract; mail.message, ir.ui.view, res.country, res.partner and
        // portal.entry are models.Model; the settings and the apikeys
        // description are transient
        let abstract_of = |index: usize| defs[index].meta().abstract_;
        let transient_of = |index: usize| defs[index].meta().transient;
        for index in [0, 2, 3, 5] {
            assert!(abstract_of(index), "index {index}");
        }
        assert!(!abstract_of(4), "mail.message is a models.Model");
        for index in [6, 9] {
            assert!(transient_of(index), "index {index}");
        }
        assert!(!abstract_of(1), "ir.ui.view is a models.Model");
        assert!(!abstract_of(7), "res.country is a models.Model");
        assert!(!abstract_of(8), "res.partner is a models.Model");
        assert!(!abstract_of(10), "portal.entry is a models.Model");
        // every def belongs to this addon
        for def in &defs {
            assert_eq!(def.module(), "portal");
        }
        // _description of the two defined models
        assert_eq!(defs[5].meta().description.as_deref(), Some("Portal Mixin"));
        assert_eq!(defs[10].meta().description.as_deref(), Some("Portal Entry"));
    }
}
