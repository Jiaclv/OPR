//! Port of `odoo/addons/base/models/res_users.py` -- the `ResUsers` CRUD
//! overrides (the `def`s at lines 676-812 and 759-778 that belong to unit
//! base-res-users).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::utils::SUPERUSER_ID;

use super::auth::{any_id_truthy, call_value, has_db_id};
use super::groups::ret_records;

method! {
    /// `create(vals_list)` (res_users.py:676).
    pub(super) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let _ = &vals_list; // consumed by the super call through `args`
        let users = ret_records(cx.call_super(recs, args, kwargs).await?, "res.users.create")?;
        let mut setting_vals: Vec<Value> = Vec::new();
        for user in users.iter() {
            if user.sudo(true).recs("res_users_settings_ids").await?.is_empty()
                && call_value(&user, "_is_internal", &[], &Object::new()).await?.is_truthy()
            {
                setting_vals.push(Value::Object(vals! {"user_id": user.id()?.to_value()}));
            }
            // if partner is global we keep it that way
            let partner = user.recs("partner_id").await?;
            let partner_company = partner.recs("company_id").await?;
            if partner_company.len() > 0 {
                partner.set("company_id", user.get("company_id").await?).await?;
            }
            partner.set("active", user.get("active").await?).await?;
            // Generate employee initials as avatar for internal users without image
            let has_image = user.get("image_1920").await?.is_truthy();
            let is_share = user.get("share").await?.is_truthy();
            let has_name = user.get("name").await?.is_truthy();
            if !has_image && !is_share && has_name {
                let avatar = call_value(&partner, "_avatar_generate_svg", &[], &Object::new()).await?;
                user.set("image_1920", avatar).await?;
            }
        }

        if !setting_vals.is_empty() {
            recs.model("res.users.settings")
                .sudo(true)
                .call("create", &[Value::from_vec(setting_vals)], &Object::new())
                .await?;
        }
        Ok(Ret::Records(users))
    }
}

method! {
    /// `write(vals)` (res_users.py:694).
    pub(super) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;

        if vals.get("active").map(Value::is_truthy).unwrap_or(false) && has_db_id(recs, SUPERUSER_ID) {
            return Err(OdooError::user("You cannot activate the superuser."));
        }
        // vals.get('active') == False -- a written explicit False
        let active_false = matches!(vals.get("active"), Some(Value::Bool(false)));
        if active_false && has_db_id(recs, recs.env().uid()) {
            return Err(OdooError::user("You cannot deactivate the user you're currently logged in as."));
        }

        if vals.get("active").map(Value::is_truthy).unwrap_or(false) {
            // unarchive partners before unarchiving the users
            recs.recs("partner_id").await?.call("action_unarchive", &[], &Object::new()).await?;
        }

        if vals.contains_key("company_id") || vals.contains_key("company_ids") {
            // Access cache depends on the company, clear it.
            // Reset before the call to super to ensure `_check_company` sees
            // the right company.
            recs.env().transaction().invalidate_access_cache(recs.model_name());
            recs.call("_reset_cached_properties", &[], &Object::new()).await?;
        }

        // Python keeps `old_group_ids` only when 'group_ids' is in vals; the
        // map is keyed by user id.
        let mut old_group_ids: Object = Object::new();
        if vals.contains_key("group_ids") {
            for user in recs.sudo(true).iter() {
                let group_ids = user.recs("group_ids").await?;
                let ids: Vec<Value> = group_ids.ids().iter().map(Id::to_value).collect();
                old_group_ids.insert(user.id()?.to_value().to_string(), Value::from_vec(ids));
            }
        }

        let res = cx.call_super(recs, args, kwargs).await?;

        if vals.contains_key("group_ids") {
            // After write to make sure permission check passes. The port's
            // context cannot hold the NO_GROUP_CHANGE_LOG sentinel (a plain
            // object in Python), so the logging always runs -- see the status
            // file.
            recs.call("_log_group_changes", &[], &vals! {"vals": Value::Object(vals.clone()), "old_group_ids": Value::Object(old_group_ids)}).await?;
        }

        if vals.contains_key("company_id") {
            for user in recs.iter() {
                // if partner is global we keep it that way
                let partner = user.recs("partner_id").await?;
                let partner_company_id = partner.get("company_id").await?;
                let new_company_id = vals.get("company_id").cloned().unwrap_or(null);
                if partner_company_id.is_truthy() && !partner_company_id.py_eq(&new_company_id) {
                    partner.write(vals! {"company_id": user.get("company_id").await?}).await?;
                }
            }
        }

        if vals.contains_key("company_id") || vals.contains_key("company_ids") {
            // reset after the call to super to ensure the wrong value wasn't
            // cached because of automations or hooks
            recs.env().transaction().invalidate_access_cache(recs.model_name());
            recs.call("_reset_cached_properties", &[], &Object::new()).await?;
        } else if vals.contains_key("tz") {
            // also reset for changes of the time zone
            recs.call("_reset_cached_properties", &[], &Object::new()).await?;
        }

        if vals.contains_key("group_ids") && any_id_truthy(recs) {
            // clear caches linked to the users
            recs.env().invalidate_all(true).await?;
            // Record-access results are cached per (uid, companies), not per groups.
            recs.env().transaction().invalidate_access_cache(recs.model_name());
            recs.env().transaction().invalidate_ormcache("default");
        }

        // per-method / per-model caches have been removed so the various
        // clear_cache/clear_caches methods pretty much just end up calling
        // Transaction.invalidate_ormcache
        let invalidation_fields = call_value(recs, "_get_invalidation_fields", &[], &Object::new()).await?;
        let hit = invalidation_fields
            .as_slice()
            .unwrap_or_default()
            .iter()
            .any(|field| vals.contains_key(field.as_str().unwrap_or_default()));
        if hit && any_id_truthy(recs) {
            recs.env().transaction().invalidate_ormcache("default");
        }

        Ok(res)
    }
}

