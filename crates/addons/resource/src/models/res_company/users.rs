//! Port of `odoo/addons/resource/models/res_users.py` (unit
//! resource-mdl-res_company): the `res.users` extension of the `resource`
//! addon — the resources of a user and their default working hours.

// The unit convention: every file starts with the prelude import. This file
// only describes metadata, so nothing of the prelude is used yet.
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `res.users` (`_inherit = 'res.users'`, res_users.py:7): the resources of
/// the user and their default working hours.
pub struct ResUsers;

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "resource"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.users'`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.users"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // res_users.py:10
            FieldDef::one2many("resource_ids", "resource.resource", "user_id").string("Resources"),
            // res_users.py:12
            FieldDef::many2one("resource_calendar_id", "resource.calendar")
                .string("Default Working Hours")
                .related("resource_ids.calendar_id")
                .readonly(false),
        ]
    }
}
