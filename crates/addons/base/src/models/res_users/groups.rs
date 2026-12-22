//! Port of `odoo/addons/base/models/res_users.py` -- the `ResUsers` methods
//! about the computes, onchanges, constraints, companies and groups (the
//! `def`s at lines 180-208, 412-673, 909-921, 1259-1322 that belong to unit
//! base-res-users).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::domains::{Domain, NEGATIVE_CONDITION_OPERATORS};
use odoo_orm::models_company::to_record_ids;
use odoo_tools::set_expression::{LeafId, SetDefinitions};

use super::check_identity::request_remote_addr;
// `res.groups._get_group_definitions` and its SetDefinitions rebuild
// (res_groups.py:581, unit file of the same addon)
use crate::models::res_groups::set_definitions_from_value;

/// `self.env['res.groups']._get_group_definitions()` -- the dynamic call goes
/// through the ormcache wrapper; the data dict is rebuilt into a
/// `SetDefinitions` (the object Python returns).
async fn group_definitions(recs: &Records) -> OdooResult<SetDefinitions> {
    let value = call_value(&recs.model("res.groups"), "_get_group_definitions", &[], &Object::new()).await?;
    set_definitions_from_value(&value)
}

/// The `Ret` of an internal call as a plain `Value` (`None` becomes `null`).
async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!(
            "{}.{} returned a recordset where a value was expected",
            recs.model_name(),
            method,
        ))),
    }
}

