//! Port of `odoo/addons/bus/models: res_groups.py (8), res_partner.py (12),
//! res_users.py (8), res_users_settings.py (11)` — the `_inherit` extensions
//! of the bus addon over the res.* models (submodule of `bus.rs`, unit
//! bus-mdl-bus).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// ResGroups (res_groups.py:6-8)
// ---------------------------------------------------------------------------

/// `class ResGroups(models.Model)` (res_groups.py:6) —
/// `_name = _inherit = ["res.groups", "bus.listener.mixin"]`: the mixin only,
/// no method of its own.
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta { inherit: vec!["res.groups".into(), "bus.listener.mixin".into()], ..ModelMeta::new("res.groups") }
    }
}

// ---------------------------------------------------------------------------
// ResPartner (res_partner.py:6-12)
// ---------------------------------------------------------------------------

/// `class ResPartner(models.Model)` (res_partner.py:6) —
/// `_inherit = ["res.partner", "bus.listener.mixin"]`.
pub struct ResPartner;

impl ModelDef for ResPartner {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.partner", "bus.listener.mixin"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_bus_channels", _bus_channels_res_partner)]
    }
}

method! {
    /// `_bus_channels()` (res_partner.py:10).
    async fn _bus_channels_res_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // sudo: res.partner - can find all active users linked to partner when sending a bus notification
        let users = recs.sudo(true).with_context(vals! {"active_test": true}).recs("user_ids").await?;
        users.call("_bus_channels", &[], &Object::new()).await
    }
}

// ---------------------------------------------------------------------------
// ResUsers (res_users.py:6-8)
// ---------------------------------------------------------------------------

/// `class ResUsers(models.Model)` (res_users.py:6) —
/// `_inherit = ["res.users", "bus.listener.mixin"]`: the mixin only, no method
/// of its own.
pub struct ResUsers;

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.users", "bus.listener.mixin"])
    }
}

// ---------------------------------------------------------------------------
// ResUsersSettings (res_users_settings.py:6-11)
// ---------------------------------------------------------------------------

/// `class ResUsersSettings(models.Model)` (res_users_settings.py:6) —
/// `_inherit = ["res.users.settings", "bus.listener.mixin"]`.
pub struct ResUsersSettings;

impl ModelDef for ResUsersSettings {
    fn module(&self) -> &'static str {
        "bus"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.users.settings", "bus.listener.mixin"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_bus_channels", _bus_channels_res_users_settings)]
    }
}

method! {
    /// `_bus_channels()` (res_users_settings.py:10).
    async fn _bus_channels_res_users_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.recs("user_id").await?.call("_bus_channels", &[], &Object::new()).await
    }
}
