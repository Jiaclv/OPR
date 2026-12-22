//! Port of `odoo/addons/base/models/res_users.py` lines 1-1454 (unit
//! base-res-users): the module-level `CryptContext` wrapper, the
//! `check_identity` decorator, `ResUsersLog` and the first part of `ResUsers`
//! (fields + the methods whose `def` is in the range). The second part of the
//! class (lines 1460-2000) is unit base-res-users-2.

// The submodule files live in the `res_users/` directory next to this file;
// the explicit paths make them resolve the same way when this file is
// included through a `#[path]` attribute (the porting unit crates do that).
// pub: the `_assert_can_auth` enter/exit (`assert_can_auth` /
// `assert_can_auth_exit`) are called by unit base-res-users-2 (the API key
// generate / revoke of res_users.py:1781, 1819)
#[path = "res_users/auth.rs"]
pub mod auth;
// pub: the `@check_identity` decorator is called by unit base-res-users-2
// (the decorated methods of res_users.py:1460-2000)
#[path = "res_users/check_identity.rs"]
pub mod check_identity;
#[path = "res_users/crypt_context.rs"]
mod crypt_context;
#[path = "res_users/crud.rs"]
mod crud;
#[path = "res_users/groups.rs"]
mod groups;
#[path = "res_users/log.rs"]
mod log;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DefaultFn, FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;

/// The model classes of this file, in the order of the Python file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(log::ResUsersLog), Arc::new(ResUsers)]
}

// ---------------------------------------------------------------------------
// Basic res.users (res_users.py:165-1454, first part)
// ---------------------------------------------------------------------------

/// `class ResUsers(models.Model)` (res_users.py:165): User class. A res.users
/// record models an OpenERP user and is different from an employee.
///
/// res.users class now inherits from res.partner. The partner model is used to
/// store the data related to the partner: lang, name, address, avatar, ... The
/// user model is now dedicated to technical data.
///
/// The Python class attributes `_explanation` and `_allow_sudo_commands` have
/// no carrier in [`ModelMeta`] (see the unit status file).
pub struct ResUsers;

/// A `fields.Char(related='partner_id.x', inherited=True, ...)` -- the
/// overridden inherited fields that bypass access rights, in case you have
/// access to the user but not its corresponding partner (res_users.py:250).
fn inherited(mut field: FieldDef) -> FieldDef {
    field.inherited = true;
    field
}

/// `default=lambda self: self.env.company.id` (res_users.py:245).
fn default_company_id() -> DefaultFn {
    Arc::new(|recs: &Records| {
        Box::pin(async move { Ok(recs.env().company().await?.id()?.to_value()) })
    })
}