method! {
    /// `_unlink_except_master_data()` (res_users.py:759).
    pub(super) async fn _unlink_except_master_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let portal_user_template = recs.env().ref_("base.template_portal_user_id", false).await?;
        let public_user = recs.env().ref_("base.public_user", false).await?;
        if has_db_id(recs, SUPERUSER_ID) {
            return Err(OdooError::user(
                "You can not remove the admin user as it is used internally for resources created by Odoo (updates, module installation, ...)",
            ));
        }
        let user_admin = recs.env().ref_("base.user_admin", false).await?;
        if user_admin.as_ref().map(|admin| recs.contains(admin)).transpose()?.unwrap_or(false) {
            return Err(OdooError::user(
                "You cannot delete the admin user because it is utilized in various places (such as security configurations,...). Instead, archive it.",
            ));
        }
        recs.env().transaction().invalidate_ormcache("default");
        if portal_user_template.as_ref().map(|t| recs.contains(t)).transpose()?.unwrap_or(false) {
            return Err(OdooError::user(
                "Deleting the template users is not allowed. Deleting this profile will compromise critical functionalities.",
            ));
        }
        if public_user.as_ref().map(|u| recs.contains(u)).transpose()?.unwrap_or(false) {
            return Err(OdooError::user(
                "Deleting the public user is not allowed. Deleting this profile will compromise critical functionalities.",
            ));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_cascade_private_filters()` (res_users.py:774): ondelete=cascade
    /// on m2m only drops the link entries, so a filter left without users is
    /// deleted here.
    pub(super) async fn _unlink_cascade_private_filters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ids: Vec<Value> = recs.ids().iter().map(Id::to_value).collect();
        let filters = recs
            .model("ir.filters")
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .search(&v!([v!(["user_ids", "in", Value::from_vec(ids)])]), 0, None, None)
            .await?;
        // filtered(lambda f: f.user_ids <= self) -- the user ids of the filter
        // are a subset of self
        let filters = filters
            .filtered(|f| {
                let recs = recs.clone();
                Box::pin(async move {
                    let user_ids = f.recs("user_ids").await?;
                    Ok(user_ids.ids().iter().all(|id| recs.ids().contains(id)))
                })
            })
            .await?;
        filters.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `name_search(name='', domain=None, operator='ilike', limit=100)`
    /// (res_users.py:781): first search only by login, then the normal search.
    pub(super) async fn name_search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let domain: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        let limit: i64 = p.get("limit", 100)?;
        p.done()?;
        let domain = match domain {
            Some(domain) if domain.is_truthy() => odoo_orm::domains::Domain::new(&domain)?,
            _ => odoo_orm::domains::Domain::true_(),
        };
        if !name.is_empty()
            && !odoo_orm::domains::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str())
        {
            let by_login = odoo_orm::domains::Domain::condition("login", "=", Value::from(name.clone()))
                .and_(domain);
            let users = recs
                .search_fetch(&Value::from_vec(by_login.iter_legacy()), Some(&["display_name"]), 0, Some(limit), None)
                .await?;
            if !users.is_empty() {
                let user_id = users.id()?.to_value();
                let display_name = users.get("display_name").await?;
                return Ok(Ret::Value(v!([v!([user_id, display_name])])));
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_search_display_name(operator, value)` (res_users.py:792).
    pub(super) async fn _search_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        let base = cx.call_super(recs, args, kwargs).await?;
        let mut domain = match base {
            Ret::Value(domain) => odoo_orm::domains::Domain::new(&domain)?,
            _ => return Err(OdooError::internal("_search_display_name: no domain from super")),
        };
        if (operator == "in" || operator == "ilike") && value.is_truthy() {
            // [value] if isinstance(value, str) else value
            let operand = if value.as_str().is_some() { v!([value]) } else { value };
            let name_domain = v!([v!(["login", "in", operand])]);
            // avoid searching both by login and name because they reside in two
            // different tables: doing so prevents from using indexes and
            // introduces a performance issue
            let users = recs.search(&name_domain, 0, None, None).await?;
            if !users.is_empty() {
                let ids: Vec<Value> = users.ids().iter().map(Id::to_value).collect();
                domain = odoo_orm::domains::Domain::condition("id", "in", Value::from_vec(ids));
            }
        }
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `copy_data(default=None)` (res_users.py:802).
    pub(super) async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let default = default.unwrap_or_default();
        let vals_list = recs.copy_data(Some(default.clone())).await?;
        let mut result: Vec<Value> = Vec::with_capacity(vals_list.len());
        for (user, vals) in recs.iter().zip(vals_list) {
            let mut vals = vals.unwrap_or_default();
            if !default.contains_key("name") && !default.contains_key("partner_id") {
                let name = user.get("name").await?.to_string();
                vals.insert("name".to_string(), v!(format!("{name} (copy)")));
            }
            if !default.contains_key("login") {
                let login = user.get("login").await?.to_string();
                vals.insert("login".to_string(), v!(format!("{login} (copy)")));
            }
            // explicitly empty, so that it is not computed from the name
            vals.entry("signature".to_string()).or_insert(Value::Bool(false));
            result.push(Value::Object(vals));
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}
