//! Port of `odoo/addons/base/models/res_users.py` lines 1460-2000 (unit
//! base-res-users-2): the `UsersMultiCompany` extension of `res.users`, the
//! `res.users.identitycheck` wizard, the change-password wizards and the API
//! key models -- plus `res_users_settings.py` and `res_users_deletion.py`
//! (all of their classes). The first part of the file (lines 1-1454) is unit
//! base-res-users.
//!
//! The submodule files live in the `res_users_2/` directory next to this
//! file; the explicit paths make them resolve the same way when this file is
//! included through a `#[path]` attribute (the porting unit crates do that).

#[path = "res_users_2/res_users.rs"]
pub mod res_users;
#[path = "res_users_2/res_users_deletion.rs"]
pub mod res_users_deletion;
#[path = "res_users_2/res_users_settings.rs"]
pub mod res_users_settings;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The model classes of this unit, in the order the Python files define them
/// (`res_users.py`, then `res_users_settings.py`, then
/// `res_users_deletion.py`).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    let mut defs = res_users::defs();
    defs.extend(res_users_settings::defs());
    defs.extend(res_users_deletion::defs());
    defs
}