/// `default=lambda self: self.env.company.ids` (res_users.py:248).
fn default_company_ids() -> DefaultFn {
    Arc::new(|recs: &Records| {
        Box::pin(async move {
            Ok(Value::from_vec(
                recs.env().company().await?.ids().iter().map(Id::to_value),
            ))
        })
    })
}

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.users")
            .description("User")
            .order("name, login")
            .inherits(&[("res.partner", "partner_id")])
            // _login_key = models.Constraint("UNIQUE (login)", ...) -- the
            // constraint name is the class attribute name (TableObject
            // `__set_name__`)
            .sql_constraint(SqlConstraint::new(
                "_login_key",
                "UNIQUE (login)",
                "You can not have two users with the same login!",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("partner_id", "res.partner")
                .string("Related Partner")
                .help("Partner-related data of the user")
                .required(true)
                .ondelete("restrict")
                .bypass_search_access(true)
                .index(true),
            FieldDef::char("login").required(true).help("Used to log into the system"),
            FieldDef::char("password")
                .compute("_compute_password")
                .inverse("_set_password")
                .copy(false)
                .help("Keep empty if you don't want the user to be able to connect on the system."),
            FieldDef::char("new_password")
                .string("Set Password")
                .compute("_compute_password")
                .inverse("_set_new_password")
                .help("Specify a value only when creating a user or if you're changing the user's password, otherwise leave empty. After a change of password, the user has to login again."),
            // api_key_ids = fields.One2many('res.users.apikeys', 'user_id',
            //     string="API Keys", user_writeable=True) -- user_writeable is
            // not a parameter of the port's FieldDef (status file)
            FieldDef::one2many("api_key_ids", "res.users.apikeys", "user_id").string("API Keys"),
            FieldDef::html("signature")
                .string("Email Signature")
                .compute("_compute_signature")
                .readonly(false)
                .store(true)
                .copy(false),
            FieldDef::boolean("active").default(Value::Bool(true)),
            FieldDef::boolean("active_partner")
                .related("partner_id.active")
                .readonly(true)
                .string("Partner is Active"),
            FieldDef::many2one("action_id", "ir.actions.actions")
                .string("Home Action")
                .help("If specified, this action will be opened at log on for this user, in addition to the standard menu."),
            FieldDef::one2many("log_ids", "res.users.log", "create_uid").string("User log entries"),
            FieldDef::one2many("device_ids", "res.device", "user_id").string("User devices"),
            FieldDef::one2many("session_ids", "res.session", "user_id").string("User sessions"),
            FieldDef::datetime("login_date")
                .related("log_ids.create_date")
                .string("Latest Login")
                .readonly(false),
            FieldDef::boolean("share")
                .compute("_compute_share")
                .compute_sudo(true)
                .string("Share User")
                .store(true)
                .default(MethodSpec::Name("_default_share"))
                .help("External user with limited access, created only for the purpose of sharing data."),
            FieldDef::integer("companies_count")
                .compute("_compute_companies_count")
                .string("Number of Companies"),
            FieldDef::char("tz_offset").compute("_compute_tz_offset").string("Timezone offset"),
            FieldDef::one2many("res_users_settings_ids", "res.users.settings", "user_id"),
            FieldDef::many2one("res_users_settings_id", "res.users.settings")
                .string("Settings")
                .compute("_compute_res_users_settings_id")
                .search("_search_res_users_settings_id"),
            // Special behavior for this field: res.company.search() will only
            // return the companies available to the current user (should be
            // the user's companies?), when the user_preference context is set.
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .required(true)
                .default(default_company_id())
                .help("The default company for this user.")
                .context(vals! {"user_preference": true}),
            FieldDef::many2many("company_ids", "res.company", "res_company_users_rel", "user_id", "cid")
                .string("Companies")
                .default(default_company_ids()),
            // overridden inherited fields to bypass access rights, in case you
            // have access to the user but not its corresponding partner
            inherited(FieldDef::char("name").related("partner_id.name").readonly(false).copy(true)),
            inherited(FieldDef::char("email").related("partner_id.email").readonly(false)),
            FieldDef::char("email_domain_placeholder").compute("_compute_email_domain_placeholder"),
            inherited(FieldDef::char("phone").related("partner_id.phone").readonly(false)),
            inherited(FieldDef::binary("image_1920").related("partner_id.image_1920").readonly(false)),
            inherited(
                FieldDef::selection("lang", SelectionSpec::Static(Vec::new()))
                    .related("partner_id.lang")
                    .readonly(false),
            ),
            inherited(
                FieldDef::selection("tz", SelectionSpec::Static(Vec::new()))
                    .related("partner_id.tz")
                    .readonly(false),
            ),
            FieldDef::many2many("group_ids", "res.groups", "res_groups_users_rel", "uid", "gid")
                .string("Groups")
                .default(MethodSpec::Name("_default_groups"))
                .help("Groups explicitly assigned to the user"),
            FieldDef::many2many("all_group_ids", "res.groups", "", "", "")
                .string("Groups and implied groups")
                .compute("_compute_all_group_ids")
                .compute_sudo(true)
                .search("_search_all_group_ids"),
            FieldDef::integer("accesses_count")
                .string("# Access Rights")
                .help("Number of access rights that apply to the current user")
                .compute("_compute_accesses_count")
                .compute_sudo(true),
            FieldDef::integer("groups_count")
                .string("# Groups")
                .help("Number of groups that apply to the current user")
                .compute("_compute_accesses_count")
                .compute_sudo(true),
            FieldDef::json("view_group_hierarchy")
                .string("Technical field for user group setting")
                .store(false)
                .copy(false)
                .default(MethodSpec::Name("_default_view_group_hierarchy")),
            FieldDef::selection(
                "role",
                SelectionSpec::Static(vec![
                    ("light_user".to_string(), "Light".to_string()),
                    ("regular_user".to_string(), "User".to_string()),
                    ("group_system".to_string(), "Administrator".to_string()),
                ]),
            )
            .compute("_compute_role")
            .search("_search_role")
            .readonly(false)
            .string("Role"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        use auth::*;
        use crud::*;
        use groups::*;
        vec![
            // res_users.py, in the order of the `def`s
            Method::new("_check_company_domain", _check_company_domain),
            // `_valid_field_parameter` (res_users.py:186) is a field-setup hook
            // the port carries as `FieldDef::valid_field_parameter` -- it cannot
            // be overridden per model (status file)
            Method::new("_default_groups", _default_groups),
            Method::new("_default_share", _default_share).model(),
            Method::new("_default_view_group_hierarchy", _default_view_group_hierarchy),
            Method::new("init", init),
            Method::new("_set_password", _set_password),
            Method::new("_set_encrypted_password", _set_encrypted_password),
            Method::new("_rpc_api_keys_only", _rpc_api_keys_only),
            Method::new("_get_auth_methods", _get_auth_methods),
            Method::new("_check_credentials", _check_credentials),
            Method::new("_compute_email_domain_placeholder", _compute_email_domain_placeholder)
                .depends_context(&["uid"]),
            Method::new("_compute_password", _compute_password),
            Method::new("_set_new_password", _set_new_password),
            Method::new("_compute_role", _compute_role).depends(&["all_group_ids"]),
            Method::new("_onchange_role", _onchange_role).onchange(&["role"]),
            Method::new("_search_role", _search_role),
            Method::new("_compute_all_group_ids", _compute_all_group_ids)
                .depends(&["group_ids.all_implied_ids"]),
            Method::new("_search_all_group_ids", _search_all_group_ids),
            Method::new("_compute_signature", _compute_signature).depends(&["name"]),
            Method::new("_compute_share", _compute_share).depends(&["group_ids"]),
            Method::new("_recompute_user_share", _recompute_user_share).model(),
            Method::new("_compute_companies_count", _compute_companies_count).depends(&["company_id"]),
            Method::new("_compute_tz_offset", _compute_tz_offset).depends(&["tz"]),
            Method::new("_compute_accesses_count", _compute_accesses_count).depends(&["all_group_ids"]),
            Method::new("_compute_res_users_settings_id", _compute_res_users_settings_id)
                .depends(&["res_users_settings_ids"]),
            Method::new("_search_res_users_settings_id", _search_res_users_settings_id).model(),
            Method::new("on_change_login", on_change_login).onchange(&["login"]),
            Method::new("onchange_parent_id", onchange_parent_id).onchange(&["parent_id"]),
            Method::new("_check_user_company", _check_user_company)
                .constrains(&["company_id", "company_ids", "active"]),
            Method::new("_check_action_id", _check_action_id).constrains(&["action_id"]),
            Method::new("_check_email", _check_email).constrains(&["email", "share"]),
            Method::new("_check_disjoint_groups", _check_disjoint_groups).constrains(&["group_ids"]),
            Method::new("_check_at_least_one_administrator", _check_at_least_one_administrator)
                .constrains(&["group_ids"]),
            Method::new("_has_field_access", _has_field_access).model(),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_reset_cached_properties", _reset_cached_properties),
            Method::new("_unlink_except_master_data", _unlink_except_master_data).ondelete(true),
            Method::new("_unlink_cascade_private_filters", _unlink_cascade_private_filters).ondelete(true),
            Method::new("name_search", name_search).model(),
            Method::new("_search_display_name", _search_display_name).model(),
            Method::new("copy_data", copy_data),
            Method::new("context_get", context_get).model().ormcache("default", &["self.env.uid"]),
            Method::new("_get_company_ids", _get_company_ids).ormcache("default", &["self.id"]),
            Method::new("action_get", action_get).model(),
            Method::new("_get_invalidation_fields", _get_invalidation_fields).model(),
            Method::new("_update_last_login", _update_last_login).model(),
            Method::new("_get_login_domain", _get_login_domain).model(),
            Method::new("_get_email_domain", _get_email_domain).model(),
            Method::new("_get_login_order", _get_login_order).model(),
            Method::new("_login", _login),
            Method::new("_log_group_changes", _log_group_changes),
            Method::new("authenticate", authenticate),
            Method::new("_after_session_login", _after_session_login),
            Method::new("_check_uid_passwd", _check_uid_passwd)
                .model()
                .ormcache("default", &["uid", "passwd"]),
            Method::new("_get_session_token_fields", _get_session_token_fields),
            Method::new("_compute_session_token", _compute_session_token).ormcache("default", &["sid"]),
            Method::new("_session_token_hash_compute", _session_token_hash_compute),
            Method::new("_legacy_session_token_hash_compute", _legacy_session_token_hash_compute),
            Method::new("change_password", change_password).model(),
            Method::new("_change_password", _change_password),
            Method::new("_log_change_password", _log_change_password),
            Method::new("_deactivate_portal_user", _deactivate_portal_user),
            Method::new("preference_save", preference_save),
            Method::new("action_change_password_wizard", action_change_password_wizard),
            Method::new("preference_change_password", preference_change_password),
            Method::new("api_key_wizard", api_key_wizard),
            Method::new("action_revoke_all_devices", action_revoke_all_devices),
            Method::new("_action_revoke_all_devices", _action_revoke_all_devices),
            Method::new("has_groups", has_groups).readonly(),
            Method::new("has_group", has_group).readonly(),
            Method::new("_has_group", _has_group),
            Method::new("_get_group_ids", _get_group_ids).ormcache("default", &["self.id"]),
            Method::new("_action_show", _action_show),
            Method::new("action_show_groups", action_show_groups),
            Method::new("action_show_accesses", action_show_accesses),
            Method::new("_is_internal", _is_internal),
            Method::new("_is_regular", _is_regular),
            Method::new("_is_portal", _is_portal),
            Method::new("_is_public", _is_public),
            Method::new("_is_system", _is_system),
            Method::new("_is_admin", _is_admin),
            Method::new("_is_superuser", _is_superuser),
            Method::new("get_company_currency_id", get_company_currency_id).model(),
            Method::new("_crypt_context", _crypt_context).ormcache("stable", &[]),
            Method::new("_on_login_cooldown", _on_login_cooldown),
            Method::new("_register_hook", _register_hook),
            Method::new("_mfa_type", _mfa_type),
            Method::new("_mfa_url", _mfa_url),
        ]
    }
}