/// A `Ret` that must carry a recordset.
pub(super) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// A `Ret` that may carry a recordset or the ids of one (RPC-shaped returns
/// of the dynamic calls into other models).
async fn call_recs(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Option<Records>> {
    match recs.call(method, args, kwargs).await? {
        Ret::Records(recs) => Ok(Some(recs)),
        Ret::Value(value) if value.is_truthy() => {
            let ids = value.to_ids().unwrap_or_default();
            Ok(Some(recs.model("res.groups").browse(ids)))
        }
        _ => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Companies (res_users.py:180-184)
// ---------------------------------------------------------------------------

method! {
    /// `_check_company_domain(companies)` (res_users.py:180): return a domain
    /// selecting the users whose allowed companies include ``companies``.
    pub(super) async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", null)?;
        p.done()?;
        if !companies.is_truthy() {
            return Ok(Ret::Value(Value::from_vec(Domain::true_().iter_legacy())));
        }
        // company_ids = companies if isinstance(companies, str) else to_record_ids(companies)
        let company_ids = to_record_ids(&companies);
        let domain = Domain::condition("company_ids", "in", Value::from_vec(company_ids));
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

// ---------------------------------------------------------------------------
// Defaults (res_users.py:190-208, 269-270)
// ---------------------------------------------------------------------------

method! {
    /// `_default_groups()` (res_users.py:190): default groups for employees --
    /// all the groups of the Default User Group.
    pub(super) async fn _default_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut groups = recs
            .env()
            .ref_("base.group_user", true)
            .await?
            .ok_or_else(|| OdooError::internal("base.group_user not found"))?;
        let default_group = recs.env().ref_("base.default_user_group", false).await?;
        if let Some(default_group) = default_group.filter(|g| g.len() > 0) {
            let implied = default_group.recs("implied_ids").await?;
            groups = groups.concat_one(&implied)?;
        }
        Ok(Ret::Records(groups))
    }
}

method! {
    /// `_default_share()` (res_users.py:202): the value of ``share`` matching
    /// the default groups, so new users never keep a NULL ``share``.
    pub(super) async fn _default_share(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let user_group_id = call_value(
            &recs.model("ir.model.data"),
            "_xmlid_to_res_id",
            &[v!("base.group_user")],
            &vals! {"raise_if_not_found": false},
        )
        .await?;
        let default_groups = ret_records(
            recs.call("_default_groups", &[], &Object::new()).await?,
            "res.users._default_groups",
        )?;
        let default_ids: Vec<Value> = default_groups.ids().iter().map(Id::to_value).collect();
        let is_default = user_group_id.is_truthy() && default_ids.iter().any(|id| id.py_eq(&user_group_id));
        Ok(Ret::Value(Value::from(!is_default)))
    }
}

method! {
    /// `_default_view_group_hierarchy()` (res_users.py:269).
    pub(super) async fn _default_view_group_hierarchy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(recs.model("res.groups").call("_get_view_group_hierarchy", &[], &Object::new()).await?)
    }
}

// ---------------------------------------------------------------------------
// Computes (res_users.py:412-434, 436-590)
// ---------------------------------------------------------------------------

method! {
    /// `_compute_email_domain_placeholder()` (res_users.py:413).
    pub(super) async fn _compute_email_domain_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let email = recs.env().user().get("email").await?.to_string();
        let value = match odoo_tools::mail::email_domain_extract(&email) {
            Some(domain) => format!("e.g. email@{domain}"),
            None => "Email".to_string(),
        };
        recs.set("email_domain_placeholder", value).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_password()` (res_users.py:417): the password fields are never
    /// read back.
    pub(super) async fn _compute_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for user in recs.iter() {
            user.set("password", "").await?;
            user.set("new_password", "").await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_new_password()` (res_users.py:422): the inverse of
    /// `new_password`.
    pub(super) async fn _set_new_password(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for user in recs.iter() {
            let new_password = user.get("new_password").await?;
            if !new_password.is_truthy() {
                // Do not update the password if no value is provided, ignore
                // silently. For example web client submits False values for
                // all empty fields.
                continue;
            }
            if user == recs.env().user() {
                // To change their own password, users must use the
                // client-specific change password wizard, so that the new
                // password is immediately used for further RPC requests,
                // otherwise the user will face unexpected 'Access Denied'
                // exceptions.
                return Err(OdooError::user(
                    "Please use the change password wizard (in User Preferences or User menu) to change your own password.",
                ));
            } else {
                user.set("password", new_password).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_role()` (res_users.py:437): the role is determined on the
    /// implied groups.
    pub(super) async fn _compute_role(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let group_system = recs.env().ref_("base.group_system", false).await?;
        let group_user = recs.env().ref_("base.group_user", false).await?;

        for user in recs.iter() {
            // A group is almost never held directly: ``base.group_user`` and
            // the light/regular tier both come from the application groups the
            // user is given, so the role is determined on the implied groups.
            let all_groups = user.recs("group_ids").await?.origin().recs("all_implied_ids").await?;
            let in_system = match &group_system {
                Some(group) => all_groups.contains(group)?,
                None => false,
            };
            let role = if in_system {
                v!("group_system")
            } else if group_user.is_some() {
                let in_user = match &group_user {
                    Some(group) => all_groups.contains(group)?,
                    None => false,
                };
                if in_user
                    && call_value(&all_groups, "_is_light_groups", &[], &Object::new())
                        .await?
                        .is_truthy()
                {
                    v!("light_user")
                } else if in_user {
                    v!("regular_user")
                } else {
                    Value::Bool(false)
                }
            } else {
                Value::Bool(false)
            };
            user.set("role", role).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_role()` (res_users.py:454): adapt the explicit groups to the
    /// selected role.
    pub(super) async fn _onchange_role(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let group_admin = new_group_from(recs, "base.group_system").await?;
        let group_regular = new_group_from(recs, "base.group_user_regular").await?;
        let group_user = new_group_from(recs, "base.group_user").await?;

        let role = recs.get("role").await?;
        if role.py_eq(&v!("regular_user")) {
            let all_group_ids = recs.recs("all_group_ids").await?;
            if !all_group_ids.contains(&group_regular)? {
                add_group(recs, &group_regular).await?;
            }
            remove_group(recs, &group_admin).await?;
        } else if role.py_eq(&v!("group_system")) {
            add_group(recs, &group_admin.concat_one(&group_regular)?).await?;
        } else if role.py_eq(&v!("light_user")) {
            let all_group_ids = recs.recs("all_group_ids").await?;
            // If set to light user from portal or public user then add default groups
            if !all_group_ids.contains(&group_user)? {
                let defaults = ret_records(
                    recs.call("_default_groups", &[], &Object::new()).await?,
                    "res.users._default_groups",
                )?;
                add_group(recs, &defaults).await?;
            }
            // Reduce all access to light user.
            let origin_groups = recs.recs("group_ids").await?.origin();
            let reduced = ret_records(
                origin_groups
                    .call("_reduce_to_light_groups", &[], &Object::new())
                    .await?,
                "res.groups._reduce_to_light_groups",
            )?;
            let union = group_user.concat_one(&reduced)?;
            set_group_ids(recs, &union).await?;
        }
        Ok(Ret::None)
    }
}

/// `self.env['res.groups'].new(origin=self.env.ref(xml_id))`
/// (res_users.py:455-457).
async fn new_group_from(recs: &Records, xml_id: &str) -> OdooResult<Records> {
    let origin = recs
        .env()
        .ref_(xml_id, true)
        .await?
        .ok_or_else(|| OdooError::internal(format!("{xml_id} not found")))?;
    recs.model("res.groups").new_record(Object::new(), Some(&origin), None).await
}

/// `self.group_ids += group` on the new record of the onchange: the ids of
/// the union are written back.
async fn add_group(recs: &Records, group: &Records) -> OdooResult<()> {
    let mut ids = recs.get("group_ids").await?.to_ids().unwrap_or_default();
    for id in group.ids() {
        if let Id::Db(id) = id {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
    }
    recs.set("group_ids", Value::from_vec(ids)).await
}

/// `self.group_ids -= group`.
async fn remove_group(recs: &Records, group: &Records) -> OdooResult<()> {
    let removed: Vec<i64> = group.ids().iter().filter_map(Id::as_i64).collect();
    let ids: Vec<Value> = recs
        .get("group_ids")
        .await?
        .to_ids()
        .unwrap_or_default()
        .into_iter()
        .filter(|id| !removed.contains(id))
        .map(Value::from)
        .collect();
    recs.set("group_ids", Value::from_vec(ids)).await
}

/// `self.group_ids = group`.
async fn set_group_ids(recs: &Records, group: &Records) -> OdooResult<()> {
    let ids: Vec<Value> = group.ids().iter().map(Id::to_value).collect();
    recs.set("group_ids", Value::from_vec(ids)).await
}

method! {
    /// `_search_role(operator, value)` (res_users.py:472).
    pub(super) async fn _search_role(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        if operator != "in" {
            // Python: return NotImplemented
            return Err(OdooError::internal("_search_role: only the 'in' operator is supported (NotImplemented)"));
        }

        let group_ids = light_and_regular_group_ids(recs).await?;
        let group_system = recs
            .env()
            .ref_("base.group_system", true)
            .await?
            .ok_or_else(|| OdooError::internal("base.group_system not found"))?;
        let group_user = recs
            .env()
            .ref_("base.group_user", true)
            .await?
            .ok_or_else(|| OdooError::internal("base.group_user not found"))?;

        let is_system = Domain::condition("all_group_ids", "in", v!([group_system.id()?.to_value()]));
        let is_user_regular = Domain::condition(
            "all_group_ids",
            "in",
            Value::from_vec(group_ids.regular.iter().map(|id| Value::from(*id))),
        );
        let is_user = Domain::condition("all_group_ids", "in", v!([group_user.id()?.to_value()]));
        let mut domains = Vec::new();
        for role in value.as_slice().unwrap_or_default() {
            let domain = match role.as_str() {
                Some("light_user") => Some(is_user.clone().and_(is_user_regular.clone().not())),
                Some("regular_user") => {
                    Some(is_user.clone().and_(is_user_regular.clone()).and_(is_system.clone().not()))
                }
                Some("group_system") => Some(is_system.clone()),
                Some(_) if role.py_eq(&Value::Bool(false)) => Some(is_user.clone().not()),
                _ => None,
            };
            if let Some(domain) = domain {
                domains.push(domain);
            }
        }
        Ok(Ret::Value(Value::from_vec(Domain::or_all(domains).iter_legacy())))
    }
}

/// The regular (non-light) group ids of `_search_role` (res_users.py:477-478):
/// `regular = set(group_definitions.get_all_ids()) - light_group_ids`, where
/// `group_definitions.get_id(xid)` needs the `GroupDefinitions` object of
/// `res.groups` (unit base-access), which the port has no dynamic call for.
/// The light ids are only used to compute the difference; the port carries
/// the result alone.
struct GroupIds {
    regular: Vec<i64>,
}

async fn light_and_regular_group_ids(recs: &Records) -> OdooResult<GroupIds> {
    let definitions = group_definitions(recs).await?;
    // light_group_ids = {group_definitions.get_id(xid)
    //                    for xid in self.env['res.groups']._get_light_group_xmlids()}
    let xids = call_value(
        &recs.model("res.groups"),
        "_get_light_group_xmlids",
        &[],
        &Object::new(),
    )
    .await?;
    let mut light_group_ids: HashSet<i64> = HashSet::new();
    for xid in xids.as_slice().unwrap_or_default() {
        if let Some(xid) = xid.as_str() {
            if let Some(LeafId::Id(gid)) = definitions.get_id(xid) {
                light_group_ids.insert(gid);
            }
        }
    }
    // regular_group_ids = set(group_definitions.get_all_ids()) - light_group_ids
    let regular: Vec<i64> =
        definitions.get_all_ids().into_iter().filter(|gid| !light_group_ids.contains(gid)).collect();
    Ok(GroupIds { regular })
}

method! {
    /// `_compute_all_group_ids()` (res_users.py:492).
    pub(super) async fn _compute_all_group_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for user in recs.iter() {
            let implied = user.recs("group_ids").await?.recs("all_implied_ids").await?;
            let ids: Vec<Value> = implied.ids().iter().map(Id::to_value).collect();
            user.set("all_group_ids", Value::from_vec(ids)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_all_group_ids(operator, value)` (res_users.py:496).
    pub(super) async fn _search_all_group_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            // Python: return NotImplemented
            return Err(OdooError::internal(
                "_search_all_group_ids: negative operators are not supported (NotImplemented)",
            ));
        }
        let mut domain = Domain::condition("group_ids.all_implied_ids", operator.clone(), value.clone());
        if operator == "in" && value
            .as_slice()
            .unwrap_or_default()
            .iter()
            .any(|v| v.py_eq(&Value::Bool(false)))
        {
            // relation may be falsy
            domain = domain.or_(Domain::condition("group_ids", "=", Value::Bool(false)));
        }
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_compute_signature()` (res_users.py:505).
    pub(super) async fn _compute_signature(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let targets = recs
            .filtered(|user| {
                Box::pin(async move {
                    let name = user.get("name").await?;
                    let signature = user.get("signature").await?;
                    Ok(name.is_truthy()
                        && odoo_tools::mail::is_html_empty(signature.as_str()))
                })
            })
            .await?;
        for user in targets.iter() {
            let name = user.get("name").await?.to_string();
            // Markup('<div>%s</div>') % user['name']
            user.set("signature", format!("<div>{name}</div>")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_share()` (res_users.py:512): a user is a share user when it
    /// is not a member of ``base.group_user``. To avoid a cache memory error,
    /// we do not use @api.depends('all_group_ids'); this update is made
    /// manually during group implying updates.
    pub(super) async fn _compute_share(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let user_group_id = call_value(
            &recs.model("ir.model.data"),
            "_xmlid_to_res_id",
            &[v!("base.group_user")],
            &Object::new(),
        )
        .await?;
        let internal_users = recs
            .filtered_domain(&Domain::condition("all_group_ids", "in", v!([user_group_id])))
            .await?;
        internal_users
            .filtered(|u| {
                Box::pin(async move { Ok(u.get("share").await?.is_truthy()) })
            })
            .await?
            .set("share", false)
            .await?;
        recs.difference(&internal_users)?
            .filtered(|u| {
                Box::pin(async move { Ok(!u.get("share").await?.is_truthy()) })
            })
            .await?
            .set("share", true)
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_recompute_user_share()` (res_users.py:519): recalculate
    /// ``res.users.share`` and ``res.partner.partner_share`` in bulk via SQL.
    pub(super) async fn _recompute_user_share(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let internal_group_ids = call_value(
            &recs.model("res.groups"),
            "_get_internal_group_ids",
            &[],
            &Object::new(),
        )
        .await?;

        // Invalidating the ORM cache to force reloading of SQL data
        recs.model("res.users").invalidate_model(Some(&["share"]), true).await?;
        recs.model("res.partner").invalidate_model(Some(&["partner_share"]), true).await?;

        let cr = recs.env().cr();
        // Update res_users: share = False if the user belongs to at least one internal group
        cr.execute(
            r#"
            WITH _share AS (
                SELECT u.id, any_value(r.gid) is null as share
                FROM res_users u
                LEFT JOIN res_groups_users_rel r
                    ON r.uid = u.id AND r.gid = ANY(%s)
                GROUP BY u.id
            )
            UPDATE res_users u
            SET share = s.share
            FROM _share s
            WHERE s.id = u.id AND s.share IS DISTINCT FROM u.share
        "#,
            &[internal_group_ids],
        )
        .await?;

        // Update res_partner: partner_share IS NOT TRUE if the partner is linked to at least one internal user.
        cr.execute(
            r#"
            WITH _share AS (
                SELECT p.id, any_value(u.id) IS NULL as partner_share
                    FROM res_partner p
                LEFT JOIN res_users u
                    ON u.partner_id = p.id
                    AND u.share IS NOT TRUE
                GROUP BY p.id
            )
            UPDATE res_partner p
            SET partner_share = s.partner_share
            FROM _share s
            WHERE s.id = p.id AND s.partner_share IS DISTINCT FROM p.partner_share
        "#,
            &[],
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_companies_count()` (res_users.py:568).
    pub(super) async fn _compute_companies_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let count = recs.model("res.company").sudo(true).search_count(&v!([]), None).await?;
        recs.set("companies_count", count).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_tz_offset()` (res_users.py:572).
    pub(super) async fn _compute_tz_offset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for user in recs.iter() {
            let tz = user.get("tz").await?;
            let tz = tz.as_str().filter(|tz| !tz.is_empty()).unwrap_or("UTC");
            let offset = tz_offset(tz)?;
            user.set("tz_offset", offset).await?;
        }
        Ok(Ret::None)
    }
}

/// `datetime.datetime.now(ZoneInfo(user.tz or 'UTC')).strftime('%z')`
/// (res_users.py:574) -- `chrono_tz::Tz` is the port's `ZoneInfo`; an unknown
/// zone name raises like Python's `ZoneInfoNotFoundError`.
fn tz_offset(tz: &str) -> OdooResult<String> {
    let zone: chrono_tz::Tz = tz.parse().map_err(|_| {
        OdooError::internal(format!("'{}' is not a valid IANA time zone (ZoneInfoNotFoundError)", tz))
    })?;
    Ok(chrono::Utc::now().with_timezone(&zone).format("%z").to_string())
}

method! {
    /// `_compute_accesses_count()` (res_users.py:577).
    pub(super) async fn _compute_accesses_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for user in recs.iter() {
            let groups = user.recs("all_group_ids").await?;
            let accesses = groups.recs("access_ids").await?;
            user.set("accesses_count", accesses.len() as i64).await?;
            user.set("groups_count", groups.len() as i64).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_res_users_settings_id()` (res_users.py:584).
    pub(super) async fn _compute_res_users_settings_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for user in recs.iter() {
            let settings = user.recs("res_users_settings_ids").await?;
            // user.res_users_settings_ids and user.res_users_settings_ids[0]
            let value = if settings.is_empty() {
                Value::Bool(false)
            } else {
                settings.ids()[0].to_value()
            };
            user.set("res_users_settings_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_res_users_settings_id(operator, operand)` (res_users.py:589).
    pub(super) async fn _search_res_users_settings_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", null)?;
        p.done()?;
        let domain = Domain::condition("res_users_settings_ids", operator, operand);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

// ---------------------------------------------------------------------------
// Onchanges (res_users.py:592-599)
// ---------------------------------------------------------------------------

method! {
    /// `on_change_login()` (res_users.py:593).
    pub(super) async fn on_change_login(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let login = recs.get("login").await?;
        if login.is_truthy() && odoo_tools::mail::single_email_re_is_match(login.as_str().unwrap_or_default()) {
            recs.set("email", login.as_str().unwrap_or_default().to_string()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `onchange_parent_id()` (res_users.py:598).
    pub(super) async fn onchange_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(recs.recs("partner_id").await?.call("onchange_parent_id", &[], &Object::new()).await?)
    }
}

// ---------------------------------------------------------------------------
// Constraints (res_users.py:601-661)
// ---------------------------------------------------------------------------

method! {
    /// `_check_user_company()` (res_users.py:602).
    pub(super) async fn _check_user_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let active_users = recs
            .filtered(|u| {
                Box::pin(async move { Ok(u.get("active").await?.is_truthy()) })
            })
            .await?;
        for user in active_users.iter() {
            let company_id = user.recs("company_id").await?;
            let company_ids = user.recs("company_ids").await?;
            if !company_ids.contains(&company_id)? {
                let company_name = company_id.get("name").await?.to_string();
                let user_name = user.get("name").await?.to_string();
                let allowed: Vec<String> = company_ids
                    .mapped("name")
                    .await?
                    .iter()
                    .map(Value::to_string)
                    .collect();
                return Err(OdooError::validation(format!(
                    "Company {} is not in the allowed companies for user {} ({}).",
                    company_name, user_name, allowed.join(", "),
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_action_id()` (res_users.py:613).
    pub(super) async fn _check_action_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let action_open_website = recs.env().ref_("base.action_open_website", false).await?;
        if let Some(action_open_website) = action_open_website.filter(|a| a.len() > 0) {
            let reference_id = action_open_website.id()?.to_value();
            for user in recs.iter() {
                let action_id = user.get("action_id").await?;
                if action_id.is_truthy() && action_id.py_eq(&reference_id) {
                    return Err(OdooError::validation(
                        "The \"App Switcher\" action cannot be selected as home action.",
                    ));
                }
            }
        }
        // We use sudo() because "Access rights" admins can't read action models
        for user in recs.sudo(true).iter() {
            let action = user.recs("action_id").await?;
            if action.is_empty() {
                continue;
            }
            let action_type = action.get("type").await?;
            if action_type.py_eq(&v!("ir.actions.client")) {
                // Prevent using reload actions.
                let tag = action.get("tag").await?;
                if tag.py_eq(&v!("reload")) {
                    let name = action.get("name").await?.to_string();
                    return Err(OdooError::validation(format!(
                        "The \"{}\" action cannot be selected as home action.",
                        name,
                    )));
                }
            } else if action_type.py_eq(&v!("ir.actions.act_window")) {
                // Restrict actions that include 'active_id' in their context.
                let context = action.get("context").await?;
                if !context.is_truthy() {
                    continue;
                }
                if context.get("active_id").is_some() {
                    let name = action.get("name").await?.to_string();
                    return Err(OdooError::validation(format!(
                        "The action \"{}\" cannot be set as the home action because it requires a record to be selected beforehand.",
                        name,
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_email()` (res_users.py:636).
    pub(super) async fn _check_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for user in recs.iter() {
            let share = user.get("share").await?;
            if share.is_truthy() {
                let email = user.get("email").await?.to_string();
                if odoo_tools::mail::email_normalize_all(&email).len() > 1 {
                    return Err(OdooError::validation(
                        "The user cannot have more than one email address.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_disjoint_groups()` (res_users.py:642): we check that no users
    /// are both portal and users (same with public). This could typically
    /// happen because of implied groups.
    pub(super) async fn _check_disjoint_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let user_type_groups = call_recs(
            &recs.model("res.groups"),
            "_get_user_type_groups",
            &[],
            &Object::new(),
        )
        .await?;
        let user_type_groups = match user_type_groups {
            Some(groups) => groups,
            None => return Ok(Ret::None),
        };
        for user in recs.iter() {
            let disjoint = user.recs("all_group_ids").await?.intersect(&user_type_groups)?;
            if disjoint.len() > 1 {
                let user_repr = Value::from(user.get("name").await?.to_string()).py_repr();
                let mut groups: Vec<String> = Vec::new();
                for group in disjoint.iter() {
                    groups.push(group.get("display_name").await?.py_repr());
                }
                return Err(OdooError::validation(format!(
                    "User {} cannot be at the same time in exclusive groups {}.",
                    user_repr,
                    groups.join(", "),
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_at_least_one_administrator()` (res_users.py:657).
    pub(super) async fn _check_at_least_one_administrator(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().registry().init_modules.is_empty() {
            return Ok(Ret::None); // ignore the constraint when updating the module 'base'
        }
        let group_system = recs
            .env()
            .ref_("base.group_system", true)
            .await?
            .ok_or_else(|| OdooError::internal("base.group_system not found"))?;
        if group_system.recs("user_ids").await?.is_empty() {
            return Err(OdooError::validation(
                "You must have at least an administrator user.",
            ));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Field access (res_users.py:664-673)
// ---------------------------------------------------------------------------

method! {
    /// `_has_field_access(field, operation)` (res_users.py:664): for writing a
    /// field, the user has elevated privileges (sudo or manager group) or the
    /// field is marked as user_writeable. The records which the user can
    /// change are protected by record rules.
    pub(super) async fn _has_field_access(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let allowed = cx.call_super(recs, args, kwargs).await?;
        let allowed = match allowed {
            Ret::Value(value) => value.is_truthy(),
            Ret::None => false,
            Ret::Records(_) => {
                return Err(OdooError::internal("_has_field_access did not return a value"))
            }
        };
        // getattr(field, 'user_writeable', False) -- the port's FieldDef has no
        // user_writeable parameter (see the unit status file)
        let user_writeable = false;
        let privileged = operation != "write"
            || user_writeable
            || recs.env().su()
            || call_value(&recs.env().user(), "has_group", &[v!("base.group_erp_manager")], &Object::new())
                .await?
                .is_truthy();
        Ok(Ret::Value(Value::from(allowed && privileged)))
    }
}

// ---------------------------------------------------------------------------
// The group-change log of write (res_users.py:909-921)
// ---------------------------------------------------------------------------

method! {
    /// `_log_group_changes(vals, old_group_ids, editing_groups=None)`
    /// (res_users.py:909).
    pub(super) async fn _log_group_changes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        let old_group_ids: Object = p.get("old_group_ids", Object::new())?;
        let editing_groups: Option<Value> = p.opt("editing_groups")?;
        p.done()?;
        log_group_changes(recs, &vals, &old_group_ids, editing_groups.as_ref()).await?;
        Ok(Ret::None)
    }
}

/// `_logger = logging.getLogger(__name__)` -- see [`super::auth::_logger`].
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.res_users")
}

/// The body of `_log_group_changes`.
async fn log_group_changes(recs: &Records, vals: &Object, old_group_ids: &Object, editing_groups: Option<&Value>) -> OdooResult<()> {
    let ip_addr = request_remote_addr();
    for user in recs.iter() {
        let uid = user.id()?.to_value();
        let old = old_group_ids.get(&uid.to_string()).cloned().unwrap_or_else(|| v!([]));
        if let Some(editing_groups) = editing_groups {
            _logger().info(format!(
                "Group change: user {} with IP {} changed groups of user {} who belonged to {} by editing res.groups {} with {}",
                recs.env().uid(),
                ip_addr,
                uid,
                old.py_repr(),
                editing_groups.py_repr(),
                vals.get("user_ids").cloned().unwrap_or(null).py_repr(),
            ));
        } else {
            _logger().info(format!(
                "Group change: user {} with IP {} changed groups of user {} who belonged to {} with changes {}",
                recs.env().uid(),
                ip_addr,
                uid,
                old.py_repr(),
                vals.get("group_ids").cloned().unwrap_or(null).py_repr(),
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Users, groups and accesses helpers (res_users.py:1295-1322)
// ---------------------------------------------------------------------------

method! {
    /// `_is_internal()` (res_users.py:1295).
    pub(super) async fn _is_internal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let has_group = call_value(&recs.sudo(true), "has_group", &[v!("base.group_user")], &Object::new()).await?;
        Ok(Ret::Value(has_group))
    }
}

method! {
    /// `_is_regular()` (res_users.py:1299): an internal user that is not a
    /// light one.
    pub(super) async fn _is_regular(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let role = recs.sudo(true).get("role").await?;
        let regular = role.py_eq(&v!("regular_user")) || role.py_eq(&v!("group_system"));
        Ok(Ret::Value(Value::from(regular)))
    }
}

method! {
    /// `_is_portal()` (res_users.py:1304).
    pub(super) async fn _is_portal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(recs.sudo(true).call("has_group", &[v!("base.group_portal")], &Object::new()).await?)
    }
}

method! {
    /// `_is_public()` (res_users.py:1308).
    pub(super) async fn _is_public(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(recs.sudo(true).call("has_group", &[v!("base.group_public")], &Object::new()).await?)
    }
}

method! {
    /// `_is_system()` (res_users.py:1312).
    pub(super) async fn _is_system(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(recs.sudo(true).call("has_group", &[v!("base.group_system")], &Object::new()).await?)
    }
}

method! {
    /// `_is_admin()` (res_users.py:1316).
    pub(super) async fn _is_admin(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let is_superuser = call_value(recs, "_is_superuser", &[], &Object::new()).await?;
        if is_superuser.is_truthy() {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        Ok(recs.sudo(true).call("has_group", &[v!("base.group_erp_manager")], &Object::new()).await?)
    }
}

method! {
    /// `_is_superuser()` (res_users.py:1320).
    pub(super) async fn _is_superuser(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let is_superuser = matches!(recs.id()?, Id::Db(id) if id == odoo_orm::utils::SUPERUSER_ID);
        Ok(Ret::Value(Value::from(is_superuser)))
    }
}

method! {
    /// `get_company_currency_id()` (res_users.py:1325).
    pub(super) async fn get_company_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let currency_id = recs.env().company().await?.get("currency_id").await?;
        Ok(Ret::Value(currency_id))
    }
}

// ---------------------------------------------------------------------------
// Group membership (res_users.py:1187-1257)
// ---------------------------------------------------------------------------

method! {
    /// `has_groups(group_spec)` (res_users.py:1187): return whether user
    /// ``self`` satisfies the given group restrictions ``group_spec``, i.e.,
    /// whether it is member of at least one of the groups, and is not a member
    /// of any of the groups preceded by ``!``.
    pub(super) async fn has_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let group_spec: String = p.get("group_spec", String::new())?;
        p.done()?;
        if group_spec == "." {
            return Ok(Ret::Value(Value::Bool(false)));
        }

        let (positives, negatives) = split_group_spec(&group_spec);

        // for the sake of performance, check negatives first
        for ext_id in &negatives {
            if call_value(recs, "has_group", &[v!(ext_id.as_str())], &Object::new()).await?.is_truthy() {
                return Ok(Ret::Value(Value::Bool(false)));
            }
        }
        for ext_id in &positives {
            if call_value(recs, "has_group", &[v!(ext_id.as_str())], &Object::new()).await?.is_truthy() {
                return Ok(Ret::Value(Value::Bool(true)));
            }
        }
        Ok(Ret::Value(Value::from(positives.is_empty())))
    }
}

/// The comma-separated `group_spec` of `has_groups` split into its positive
/// and `!`-negated external ids (res_users.py:1202-1209).
fn split_group_spec(group_spec: &str) -> (Vec<String>, Vec<String>) {
    let mut positives = Vec::new();
    let mut negatives = Vec::new();
    for group_ext_id in group_spec.split(',') {
        let group_ext_id = group_ext_id.trim();
        if let Some(rest) = group_ext_id.strip_prefix('!') {
            negatives.push(rest.to_string());
        } else {
            positives.push(group_ext_id.to_string());
        }
    }
    (positives, negatives)
}

method! {
    /// `has_group(group_ext_id)` (res_users.py:1219): return whether user
    /// ``self`` belongs to the given group (given by its fully-qualified
    /// external ID).
    pub(super) async fn has_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let group_ext_id: String = p.get("group_ext_id", String::new())?;
        p.done()?;
        recs.ensure_one()?;
        // this prevents RPC calls from non-internal users to retrieve
        // information about other users
        let current = recs.env().user();
        let may_read = recs.env().su()
            || *recs == current
            || call_value(&current, "_has_group", &[v!("base.group_user")], &Object::new())
                .await?
                .is_truthy();
        if !may_read {
            return Err(OdooError::access(
                "You can ony call user.has_group() with your current user.",
            ));
        }

        let mut result = call_value(recs, "_has_group", &[v!(group_ext_id.as_str())], &Object::new())
            .await?
            .is_truthy();
        if group_ext_id == "base.group_no_one" {
            // only effective in debug mode
            result = result && request_session_debug();
        }
        Ok(Ret::Value(Value::from(result)))
    }
}

/// `request and request.session.debug` (res_users.py:1235).
fn request_session_debug() -> bool {
    odoo_http::root::request_opt()
        .map(|request| request.session().debug().is_truthy())
        .unwrap_or(false)
}

method! {
    /// `_has_group(group_ext_id)` (res_users.py:1238): return whether user
    /// ``self`` belongs to the given group.
    pub(super) async fn _has_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let group_ext_id: String = p.get("group_ext_id", String::new())?;
        p.done()?;
        // group_id = self.env['res.groups']._get_group_definitions().get_id(
        //     group_ext_id)
        let group_id = group_definitions_get_id(recs, &group_ext_id).await?;
        // for new record don't fill the ormcache
        let member = if recs.id()?.to_value().is_truthy() {
            let ids = call_value(recs, "_get_group_ids", &[], &Object::new()).await?;
            ids.as_slice()
                .unwrap_or_default()
                .iter()
                .any(|id| id.py_eq(&group_id))
        } else {
            let ids = recs.recs("all_group_ids").await?.origin().ids().iter().map(Id::to_value).collect::<Vec<_>>();
            ids.iter().any(|id| id.py_eq(&group_id))
        };
        Ok(Ret::Value(Value::from(member)))
    }
}

/// `_get_group_definitions().get_id(group_ext_id)` (res_users.py:1247): the
/// group id of the xml id, or `None` (`null`) when the reference is unknown.
async fn group_definitions_get_id(recs: &Records, group_ext_id: &str) -> OdooResult<Value> {
    let definitions = group_definitions(recs).await?;
    Ok(match definitions.get_id(group_ext_id) {
        Some(LeafId::Id(gid)) => Value::from(gid),
        _ => null,
    })
}

method! {
    /// `_get_group_ids()` (res_users.py:1252): return ``self``'s group ids.
    /// `with_context({})` because this method is decorated with
    /// `@ormcache('self._ids')`, it cannot depend on the context.
    pub(super) async fn _get_group_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let all_group_ids = recs
            .with_context(odoo_orm::records::ContextReplace(Object::new()))
            .recs("all_group_ids")
            .await?;
        let ids: Vec<Value> = all_group_ids.ids().iter().map(Id::to_value).collect();
        Ok(Ret::Value(Value::from_vec(ids)))
    }
}

// ---------------------------------------------------------------------------
// Actions (res_users.py:1259-1293)
// ---------------------------------------------------------------------------

method! {
    /// `_action_show()` (res_users.py:1259): directly access the form view.
    pub(super) async fn _action_show(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let form_view = recs
            .env()
            .ref_("base.view_users_form", true)
            .await?
            .ok_or_else(|| OdooError::internal("base.view_users_form not found"))?;
        let ids: Vec<Value> = recs.ids().iter().map(Id::to_value).collect();
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "res_model": "res.users",
            "context": v!({"create": false}),
            "name": "Users",
            "view_mode": "form",
            "views": v!([v!([form_view.id()?.to_value(), "form"])]),
            "domain": v!([v!(["id", "in", Value::from_vec(ids)])]),
        })))
    }
}

method! {
    /// `action_show_groups()` (res_users.py:1271).
    pub(super) async fn action_show_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let group_ids: Vec<Value> = recs.recs("all_group_ids").await?.ids().iter().map(Id::to_value).collect();
        Ok(Ret::Value(v!({
            "name": "Groups",
            "view_mode": "list,form",
            "res_model": "res.groups",
            "type": "ir.actions.act_window",
            "context": v!({"create": false, "delete": false}),
            "domain": v!([v!(["id", "in", Value::from_vec(group_ids)])]),
            "target": "current",
        })))
    }
}

method! {
    /// `action_show_accesses()` (res_users.py:1283).
    pub(super) async fn action_show_accesses(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let group_ids: Vec<Value> = recs.recs("all_group_ids").await?.ids().iter().map(Id::to_value).collect();
        Ok(Ret::Value(v!({
            "name": "Access Rights",
            "view_mode": "list,form",
            "res_model": "ir.access",
            "type": "ir.actions.act_window",
            "context": v!({"create": false, "delete": false}),
            "domain": v!([v!(["group_id", "in", Value::from_vec(group_ids)])]),
            "target": "current",
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `has_groups("base.group_user,base.group_portal,!base.group_system")`
    /// (res_users.py:1197): the spec parsing.
    #[test]
    fn test_split_group_spec() {
        let (positives, negatives) = split_group_spec("base.group_user,base.group_portal,!base.group_system");
        assert_eq!(positives, vec!["base.group_user".to_string(), "base.group_portal".to_string()]);
        assert_eq!(negatives, vec!["base.group_system".to_string()]);
        // surrounding spaces are stripped (like Python, which only strips the
        // token before checking the `!`)
        let (positives, negatives) = split_group_spec(" base.group_user , ! base.group_no_one ");
        assert_eq!(positives, vec!["base.group_user".to_string()]);
        assert_eq!(negatives, vec![" base.group_no_one".to_string()]);
        let (positives, negatives) = split_group_spec("!");
        assert!(positives.is_empty());
        assert_eq!(negatives, vec![String::new()]);
    }

    /// `_check_company_domain` (res_users.py:180): the domain shape.
    #[test]
    fn test_check_company_domain_shapes() {
        // falsy companies: Domain.TRUE
        let domain = Domain::true_();
        assert!(domain.is_true());

        // companies as ids: Domain('company_ids', 'in', company_ids)
        let company_ids = to_record_ids(&v!([1, 2]));
        let domain = Domain::condition("company_ids", "in", Value::from_vec(company_ids));
        let legacy = Value::from_vec(domain.iter_legacy());
        let expected = v!([v!(["company_ids", "in", v!([1, 2])])]);
        assert_eq!(legacy, expected);
    }

    /// `_search_all_group_ids` (res_users.py:496): the falsy-value union.
    #[test]
    fn test_search_all_group_ids_domain() {
        let mut domain = Domain::condition(
            "group_ids.all_implied_ids",
            "in",
            v!([1, 2, false]),
        );
        domain = domain.or_(Domain::condition("group_ids", "=", Value::Bool(false)));
        let legacy = Value::from_vec(domain.iter_legacy());
        // the legacy form of `a | b` is the prefix `["|", a, b]`
        let expected = v!([
            "|",
            v!(["group_ids.all_implied_ids", "in", v!([1, 2, false])]),
            v!(["group_ids", "=", false]),
        ]);
        assert_eq!(legacy, expected);
    }

    /// `_search_res_users_settings_id` (res_users.py:589): a plain pass-through
    /// leaf.
    #[test]
    fn test_search_res_users_settings_id_domain() {
        let domain = Domain::condition("res_users_settings_ids", "in", v!(1));
        let legacy = Value::from_vec(domain.iter_legacy());
        assert_eq!(legacy, v!([v!(["res_users_settings_ids", "in", 1])]));
    }
}
