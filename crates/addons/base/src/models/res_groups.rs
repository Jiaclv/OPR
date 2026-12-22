//! Port of `odoo/addons/base/models/res_groups.py` and
//! `odoo/addons/base/models/res_groups_privilege.py` (unit base-access):
//! the `res.groups` model -- access groups, their implications and disjointness
//! -- and the `res.groups.privilege` model (kept in the `res_groups/`
//! subdirectory, merged into this file's `defs()`).
//!
//! Wire notes: `res.groups._get_group_definitions` returns the **data dict**
//! `{group_id: {"refs": [...], "supersets": [...], "disjoints": [...]}}`
//! (Python returns a `SetDefinitions` object, which cannot travel through a
//! dynamic call); the consumers rebuild `odoo_tools::set_expression::
//! SetDefinitions` from it. The `_search_*` methods return the legacy list
//! form of their domain (Python returns a `Domain`, a list subclass).

// Explicit path: this file is loaded through `#[path]` in the porting unit
// scratch crate, where the default `mod x;` lookup does not find the sibling
// directory.
#[path = "res_groups/res_groups_privilege.rs"]
pub mod res_groups_privilege;

use std::collections::HashSet;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::{CondValue, Domain, NEGATIVE_CONDITION_OPERATORS};
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::models_search::rpc_limit;
use odoo_orm::prelude::*;
use odoo_tools::set_expression::{LeafId, SetDefinitions};
use odoo_tools::sql::{SqlArg, SQL};

/// The context value marking a write as done by `_apply_group_regular`
/// itself (Python: module-level `REGULAR_VALUE = object()`, a unique sentinel;
/// the port uses a constant string only this module writes and checks).
pub const REGULAR_VALUE: &str = "__base_res_groups_regular_value__";

/// `res.groups` (res_groups.py:14).
///
/// The groups involved are to be interpreted as sets. Thus we can define
/// groups that we will call for example N, Z... such as mathematical sets.
/// For example: a manager group will imply a user group: all managers are
/// users (like Z imply C); a group "computer developer employee" will imply
/// that he is an employee group, a user group, that he has access to the
/// timesheet user group.... "computer developer employee" is therefore a set
/// of users in the intersection of these groups. These users will therefore
/// have all the rights of these groups in addition to their own access rights.
pub struct ResGroups;

impl ModelDef for ResGroups {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.groups")
            .description("Access Groups")
            .rec_name("full_name")
            .order("privilege_id, sequence, name, id")
            .allow_sudo_commands(false)
            // _check_api_key_duration = models.Constraint(...) (res_groups.py:47)
            // -- the Python name comes from the attribute name minus its leading
            // underscore
            .sql_constraint(SqlConstraint::new(
                "check_api_key_duration",
                "CHECK(api_key_duration >= 0)",
                "The api key duration cannot be a negative value.",
            ))
        // _clear_cache_name = 'groups' / _clear_cache_on_fields = {'implied_ids',
        // 'implied_by_ids'} (res_groups.py:20-21) have no ModelMeta parameter in
        // the port (see the status file); the invalidation happens through
        // `ir.access._clear_caches` in `write` below.
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).translate(true),
            FieldDef::many2many("user_ids", "res.users", "res_groups_users_rel", "gid", "uid")
                .help("Users explicitly in this group"),
            FieldDef::many2many("all_user_ids", "res.users", "", "", "")
                .string("Users and implied users")
                .compute("_compute_all_user_ids")
                .search("_search_all_user_ids")
                .inverse("_inverse_all_user_ids"),
            FieldDef::integer("all_users_count")
                .string("# Users")
                .help("Number of users having this group (implicitly or explicitly)")
                .compute("_compute_all_users_count")
                .compute_sudo(true),
            FieldDef::one2many("access_ids", "ir.access", "group_id").string("Access Rules").copy(true),
            FieldDef::integer("access_count").compute("_compute_access_count"),
            FieldDef::many2many("menu_access", "ir.ui.menu", "ir_ui_menu_group_rel", "gid", "menu_id")
                .string("Access Menu"),
            FieldDef::many2many("view_access", "ir.ui.view", "ir_ui_view_group_rel", "group_id", "view_id")
                .string("Views"),
            FieldDef::text("comment").string("Notes").translate(true),
            FieldDef::char("full_name")
                .compute("_compute_full_name")
                .string("Group Name")
                .search("_search_full_name"),
            FieldDef::boolean("share").string("Share Group").help(
                "Indicates that the group is used external data sharing prupose (e.g., portal access to specific records)",
            ),
            FieldDef::float("api_key_duration")
                .string("API Keys maximum duration days")
                .help("Determines the maximum duration of an api key created by a user belonging to this group."),
            FieldDef::integer("sequence").string("Sequence"),
            FieldDef::many2one("privilege_id", "res.groups.privilege").string("Scope").index(true),
            FieldDef::json("view_group_hierarchy")
                .string("Technical field for default group setting")
                .compute("_compute_view_group_hierarchy"),
            FieldDef::many2many("implied_ids", "res.groups", "res_groups_implied_rel", "gid", "hid")
                .string("Implied Groups")
                .help("Users in the current group are implicitly part of the implied groups"),
            FieldDef::integer("implied_count").compute("_compute_implied_count"),
            FieldDef::many2many("all_implied_ids", "res.groups", "", "", "")
                .string("Transitively Implied Groups")
                .recursive(true)
                .compute("_compute_all_implied_ids")
                .compute_sudo(true)
                .search("_search_all_implied_ids")
                .help("The group itself with all its implied groups."),
            FieldDef::many2many("implied_by_ids", "res.groups", "res_groups_implied_rel", "hid", "gid")
                .string("Implying Groups")
                .help("Users in implying groups are implicitly part of the current group"),
            FieldDef::integer("implied_by_count").compute("_compute_implied_by_count"),
            FieldDef::many2many("all_implied_by_ids", "res.groups", "", "", "")
                .string("Transitively Implying Groups")
                .recursive(true)
                .compute("_compute_all_implied_by_ids")
                .compute_sudo(true)
                .search("_search_all_implied_by_ids"),
            FieldDef::many2many("disjoint_ids", "res.groups", "", "", "")
                .string("Disjoint Groups")
                .help("Users in the current group cannot be added in disjoint groups. For example, a user cannot be in the \"Internal\" and \"Portal\" groups at the same time.")
                .compute("_compute_disjoint_ids"),
        ]
    }

    /// The methods of `ResGroups`, in the order of the Python file.
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_disjoint_groups", _check_disjoint_groups)
                .constrains(&["implied_ids", "implied_by_ids"]),
            Method::new("_check_inherited_view_groups", _check_inherited_view_groups).constrains(&["view_access"]),
            Method::new("_check_user_disjoint_groups", _check_user_disjoint_groups).constrains(&["user_ids"]),
            Method::new("_check_at_least_one_administrator", _check_at_least_one_administrator)
                .constrains(&["user_ids"]),
            Method::new("_unlink_except_settings_group", _unlink_except_settings_group).ondelete(false),
            Method::new("_compute_full_name", _compute_full_name)
                .depends(&["privilege_id.name", "name"])
                .depends_context(&["short_display_name"]),
            Method::new("_search_full_name", _search_full_name),
            Method::new("_search", _search).model(),
            Method::new("write", write),
            Method::new("create", create).create_multi(),
            Method::new("unlink", unlink),
            Method::new("_ensure_xml_id", _ensure_xml_id),
            Method::new("_compute_all_user_ids", _compute_all_user_ids).depends(&["all_implied_by_ids.user_ids"]),
            Method::new("_inverse_all_user_ids", _inverse_all_user_ids),
            Method::new("_search_all_user_ids", _search_all_user_ids),
            Method::new("_compute_implied_count", _compute_implied_count).depends(&["implied_ids"]),
            Method::new("_compute_all_implied_ids", _compute_all_implied_ids)
                .depends(&["implied_ids.all_implied_ids"]),
            Method::new("_search_all_implied_ids", _search_all_implied_ids),
            Method::new("_compute_implied_by_count", _compute_implied_by_count).depends(&["implied_by_ids"]),
            Method::new("_compute_all_implied_by_ids", _compute_all_implied_by_ids)
                .depends(&["implied_by_ids.all_implied_by_ids"]),
            Method::new("_search_all_implied_by_ids", _search_all_implied_by_ids),
            Method::new("_get_user_type_groups", _get_user_type_groups),
            Method::new("_compute_disjoint_ids", _compute_disjoint_ids),
            Method::new("_apply_group", _apply_group),
            Method::new("_remove_group", _remove_group),
            Method::new("_get_internal_group_ids", _get_internal_group_ids).model(),
            Method::new("_get_light_group_xmlids", _get_light_group_xmlids),
            Method::new("_apply_group_regular", _apply_group_regular),
            Method::new("_is_light_groups", _is_light_groups),
            Method::new("_reduce_to_light_groups", _reduce_to_light_groups),
            Method::new("_compute_view_group_hierarchy", _compute_view_group_hierarchy),
            Method::new("_get_view_group_hierarchy", _get_view_group_hierarchy)
                .model()
                .ormcache("groups", &["self.env.lang"]),
            Method::new("_get_group_definitions", _get_group_definitions).model().ormcache("groups", &[]),
            Method::new("_is_feature_enabled", _is_feature_enabled).model(),
            Method::new("_compute_all_users_count", _compute_all_users_count).depends(&["all_user_ids"]),
            Method::new("_compute_access_count", _compute_access_count).depends(&["access_ids"]),
            Method::new("action_show_all_users", action_show_all_users),
            Method::new("action_view_implied_ids", action_view_implied_ids),
            Method::new("action_view_implied_by_ids", action_view_implied_by_ids),
            Method::new("action_view_access_ids", action_view_access_ids),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python files
/// (`res_groups.py` then `res_groups_privilege.py`).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    let mut defs: Vec<Arc<dyn ModelDef>> = vec![Arc::new(ResGroups)];
    defs.extend(res_groups_privilege::defs());
    defs
}

//
// m2m write values (the `Command` triples, in the shapes Python builds).
//

/// `[Command.set(ids)]` as a field value: `[[6, 0, ids]]`.
fn m2m_set(ids: &[i64]) -> Value {
    Value::from_vec(vec![Value::from_vec(vec![
        Value::Int(odoo::Command::Set.code()),
        Value::Int(0),
        Value::from_vec(ids.iter().copied()),
    ])])
}

/// The ids of a recordset as a `Command.set` value.
fn m2m_set_of(recs: &Records) -> OdooResult<Value> {
    Ok(m2m_set(&recs.int_ids()?))
}

/// `[Command.link(id)]` as a field value: `[[4, id]]`.
fn m2m_link(id: i64) -> Value {
    Value::from_vec(vec![Value::from_vec(vec![Value::Int(odoo::Command::Link.code()), Value::Int(id)])])
}

/// `[Command.unlink(id)]` as a field value: `[[3, id]]`.
fn m2m_unlink(id: i64) -> Value {
    Value::from_vec(vec![Value::from_vec(vec![Value::Int(odoo::Command::Unlink.code()), Value::Int(id)])])
}

//
// The `_get_group_definitions` data and its SetDefinitions rebuild.
//

/// The body of `_get_group_definitions` (res_groups.py:581): the definition of
/// all the groups as a data dict -- the wire form of the `SetDefinitions`
/// Python returns (`{group_id: {"refs": ..., "supersets": ..., "disjoints":
/// ...}}`, keys stringified).
pub async fn get_group_definitions_data(recs: &Records) -> OdooResult<Value> {
    let groups = recs.sudo(true).search(&v!([]), 0, None, Some("id")).await?;
    let xids = groups.get_external_ids().await?;
    let mut id_to_refs: Object = Object::new();
    for (id, refs) in xids {
        let key = id.as_i64().map(|gid| gid.to_string()).unwrap_or_default();
        id_to_refs.insert(key, Value::from_vec(refs));
    }
    let mut data = Object::new();
    for group in groups.iter() {
        let id = group.id()?;
        let key = id.as_i64().map(|gid| gid.to_string()).unwrap_or_default();
        // Python: `id_to_refs[group.id] or [str(group.id)]`
        let refs = id_to_refs.get(&key).and_then(Value::as_slice).unwrap_or(&[]).to_vec();
        let refs = if refs.iter().any(Value::is_truthy) { refs } else { vec![Value::from(key.as_str())] };
        let supersets = group.recs("implied_ids").await?.int_ids()?;
        let disjoints = group.recs("disjoint_ids").await?.int_ids()?;
        data.insert(
            key,
            v!({
                "refs": Value::from_vec(refs),
                "supersets": Value::from_vec(supersets),
                "disjoints": Value::from_vec(disjoints),
            }),
        );
    }
    Ok(Value::Object(data))
}

/// `res.groups._get_group_definitions` from its registered data form: rebuild
/// the `SetDefinitions`.
pub fn set_definitions_from_value(value: &Value) -> OdooResult<SetDefinitions> {
    let object = value
        .as_object()
        .ok_or_else(|| OdooError::internal("res.groups._get_group_definitions did not return a dict"))?;
    let mut entries: Vec<(i64, Object)> = Vec::with_capacity(object.len());
    for (key, info) in object {
        let group_id: i64 = key
            .parse()
            .map_err(|_| OdooError::internal(format!("res.groups._get_group_definitions: bad key {key:?}")))?;
        let info = info
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("res.groups._get_group_definitions: bad entry {key:?}")))?;
        entries.push((group_id, info));
    }
    SetDefinitions::new(&entries.into_iter().collect())
}

/// `self._get_group_definitions()` -- the dynamic call goes through the
/// ormcache wrapper like Python's method call; the data dict is rebuilt into
/// a `SetDefinitions`.
async fn set_definitions(recs: &Records) -> OdooResult<SetDefinitions> {
    let value = match recs.call("_get_group_definitions", &[], &Object::new()).await? {
        Ret::Value(value) => value,
        _ => return Err(OdooError::internal("res.groups._get_group_definitions did not return a value")),
    };
    set_definitions_from_value(&value)
}

/// A group id from the definitions (Python: `group_definitions.get_id(xid)`,
/// an int or `None`).
fn definition_id(definitions: &SetDefinitions, xid: &str) -> Option<i64> {
    match definitions.get_id(xid) {
        Some(LeafId::Id(gid)) => Some(gid),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_disjoint_groups(self)` (res_groups.py:92, `@api.constrains`):
    /// check for users that might have two exclusive groups.
    ///
    /// A implies B C                       A
    /// B implies D E                     /   \
    /// C implies F G                  [B]      C
    /// E disjoint G                   / \     / \
    ///                               D   E*  F   G*
    pub async fn _check_disjoint_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.env().transaction().invalidate_ormcache("groups");
        let check: OdooResult<()> = async {
            for group in recs.iter() {
                let all_implied = group.recs("all_implied_ids").await?;
                let disjoint = group
                    .recs("all_implied_by_ids")
                    .await?
                    .recs("all_implied_ids")
                    .await?
                    .recs("disjoint_ids")
                    .await?;
                if !all_implied.intersect(&disjoint)?.is_empty() {
                    return Err(OdooError::validation("This makes a group imply two disjoint groups."));
                }
            }
            recs.call("_check_user_disjoint_groups", &[], &Object::new()).await?;
            Ok(())
        }
        .await;
        if check.is_err() {
            recs.env().transaction().invalidate_ormcache("groups");
        }
        check?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_inherited_view_groups(self)` (res_groups.py:122,
    /// `@api.constrains('view_access')`).
    pub async fn _check_inherited_view_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.recs("view_access").await?.call("_check_groups", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_user_disjoint_groups(self)` (res_groups.py:126,
    /// `@api.constrains('user_ids')`): here we should check all the users in
    /// any group of 'self', but that wouldn't scale at all for large groups,
    /// like more than 10K users. So instead we search for such a nasty user.
    pub async fn _check_user_disjoint_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // those are the only disjoint groups
        let user_type_groups = get_user_type_groups(recs).await?;
        for group in recs.iter() {
            let user_type_group = user_type_groups.intersect(&group.recs("all_implied_ids").await?)?;
            if user_type_group.is_empty() {
                // as 'group' does not imply any of the user type groups, no user
                // with 'group' may end up having two disjoint groups
                continue;
            }
            let group_ids = group.recs("all_implied_by_ids").await?.int_ids()?;
            let disjoint_group_ids = user_type_groups
                .difference(&user_type_group)?
                .recs("all_implied_by_ids")
                .await?
                .int_ids()?;
            // Python flushes the fields the query reads (`to_flush=...`); the
            // port flushes them through the recordsets (see the status file).
            recs.flush_model(Some(&["user_ids"])).await?;
            recs.model("res.users").flush_model(Some(&["active"])).await?;
            let query = SQL::format(
                "\n                SELECT group_rel.uid\n                  FROM res_groups_users_rel AS group_rel\n                  JOIN res_groups_users_rel AS disjoint_rel\n                    ON disjoint_rel.uid = group_rel.uid\n                  JOIN res_users\n                    ON res_users.id = group_rel.uid\n                   AND res_users.active\n                 WHERE group_rel.gid = ANY(%s)\n                   AND disjoint_rel.gid = ANY(%s)\n                 LIMIT 1\n                ",
                [
                    SqlArg::Value(Value::from_vec(disjoint_group_ids.iter().copied())),
                    SqlArg::Value(Value::from_vec(group_ids.iter().copied())),
                ],
            )?;
            let user_ids = recs.env().execute_query(&query).await?;
            if let Some(row) = user_ids.first() {
                let user_id = row.first().and_then(Value::as_i64).unwrap_or(0);
                let user = recs.model("res.users").browse(user_id);
                let disjoint_groups = user.recs("all_group_ids").await?.intersect(&user_type_groups)?;
                let mut names = Vec::with_capacity(disjoint_groups.len());
                for g in disjoint_groups.iter() {
                    names.push(g.get("display_name").await?.py_repr());
                }
                return Err(OdooError::validation(format!(
                    "User {} cannot be at the same time in exclusive groups {}.",
                    user.get("name").await?.py_repr(),
                    names.join(", "),
                )));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_at_least_one_administrator(self)` (res_groups.py:177,
    /// `@api.constrains('user_ids')`): same check as on res.users, when users
    /// are removed from the group side.
    pub async fn _check_at_least_one_administrator(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.model("res.users").call("_check_at_least_one_administrator", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_unlink_except_settings_group(self)` (res_groups.py:182,
    /// `@api.ondelete(at_uninstall=False)`).
    pub async fn _unlink_except_settings_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let classified = match recs
            .model("res.config.settings")
            .call("_get_classified_fields", &[], &Object::new())
            .await?
        {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("res.config.settings._get_classified_fields did not return a value")),
        };
        if let Some(entries) = classified.get("group").and_then(Value::as_slice) {
            for entry in entries {
                // Python: `for _name, _groups, implied_group in classified['group']` --
                // the recordset entries travel as ids
                let implied_group = entry
                    .as_slice()
                    .and_then(|parts| parts.get(2))
                    .and_then(Value::as_i64)
                    .ok_or_else(|| OdooError::internal("res.config.settings._get_classified_fields: malformed 'group' entry"))?;
                if recs.ids().iter().any(|id| id.as_i64() == Some(implied_group)) {
                    return Err(OdooError::validation(
                        "You cannot delete a group linked with a settings field.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_full_name(self)` (res_groups.py:190): important: value must
    /// be stored in environment of group, not group1!
    pub async fn _compute_full_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let sudo_recs = recs.sudo(true);
        let short_display_name = recs.env().context().get("short_display_name").map_or(false, Value::is_truthy);
        for (group, group1) in recs.iter().zip(sudo_recs.iter()) {
            if group1.get("privilege_id").await?.is_truthy() && !short_display_name {
                let privilege_name = group1.recs("privilege_id").await?.get("name").await?.to_string();
                let name = group1.get("name").await?.to_string();
                group.set("full_name", format!("{privilege_name} / {name}")).await?;
            } else {
                let name = group1.get("name").await?;
                group.set("full_name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_full_name(self, operator, operand)` (res_groups.py:198).
    pub async fn _search_full_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("value", null)?;
        p.done()?;
        let _ = recs;
        let domain = search_full_name_domain(&operator, &operand)?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

/// The body of `_search_full_name` (res_groups.py:198). Python returns
/// `NotImplemented` for the negative operators; the port raises the
/// equivalent internal error (see the status file).
fn search_full_name_domain(operator: &str, operand: &Value) -> OdooResult<Domain> {
    if NEGATIVE_CONDITION_OPERATORS.contains_key(operator) {
        return Err(OdooError::internal(format!(
            "_search_full_name does not support negative operator {operator:?}"
        )));
    }
    // Python: `isinstance(operand, str)` -- the operand is a string, or a list
    // of strings; anything else is a `TypeError`.
    let operands: Vec<Value> = match operand {
        Value::Str(_) => vec![operand.clone()],
        Value::Array(items) | Value::Tuple(items) => items.clone(),
        other => {
            return Err(OdooError::internal(format!(
                "_search_full_name: '{:?}' object is not iterable",
                other.type_name()
            )))
        }
    };
    let plain_operand = operand.as_str().is_some();
    let make_operand = |value: &Value| -> Value {
        if plain_operand {
            value.clone()
        } else {
            Value::from_vec(vec![value.clone()])
        }
    };

    let mut where_domains = vec![Domain::leaf(&v!("name"), &Value::from(operator), operand)?];
    for group in &operands {
        if !group.is_truthy() {
            continue;
        }
        where_domains.push(Domain::leaf(&v!("name"), &Value::from(operator), &make_operand(group))?);

        let (privilege_name, group_name) = match group.as_str() {
            Some(text) => match text.split_once('/') {
                Some((privilege, name)) => (privilege.trim().to_string(), Some(name.trim().to_string())),
                None => (text.to_string(), None),
            },
            None => (group.to_string(), None),
        };
        if !privilege_name.is_empty() {
            let mut domain = Domain::condition(
                "privilege_id",
                "any!",
                CondValue::Domain(Box::new(Domain::leaf(
                    &v!("name"),
                    &Value::from(operator),
                    &make_operand(&Value::from(privilege_name.as_str())),
                )?)),
            );
            if let Some(group_name) = &group_name {
                domain = domain.and_(Domain::leaf(
                    &v!("name"),
                    &Value::from(operator),
                    &make_operand(&Value::from(group_name.as_str())),
                )?);
            }
            where_domains.push(domain);
        }
    }
    Ok(Domain::or_all(where_domains))
}

odoo_orm::method! {
    /// `_search(self, domain, offset=0, limit=None, order=None, **kwargs)`
    /// (res_groups.py:235, `@api.model`): add explicit ordering if search is
    /// sorted on full_name.
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        let _rest = p.remaining();
        if let Some(order) = order.as_deref().filter(|order| order.starts_with("full_name")) {
            // Python: `super().search(domain)` -- the base search with defaults
            let groups = recs.search(&domain, 0, None, None).await?;
            let groups = groups.sorted(Some("full_name"), order.ends_with("DESC")).await?;
            let groups = match rpc_limit(limit.as_ref()) {
                Some(l) => groups.slice(offset as usize, Some((offset + l) as usize)),
                None => groups.slice(offset as usize, None),
            };
            let query = groups._as_query(true)?;
            // Python returns the `Query`; it travels as a token (Query::to_token)
            return Ok(Ret::Value(query.to_token()));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (res_groups.py:244): invalidate the access caches,
    /// reverse the writing of users to log the group changes, then recompute
    /// the user shares when the internal groups changed.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if let Some(name) = vals.get("name") {
            let names: Vec<Value> = match name {
                Value::Object(object) => object.values().cloned().collect(),
                value => vec![value.clone()],
            };
            if names.iter().any(|n| n.as_str().is_some_and(|s| s.starts_with('-'))) {
                return Err(OdooError::user("The name of the group can not start with \"-\""));
            }
        }

        let internal_group_ids = get_internal_group_ids(recs).await?;

        // invalidate caches before updating groups, since the recomputation of
        // field 'share' depends on method has_group()
        // DLE P139
        if recs.ids().iter().any(Id::is_truthy) {
            recs.model("ir.access").call("_clear_caches", &[], &Object::new()).await?;
        }

        let old_user_ids: Object = if vals.contains_key("user_ids") {
            let mut old = Object::new();
            for group in recs.sudo(true).iter() {
                let gid = group.id()?.as_i64().unwrap_or(0);
                old.insert(gid.to_string(), Value::from_vec(group.recs("user_ids").await?.int_ids()?));
            }
            old
        } else {
            Object::new()
        };

        let res = cx.call_super(recs, args, kwargs).await?;

        if vals.contains_key("user_ids") {
            // Reverse the writing of users on res.groups so we can call users._log_group_changes
            let mut group_changes: Object = Object::new();
            for group in recs.sudo(true).iter() {
                let gid = group.id()?.as_i64().unwrap_or(0);
                let old: HashSet<i64> = old_user_ids
                    .get(&gid.to_string())
                    .and_then(Value::as_slice)
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                let new: HashSet<i64> = group.recs("user_ids").await?.int_ids()?.into_iter().collect();
                let changes = |key: &str, user_id: i64, gid: i64, group_changes: &mut Object| {
                    let entry = group_changes
                        .entry(user_id.to_string())
                        .or_insert_with(|| v!({"added": v!([]), "removed": v!([])}));
                    let entry = entry.as_object_mut().unwrap();
                    let list = entry.get_mut(key).and_then(Value::as_array_mut).unwrap();
                    if !list.iter().any(|id| id.as_i64() == Some(gid)) {
                        list.push(Value::Int(gid));
                    }
                };
                for user_id in new.difference(&old) {
                    changes("added", *user_id, gid, &mut group_changes);
                }
                for user_id in old.difference(&new) {
                    changes("removed", *user_id, gid, &mut group_changes);
                }
            }
            let user_ids: Vec<i64> = group_changes
                .keys()
                .filter_map(|key| key.parse().ok())
                .collect();
            let users = recs.model("res.users").browse(user_ids);
            users.fetch(Some(&["group_ids"])).await?;
            let mut old_group_ids = Object::new();
            for (user_key, changes) in &group_changes {
                let added: HashSet<i64> = changes
                    .get("added")
                    .and_then(Value::as_slice)
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                let removed: HashSet<i64> = changes
                    .get("removed")
                    .and_then(Value::as_slice)
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                let user_id: i64 = user_key.parse().unwrap_or(0);
                let current: HashSet<i64> =
                    users.browse(user_id).recs("group_ids").await?.int_ids()?.into_iter().collect();
                let old: HashSet<i64> = current
                    .difference(&added)
                    .cloned()
                    .collect::<HashSet<i64>>()
                    .union(&removed)
                    .cloned()
                    .collect();
                old_group_ids.insert(user_key.clone(), Value::from_vec(old.into_iter().collect::<Vec<_>>()));
            }
            let ids = recs.ids().iter().map(Id::to_value).collect::<Vec<_>>();
            users
                .call(
                    "_log_group_changes",
                    &[Value::Object(vals.clone()), Value::Object(old_group_ids), Value::from_vec(ids)],
                    &Object::new(),
                )
                .await?;
        }

        // invalidate caches after the write (if not su) because we check access
        // when writing
        if recs.ids().iter().any(Id::is_truthy) && !recs.env().su() {
            recs.model("ir.access").call("_clear_caches", &[], &Object::new()).await?;
        }

        // Python: `self.env.context.get('apply_regular_group') is not REGULAR_VALUE`
        if !matches!(recs.env().context().get("apply_regular_group"), Some(value) if value.as_str() == Some(REGULAR_VALUE))
        {
            apply_group_regular(recs).await?;
        }

        // If the group implications linked to group_user are modified,
        // `res.users.share` / `res.partner.partner_share` are recomputed.
        if internal_group_ids != get_internal_group_ids(recs).await? {
            recs.model("res.users").call("_recompute_user_share", &[], &Object::new()).await?;
        }

        Ok(res)
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (res_groups.py:297, `@api.model_create_multi`).
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let internal_group_ids = get_internal_group_ids(recs).await?;
        let res = cx.call_super(recs, args, kwargs).await?;
        apply_group_regular(recs).await?;
        if internal_group_ids != get_internal_group_ids(recs).await? {
            recs.model("res.users").call("_recompute_user_share", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (res_groups.py:305).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let internal_group_ids = get_internal_group_ids(recs).await?;
        let res = cx.call_super(recs, args, kwargs).await?;
        apply_group_regular(recs).await?;
        if internal_group_ids != get_internal_group_ids(recs).await? {
            recs.model("res.users").call("_recompute_user_share", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `_ensure_xml_id(self)` (res_groups.py:313): return the groups external
    /// identifiers, creating the external identifier for groups missing one.
    pub async fn _ensure_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut result = Object::new();
        let mut missings: Vec<(i64, String)> = Vec::new();
        for (id, ext_id) in recs.get_external_id().await? {
            let gid = id.as_i64().unwrap_or(0);
            if ext_id.is_empty() {
                missings.push((gid, format!("__custom__.group_{gid}")));
            } else {
                result.insert(gid.to_string(), Value::from(ext_id));
            }
        }
        if !missings.is_empty() {
            let vals = missings
                .iter()
                .map(|(gid, name)| {
                    v!({
                        "name": Value::from(name.split('.').nth(1).unwrap_or_default()),
                        "model": "res.groups",
                        "res_id": *gid,
                        "module": Value::from(name.split('.').next().unwrap_or_default()),
                    })
                })
                .collect::<Vec<_>>();
            recs.model("ir.model.data").sudo(true).call("create", &[Value::from_vec(vals)], &Object::new()).await?;
            for (gid, name) in &missings {
                result.insert(gid.to_string(), Value::from(name.as_str()));
            }
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `_compute_all_user_ids(self)` (res_groups.py:334).
    pub async fn _compute_all_user_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for group in recs.with_context(vals! {"active_test": false}).iter() {
            let users = group.recs("all_implied_by_ids").await?.recs("user_ids").await?;
            group.set("all_user_ids", m2m_set_of(&users)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_inverse_all_user_ids(self)` (res_groups.py:338).
    pub async fn _inverse_all_user_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for group in recs.iter() {
            let all_user = group.recs("all_user_ids").await?;
            let implied_users = group.recs("all_implied_by_ids").await?.recs("user_ids").await?;
            let user_to_add = all_user.difference(&implied_users)?;
            let user_to_remove = implied_users.difference(&all_user)?;
            let new_user_ids = group.recs("user_ids").await?.difference(&user_to_remove)?.concat_one(&user_to_add)?;
            group.set("user_ids", m2m_set_of(&new_user_ids)?).await?;

            let cannot_remove = implied_users.intersect(&user_to_remove)?;
            if !cannot_remove.is_empty() {
                let names = cannot_remove.mapped("name").await?;
                let names = names.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
                return Err(OdooError::user(format!(
                    "It is not possible to remove implied group {} from users {}",
                    group.get("name").await?.py_repr(),
                    names,
                )));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_all_user_ids(self, operator, value)` (res_groups.py:352).
    pub async fn _search_all_user_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        let _ = recs;
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            // Python: return NotImplemented
            return Err(OdooError::internal(format!(
                "_search_all_user_ids does not support negative operator {operator:?}"
            )));
        }
        let domain = Domain::leaf(&v!("all_implied_by_ids.user_ids"), &Value::from(operator.as_str()), &value)?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `_compute_implied_count(self)` (res_groups.py:358).
    pub async fn _compute_implied_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for group in recs.iter() {
            let count = group.recs("implied_ids").await?.len() as i64;
            group.set("implied_count", count).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_all_implied_ids(self)` (res_groups.py:363): compute the
    /// reflexive transitive closure of implied_ids.
    pub async fn _compute_all_implied_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let definitions = set_definitions(recs).await?;
        for g in recs.iter() {
            let gid = g.id()?.as_i64().unwrap_or(0);
            let mut ids = vec![gid];
            ids.extend(definitions.get_superset_ids(&[gid]));
            g.set("all_implied_ids", m2m_set(&ids)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_all_implied_ids(self, operator, value)` (res_groups.py:369):
    /// compute the search on the reflexive transitive closure of implied_ids.
    pub async fn _search_all_implied_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        let definitions = set_definitions(recs).await?;
        let domain = search_all_implied_domain(&definitions, &operator, &value, false)?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `_compute_implied_by_count(self)` (res_groups.py:378).
    pub async fn _compute_implied_by_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for group in recs.iter() {
            let count = group.recs("implied_by_ids").await?.len() as i64;
            group.set("implied_by_count", count).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_all_implied_by_ids(self)` (res_groups.py:383): compute the
    /// reflexive transitive closure of implied_by_ids.
    pub async fn _compute_all_implied_by_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let definitions = set_definitions(recs).await?;
        for g in recs.iter() {
            let gid = g.id()?.as_i64().unwrap_or(0);
            let mut ids = vec![gid];
            ids.extend(definitions.get_subset_ids(&[gid]));
            g.set("all_implied_by_ids", m2m_set(&ids)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_all_implied_by_ids(self, operator, value)` (res_groups.py:389):
    /// compute the search on the reflexive transitive closure of implied_by_ids.
    pub async fn _search_all_implied_by_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        let definitions = set_definitions(recs).await?;
        // Python: `if operator in ("any", "not any") and isinstance(value, Domain)`
        let (operator, value) = if matches!(operator.as_str(), "any" | "not any") && looks_like_domain(&value) {
            let found = recs.search(&value, 0, None, None).await?;
            (
                if operator == "any" { "in" } else { "not in" }.to_string(),
                Value::from_vec(found.int_ids()?),
            )
        } else {
            (operator, value)
        };
        let domain = search_all_implied_domain(&definitions, &operator, &value, true)?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

/// Whether a value is the legacy list form of a domain: every item is a
/// 3-element list/tuple (Python: `isinstance(value, Domain)` -- the domain
/// travels as its legacy list form).
fn looks_like_domain(value: &Value) -> bool {
    value
        .as_slice()
        .map(|items| !items.is_empty() && items.iter().all(|item| item.as_slice().is_some_and(|parts| parts.len() == 3)))
        .unwrap_or(false)
}

/// The bodies of `_search_all_implied_ids` / `_search_all_implied_by_ids`
/// (res_groups.py:369/389): `id in [value + closure(value)]` -- `by` selects
/// the supersets (implied_by) instead of the subsets (implied).
fn search_all_implied_domain(
    definitions: &SetDefinitions,
    operator: &str,
    value: &Value,
    by: bool,
) -> OdooResult<Domain> {
    if !matches!(operator, "in" | "not in") {
        // Python: return NotImplemented
        return Err(OdooError::internal(format!(
            "_search_all_implied does not support operator {operator:?}"
        )));
    }
    let ids: Vec<i64> = value.to_ids().ok_or_else(|| {
        OdooError::internal(format!("_search_all_implied expects a list of ids, got {}", value.py_repr()))
    })?;
    let mut ids = ids;
    if by {
        ids.extend(definitions.get_superset_ids(&ids));
    } else {
        ids.extend(definitions.get_subset_ids(&ids));
    }
    Domain::leaf(&v!("id"), &Value::from(operator), &Value::from_vec(ids))
}

odoo_orm::method! {
    /// `_get_user_type_groups(self)` (res_groups.py:402): return the
    /// (disjoint) user type groups (employee, portal, public).
    pub async fn _get_user_type_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(get_user_type_groups(recs).await?))
    }
}

/// The body of `_get_user_type_groups` (res_groups.py:402).
async fn get_user_type_groups(recs: &Records) -> OdooResult<Records> {
    let definitions = set_definitions(recs).await?;
    let group_ids: Vec<i64> = ["base.group_user", "base.group_portal", "base.group_public"]
        .iter()
        .filter_map(|xid| definition_id(&definitions, xid))
        .collect();
    Ok(recs.sudo(true).browse(group_ids))
}

odoo_orm::method! {
    /// `_compute_disjoint_ids(self)` (res_groups.py:412).
    pub async fn _compute_disjoint_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let user_type_groups = get_user_type_groups(recs).await?;
        for group in recs.iter() {
            if user_type_groups.contains(&group)? {
                let minus = user_type_groups.difference(&group)?;
                group.set("disjoint_ids", m2m_set_of(&minus)?).await?;
            } else {
                // Python: `group.disjoint_ids = False` -- an empty relation
                group.set("disjoint_ids", m2m_set(&[])).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_apply_group(self, implied_group)` (res_groups.py:420): add the given
    /// group to the groups implied by the current group. The recordset
    /// parameter travels as its id.
    pub async fn _apply_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let implied_group: i64 = p.get("implied_group", 0)?;
        p.done()?;
        let implied = recs.model("res.groups").browse(implied_group);
        // Python: `self.filtered(lambda g: implied_group not in g.all_implied_ids)`
        let groups = recs
            .filtered(|g| {
                let implied = implied.clone();
                Box::pin(async move { Ok(!g.recs("all_implied_ids").await?.contains(&implied)?) })
            })
            .await?;
        groups.write(vals! {"implied_ids": m2m_link(implied_group)}).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_remove_group(self, implied_group)` (res_groups.py:427): remove the
    /// given group from the implied groups of the current group. The
    /// recordset parameter travels as its id.
    pub async fn _remove_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let implied_group: i64 = p.get("implied_group", 0)?;
        p.done()?;
        let implied = recs.model("res.groups").browse(implied_group);
        // Python: `self.all_implied_ids.filtered(lambda g: implied_group in g.implied_ids)`
        let all_implied = recs.recs("all_implied_ids").await?;
        let groups = all_implied
            .filtered(|g| {
                let implied = implied.clone();
                Box::pin(async move { Ok(g.recs("implied_ids").await?.contains(&implied)?) })
            })
            .await?;
        groups.write(vals! {"implied_ids": m2m_unlink(implied_group)}).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_internal_group_ids(self)` (res_groups.py:435, `@api.model`):
    /// return the ids of the groups whose members are internal users, i.e.
    /// `base.group_user` and every group implying it.
    pub async fn _get_internal_group_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(get_internal_group_ids(recs).await?))
    }
}

/// The body of `_get_internal_group_ids` (res_groups.py:435): the tuple
/// `(group_user_id, *subset_ids)` as a list (`null` stands for Python's
/// `None` when the group does not exist).
async fn get_internal_group_ids(recs: &Records) -> OdooResult<Value> {
    let definitions = set_definitions(recs).await?;
    let group_user_id = definition_id(&definitions, "base.group_user");
    let subset = match group_user_id {
        Some(gid) => definitions.get_subset_ids(&[gid]),
        None => Vec::new(),
    };
    Ok(Value::from_vec(vec![
        group_user_id.map(Value::Int).unwrap_or(null),
        Value::from_vec(subset),
    ]))
}

odoo_orm::method! {
    /// `_get_light_group_xmlids(self)` (res_groups.py:442): list of XML IDs of
    /// groups considered light. Addons that declare light groups extend this
    /// method to append their own XML IDs (see e.g. `hr_holidays`,
    /// `point_of_sale`).
    pub async fn _get_light_group_xmlids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from_vec(LIGHT_GROUP_XMLIDS.iter().map(|xid| Value::from(*xid)))))
    }
}

/// The body of `_get_light_group_xmlids` (res_groups.py:442).
const LIGHT_GROUP_XMLIDS: &[&str] = &[
    "base.group_user",
    "base.group_portal",
    "base.group_public",
    "base.group_everyone",
    "base.group_no_one",
    "base.group_multi_currency",
    "base.default_user_group",
    "base.group_multi_company",
];

odoo_orm::method! {
    /// `_apply_group_regular(self)` (res_groups.py:459).
    pub async fn _apply_group_regular(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        apply_group_regular(recs).await?;
        Ok(Ret::None)
    }
}

/// The body of `_apply_group_regular` (res_groups.py:459).
async fn apply_group_regular(recs: &Records) -> OdooResult<()> {
    let definitions = set_definitions(recs).await?;
    let Some(group_user_regular_id) = definition_id(&definitions, "base.group_user_regular") else {
        return Ok(());
    };

    // All groups not marked as light are regular
    let light_group_ids: HashSet<i64> = LIGHT_GROUP_XMLIDS
        .iter()
        .filter_map(|xid| definition_id(&definitions, xid))
        .collect();
    let all_group_ids = definitions.get_all_ids();
    let mut regular_group_ids: HashSet<i64> = all_group_ids.into_iter().collect();
    regular_group_ids.retain(|gid| !light_group_ids.contains(gid) && *gid != group_user_regular_id);
    // ``base.default_user_group`` is a container of the groups granted to new
    // users, not a functional access group held for its own rights.
    if let Some(default_user_group_id) = definition_id(&definitions, "base.default_user_group") {
        regular_group_ids.remove(&default_user_group_id);
    }

    // The group is only applied to groups with the fewest rights for each privilege.
    let hierarchy = match recs.call("_get_view_group_hierarchy", &[], &Object::new()).await? {
        Ret::Value(value) => value,
        _ => return Err(OdooError::internal("_get_view_group_hierarchy did not return a value")),
    };
    let ids = regular_implied_ids(&hierarchy, &regular_group_ids)?;

    // save
    let group_user_regular = recs.browse(group_user_regular_id);
    let current: HashSet<i64> = group_user_regular.recs("implied_by_ids").await?.int_ids()?.into_iter().collect();
    if ids.iter().copied().collect::<HashSet<i64>>() != current {
        group_user_regular
            .with_context(vals! {"apply_regular_group": REGULAR_VALUE})
            .set("implied_by_ids", m2m_set(&ids))
            .await?;
    }
    Ok(())
}

/// The ordering and privilege-deduplication of `_apply_group_regular`
/// (res_groups.py:480-489), factored out of the recordset walk: the group ids
/// `base.group_user_regular` implies, given the view-group hierarchy and the
/// regular group ids.
fn regular_implied_ids(hierarchy: &Value, regular_group_ids: &HashSet<i64>) -> OdooResult<Vec<i64>> {
    let data_privileges = hierarchy
        .get("privileges")
        .and_then(Value::as_object)
        .ok_or_else(|| OdooError::internal("_get_view_group_hierarchy: missing 'privileges'"))?;
    let data_groups = hierarchy
        .get("groups")
        .and_then(Value::as_object)
        .ok_or_else(|| OdooError::internal("_get_view_group_hierarchy: missing 'groups'"))?;
    let group_entry = |gid: i64| -> OdooResult<&Object> {
        data_groups
            .get(&gid.to_string())
            .and_then(Value::as_object)
            .ok_or_else(|| OdooError::internal(format!("_get_view_group_hierarchy: missing group {gid}")))
    };
    // Python sort key: `(pid := data_groups[gid]['privilege_id']) and
    // data_privileges[pid]['group_ids'].index(gid)` -- `False` (0) when the
    // group has no privilege, else the rank of the group in its privilege.
    let rank_of = |gid: i64| -> OdooResult<(bool, i64)> {
        let pid = group_entry(gid)?.get("privilege_id").and_then(Value::as_i64).filter(|pid| *pid != 0);
        Ok(match pid {
            Some(pid) => {
                let index = data_privileges
                    .get(&pid.to_string())
                    .and_then(Value::as_object)
                    .and_then(|privilege| privilege.get("group_ids"))
                    .and_then(Value::as_slice)
                    .and_then(|ids| ids.iter().position(|id| id.as_i64() == Some(gid)))
                    .map(|index| index as i64)
                    .ok_or_else(|| OdooError::internal(format!(
                        "_get_view_group_hierarchy: group {gid} missing from privilege {pid}"
                    )))?;
                (true, index)
            }
            None => (false, 0),
        })
    };
    let mut regular_sorted_ids: Vec<i64> = regular_group_ids.iter().copied().collect();
    let mut ranks: Vec<(i64, (bool, i64))> = Vec::with_capacity(regular_sorted_ids.len());
    for gid in &regular_sorted_ids {
        ranks.push((*gid, rank_of(*gid)?));
    }
    ranks.sort_by_key(|(_, rank)| *rank); // a stable sort, like Python's sorted()
    regular_sorted_ids = ranks.into_iter().map(|(gid, _)| gid).collect();

    let mut privilege_ids: HashSet<i64> = HashSet::new();
    let mut ids: Vec<i64> = Vec::new();
    for gid in regular_sorted_ids {
        let entry = group_entry(gid)?;
        let pid = entry.get("privilege_id").and_then(Value::as_i64).filter(|pid| *pid != 0);
        let implied_regular = entry
            .get("implied_ids")
            .and_then(Value::as_slice)
            .map(|ids| ids.iter().filter_map(Value::as_i64).any(|id| regular_group_ids.contains(&id)))
            .unwrap_or(false);
        match pid {
            None => ids.push(gid),
            Some(pid) => {
                if !implied_regular {
                    ids.push(gid);
                } else if privilege_ids.insert(pid) {
                    ids.push(gid);
                }
            }
        }
    }
    Ok(ids)
}

odoo_orm::method! {
    /// `_is_light_groups(self)` (res_groups.py:497): check if the set of
    /// groups provided is light or not.
    pub async fn _is_light_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let definitions = set_definitions(recs).await?;
        // Python: `{group_definitions.get_id(xid) for xid in ...}` -- a set that
        // may hold None entries; the subset check below is unaffected
        let light_groups: HashSet<i64> =
            LIGHT_GROUP_XMLIDS.iter().filter_map(|xid| definition_id(&definitions, xid)).collect();
        let mine: HashSet<i64> = recs.ids().iter().filter_map(Id::as_i64).collect();
        Ok(Ret::Value(Value::from(mine.is_subset(&light_groups))))
    }
}

odoo_orm::method! {
    /// `_reduce_to_light_groups(self)` (res_groups.py:503): reduce the group
    /// recordset to its light-group equivalents. Groups in `self` that are
    /// already light groups (or implied by them) are retained. Non-light
    /// groups are mapped to their closest implied light group belonging to
    /// the same privilege hierarchy. see: `_get_light_group_xmlids`.
    pub async fn _reduce_to_light_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let definitions = set_definitions(recs).await?;
        let light_group_ids: Vec<i64> =
            LIGHT_GROUP_XMLIDS.iter().filter_map(|xid| definition_id(&definitions, xid)).collect();
        let light_groups = recs.browse(light_group_ids);

        let hierarchy = match recs.call("_get_view_group_hierarchy", &[], &Object::new()).await? {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_get_view_group_hierarchy did not return a value")),
        };
        let data_privileges = hierarchy
            .get("privileges")
            .and_then(Value::as_object)
            .ok_or_else(|| OdooError::internal("_get_view_group_hierarchy: missing 'privileges'"))?;
        let data_groups = hierarchy
            .get("groups")
            .and_then(Value::as_object)
            .ok_or_else(|| OdooError::internal("_get_view_group_hierarchy: missing 'groups'"))?;
        let group_privilege = |gid: i64| -> OdooResult<Value> {
            data_groups
                .get(&gid.to_string())
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("_get_view_group_hierarchy: missing group {gid}")))?
                .get("privilege_id")
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("_get_view_group_hierarchy: group {gid} has no privilege_id")))
        };

        // Keep only the light groups.
        // We then add the light groups according to the privilege hierarchy
        let mut result = recs.intersect(&light_groups)?;

        for group in recs.difference(&light_groups)?.iter() {
            let gid = group.id()?.as_i64().unwrap_or(0);
            let privilege_id = group_privilege(gid)?;
            if !privilege_id.is_truthy() {
                continue;
            }
            // The intermediaries who are light are ordered to have the valid
            // group with the most rights.
            let intermediates = group.recs("all_implied_ids").await?.intersect(&light_groups)?;
            let mut sorted_intermediates: Vec<(usize, Id)> = Vec::new();
            for intermediate in intermediates.iter() {
                let intermediate_gid = intermediate.id()?.as_i64().unwrap_or(0);
                let intermediate_privilege = group_privilege(intermediate_gid)?;
                if intermediate_privilege.py_eq(&privilege_id) {
                    let index = data_privileges
                        .get(&privilege_id.to_string())
                        .and_then(Value::as_object)
                        .and_then(|privilege| privilege.get("group_ids"))
                        .and_then(Value::as_slice)
                        .and_then(|ids| ids.iter().position(|id| id.as_i64() == Some(intermediate_gid)))
                        .ok_or_else(|| OdooError::internal(format!(
                            "_get_view_group_hierarchy: group {intermediate_gid} missing from privilege {}",
                            privilege_id.py_repr(),
                        )))?;
                    sorted_intermediates.push((index, intermediate.id()?));
                }
            }
            sorted_intermediates.sort_by_key(|(index, _)| *index); // a stable sort, like Python's sorted()
            if let Some((_, first)) = sorted_intermediates.first() {
                result = result.union_one(&recs.browse(vec![first.clone()]))?;
            }
        }

        Ok(Ret::Records(result))
    }
}

odoo_orm::method! {
    /// `_get_group_definitions(self)` (res_groups.py:581, `@api.model`,
    /// `@api.ormcache(cache='groups')`): return the definition of all the
    /// groups as a `SetDefinitions` (Python) -- the port returns its data dict
    /// `{group_id: {"refs": [...], "supersets": [...], "disjoints": [...]}}`.
    pub async fn _get_group_definitions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(get_group_definitions_data(recs).await?))
    }
}

odoo_orm::method! {
    /// `_compute_view_group_hierarchy(self)` (res_groups.py:539).
    pub async fn _compute_view_group_hierarchy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let hierarchy = match recs.call("_get_view_group_hierarchy", &[], &Object::new()).await? {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_get_view_group_hierarchy did not return a value")),
        };
        recs.set("view_group_hierarchy", hierarchy).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_view_group_hierarchy(self)` (res_groups.py:544, `@api.model`,
    /// `@api.ormcache('self.env.lang', cache='groups')`). The Python dict keys
    /// are record ids; they travel stringified.
    pub async fn _get_view_group_hierarchy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(get_view_group_hierarchy(recs).await?))
    }
}

/// The body of `_get_view_group_hierarchy` (res_groups.py:544).
async fn get_view_group_hierarchy(recs: &Records) -> OdooResult<Value> {
    let mut data_groups = Object::new();
    for group in recs.search(&v!([]), 0, None, None).await?.iter() {
        let gid = group.id()?.as_i64().unwrap_or(0);
        data_groups.insert(
            gid.to_string(),
            v!({
                "id": gid,
                "name": group.get("name").await?,
                "comment": group.get("comment").await?,
                "privilege_id": group.get("privilege_id").await?,
                "disjoint_ids": Value::from_vec(group.recs("disjoint_ids").await?.int_ids()?),
                "implied_ids": Value::from_vec(group.recs("implied_ids").await?.int_ids()?),
                "all_implied_ids": Value::from_vec(group.recs("all_implied_ids").await?.int_ids()?),
                "all_implied_by_ids": Value::from_vec(group.recs("all_implied_by_ids").await?.int_ids()?),
            }),
        );
    }

    let mut data_privileges = Object::new();
    for privilege in recs.model("res.groups.privilege").search(&v!([]), 0, None, None).await?.iter() {
        let pid = privilege.id()?.as_i64().unwrap_or(0);
        let group_ids = privilege.recs("group_ids").await?;
        // Python: `privilege.group_ids.sorted(lambda g:
        //     (len(g.all_implied_ids & privilege.group_ids) if g.privilege_id else 0,
        //      g.sequence, g.id))`
        let mut keys: Vec<((i64, i64, i64), Id)> = Vec::with_capacity(group_ids.len());
        for g in group_ids.iter() {
            let count = if g.get("privilege_id").await?.is_truthy() {
                g.recs("all_implied_ids").await?.intersect(&group_ids)?.len() as i64
            } else {
                0
            };
            let sequence = g.get("sequence").await?.to_i64().unwrap_or(0);
            let gid = g.id()?.as_i64().unwrap_or(0);
            keys.push(((count, sequence, gid), g.id()?));
        }
        keys.sort_by(|(a, _), (b, _)| a.cmp(b)); // a stable sort, like Python's sorted()
        data_privileges.insert(
            pid.to_string(),
            v!({
                "id": pid,
                "name": privilege.get("name").await?,
                "category_id": privilege.get("category_id").await?,
                "description": privilege.get("description").await?,
                "placeholder": privilege.get("placeholder").await?,
                "group_ids": Value::from_vec(keys.into_iter().map(|(_, id)| id.to_value())),
            }),
        );
    }

    let mut data_categories: Vec<Value> = Vec::new();
    let categories = recs
        .model("ir.module.category")
        .search(&v!([v!(["privilege_ids.group_ids", "!=", false])]), 0, None, None)
        .await?;
    for category in categories.iter() {
        let privilege_ids = category
            .recs("privilege_ids")
            .await?
            .sorted(Some("sequence"), false)
            .await?
            .filtered_field("group_ids")
            .await?;
        let cid = category.id()?.as_i64().unwrap_or(0);
        data_categories.push(v!({
            "id": cid,
            "name": category.get("name").await?,
            "privilege_ids": Value::from_vec(privilege_ids.int_ids()?),
        }));
    }

    Ok(v!({
        "groups": Value::Object(data_groups),
        "privileges": Value::Object(data_privileges),
        "categories": Value::from_vec(data_categories),
    }))
}

odoo_orm::method! {
    /// `_is_feature_enabled(self, group_reference)` (res_groups.py:596,
    /// `@api.model`).
    pub async fn _is_feature_enabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let group_reference: String = p.get("group_reference", String::new())?;
        p.done()?;
        let user = recs.model("res.users").sudo(true).browse(odoo::init::SUPERUSER_ID);
        Ok(user.call("_has_group", &[v!(group_reference)], &Object::new()).await?)
    }
}

odoo_orm::method! {
    /// `_compute_all_users_count(self)` (res_groups.py:600).
    pub async fn _compute_all_users_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for group in recs.iter() {
            let count = group.recs("all_user_ids").await?.len() as i64;
            group.set("all_users_count", count).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_access_count(self)` (res_groups.py:605).
    pub async fn _compute_access_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for group in recs.iter() {
            let count = group.recs("access_ids").await?.len() as i64;
            group.set("access_count", count).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_show_all_users(self)` (res_groups.py:609).
    pub async fn action_show_all_users(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let display_name = recs.get("display_name").await?.to_string();
        let form_view = recs
            .env()
            .ref_("base.view_users_form", true)
            .await?
            .ok_or_else(|| OdooError::internal("base.view_users_form not found"))?;
        let ids = recs.ids().iter().map(Id::to_value).collect::<Vec<_>>();
        Ok(Ret::Value(v!({
            "name": format!("Users and implied users of {display_name}"),
            "res_model": "res.users",
            "type": "ir.actions.act_window",
            "views": v!([v!([false, "list"]), v!([form_view.id()?.to_value(), "form"])]),
            "context": v!({"create": false, "delete": false}),
            "domain": v!([v!(["all_group_ids", "in", Value::from_vec(ids)])]),
            "target": "current",
        })))
    }
}

odoo_orm::method! {
    /// `action_view_implied_ids(self)` (res_groups.py:621).
    pub async fn action_view_implied_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let ids = recs.ids().iter().map(Id::to_value).collect::<Vec<_>>();
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Implying Groups",
            "res_model": "res.groups",
            "views": v!([v!([false, "list"]), v!([false, "form"])]),
            "domain": v!([v!(["implied_by_ids", "in", Value::from_vec(ids)])]),
        })))
    }
}

odoo_orm::method! {
    /// `action_view_implied_by_ids(self)` (res_groups.py:631).
    pub async fn action_view_implied_by_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let ids = recs.ids().iter().map(Id::to_value).collect::<Vec<_>>();
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Implied Groups",
            "res_model": "res.groups",
            "views": v!([v!([false, "list"]), v!([false, "form"])]),
            "domain": v!([v!(["implied_ids", "in", Value::from_vec(ids)])]),
        })))
    }
}

odoo_orm::method! {
    /// `action_view_access_ids(self)` (res_groups.py:641).
    pub async fn action_view_access_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let ids = recs.ids().iter().map(Id::to_value).collect::<Vec<_>>();
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Access Rules",
            "res_model": "ir.access",
            "views": v!([v!([false, "list"]), v!([false, "kanban"]), v!([false, "form"])]),
            "domain": v!([v!(["group_id", "in", Value::from_vec(ids)])]),
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small group-definition data dict, in the wire form of
    /// `_get_group_definitions`: 1 implies 2, 3 is standalone and disjoint
    /// with 4.
    fn definitions_data() -> Value {
        v!({
            "1": v!({"refs": v!(["base.group_user"]), "supersets": v!([2]), "disjoints": v!([])}),
            "2": v!({"refs": v!(["base.group_manager"]), "supersets": v!([]), "disjoints": v!([])}),
            "3": v!({"refs": v!(["base.group_a"]), "supersets": v!([]), "disjoints": v!([4])}),
            "4": v!({"refs": v!(["base.group_b"]), "supersets": v!([]), "disjoints": v!([])}),
        })
    }

    #[test]
    fn test_set_definitions_from_value() {
        let definitions = set_definitions_from_value(&definitions_data()).unwrap();
        // the refs resolve to the group ids
        assert_eq!(definitions.get_id("base.group_user"), Some(LeafId::Id(1)));
        assert_eq!(definitions.get_id("base.group_manager"), Some(LeafId::Id(2)));
        assert_eq!(definitions.get_id("missing"), None);
        // the transitive closure of the implications
        assert_eq!(definitions.get_superset_ids(&[1]), vec![2]);
        assert_eq!(definitions.get_subset_ids(&[2]), vec![1]);
        assert!(definitions.get_superset_ids(&[2]).is_empty());
        // the disjoint relation
        assert_eq!(definitions.get_disjoint_ids(&[3]), vec![4]);
        assert_eq!(definitions.get_disjoint_ids(&[4]), vec![3]);
        assert_eq!(definitions.get_all_ids(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn test_set_definitions_from_value_rejects_bad_data() {
        assert!(set_definitions_from_value(&v!([])).is_err(), "a list is not a dict");
        assert!(set_definitions_from_value(&v!({"x": v!([])})).is_err(), "a non-numeric key");
        assert!(set_definitions_from_value(&v!({"1": v!([])})).is_err(), "a non-dict entry");
    }

    #[test]
    fn test_light_group_xmlids() {
        // res_groups.py:442
        assert_eq!(
            LIGHT_GROUP_XMLIDS,
            &[
                "base.group_user",
                "base.group_portal",
                "base.group_public",
                "base.group_everyone",
                "base.group_no_one",
                "base.group_multi_currency",
                "base.default_user_group",
                "base.group_multi_company",
            ]
        );
    }

    #[test]
    fn test_is_light_groups_subset() {
        // res_groups.py:497 -- `set(self.ids) <= light_groups`
        let definitions = set_definitions_from_value(&definitions_data()).unwrap();
        let light: HashSet<i64> = ["base.group_user", "base.group_manager"]
            .iter()
            .filter_map(|xid| definition_id(&definitions, xid))
            .collect();
        // both ids are light
        let mine: HashSet<i64> = [1, 2].into_iter().collect();
        assert!(mine.is_subset(&light));
        // group 3 is not light
        let mine: HashSet<i64> = [1, 3].into_iter().collect();
        assert!(!mine.is_subset(&light));
        // an empty recordset is light
        let mine: HashSet<i64> = HashSet::new();
        assert!(mine.is_subset(&light));
    }

    #[test]
    fn test_search_full_name_domains() {
        // res_groups.py:198 -- a plain name (the any! value travels as the
        // legacy list of the subdomain)
        let domain = search_full_name_domain("=", &v!("Foo")).unwrap();
        assert_eq!(
            Value::from_vec(domain.iter_legacy()),
            v!([
                "|", "|",
                v!(["name", "=", "Foo"]),
                v!(["name", "=", "Foo"]),
                v!(["privilege_id", "any!", v!([v!(["name", "=", "Foo"])])])
            ]),
        );

        // a "Privilege / Group" name splits the operand -- the full name is
        // searched twice (raw, then via make_operand), then the split form;
        // the legacy form is flat (the AND appends its operator and children)
        let domain = search_full_name_domain("ilike", &v!("Settings / Admin")).unwrap();
        assert_eq!(
            Value::from_vec(domain.iter_legacy()),
            v!([
                "|", "|",
                v!(["name", "ilike", "Settings / Admin"]),
                v!(["name", "ilike", "Settings / Admin"]),
                "&",
                v!(["privilege_id", "any!", v!([v!(["name", "ilike", "Settings"])])]),
                v!(["name", "ilike", "Admin"])
            ]),
        );

        // a name starting with '/' has no privilege part
        let domain = search_full_name_domain("=", &v!("/Admin")).unwrap();
        assert_eq!(
            Value::from_vec(domain.iter_legacy()),
            v!(["|", v!(["name", "=", "/Admin"]), v!(["name", "=", "/Admin"])]),
        );

        // a list operand: the items become lists, falsy items are skipped
        let domain = search_full_name_domain("in", &v!(["Foo", ""])).unwrap();
        assert_eq!(
            Value::from_vec(domain.iter_legacy()),
            v!([
                "|", "|",
                v!(["name", "in", v!(["Foo", ""])]),
                v!(["name", "in", v!(["Foo"])]),
                v!(["privilege_id", "any!", v!([v!(["name", "in", v!(["Foo"])])])])
            ]),
        );

        // the negative operators are refused (Python: NotImplemented)
        assert!(search_full_name_domain("not in", &v!("Foo")).is_err());
        assert!(search_full_name_domain("!=" , &v!("Foo")).is_err());

        // a non-string operand is a TypeError
        assert!(search_full_name_domain("=", &v!(3)).is_err());
    }

    #[test]
    fn test_search_all_implied_domains() {
        // res_groups.py:369 -- `id in [value + subsets(value)]`; in the data,
        // only group 2 has 1 as a subset, so subsets([2]) == [1] and
        // subsets([1]) == []
        let definitions = set_definitions_from_value(&definitions_data()).unwrap();
        let domain = search_all_implied_domain(&definitions, "in", &v!([2]), false).unwrap();
        assert_eq!(Value::from_vec(domain.iter_legacy()), v!([v!(["id", "in", v!([2, 1])])]));
        let domain = search_all_implied_domain(&definitions, "not in", &v!([1]), false).unwrap();
        assert_eq!(Value::from_vec(domain.iter_legacy()), v!([v!(["id", "not in", v!([1])])]));

        // res_groups.py:389 -- `id in [value + supersets(value)]`
        let domain = search_all_implied_domain(&definitions, "in", &v!([1]), true).unwrap();
        assert_eq!(Value::from_vec(domain.iter_legacy()), v!([v!(["id", "in", v!([1, 2])])]));

        // the other operators are refused (Python: NotImplemented)
        assert!(search_all_implied_domain(&definitions, "any", &v!([1]), false).is_err());
        assert!(search_all_implied_domain(&definitions, "=", &v!([1]), true).is_err());
        // a non-list value is refused
        assert!(search_all_implied_domain(&definitions, "in", &v!("x"), false).is_err());
    }

    #[test]
    fn test_looks_like_domain() {
        // the legacy list form of a Domain: triples
        assert!(looks_like_domain(&v!([v!(["share", "=", true])])));
        assert!(looks_like_domain(&v!([v!(["a", "=", 1]), v!(["b", "=", 2])])));
        // a list of ids is not a domain
        assert!(!looks_like_domain(&v!([1, 2, 3])));
        assert!(!looks_like_domain(&v!([])));
        assert!(!looks_like_domain(&v!(1)));
    }

    #[test]
    fn test_regular_implied_ids() {
        // res_groups.py:459 -- the ordering and privilege deduplication.
        // Groups with no implied regular group go through the first branch
        // (`not (set(implied) & regular)`), the second one keeps only the
        // first implying group of each privilege.
        let hierarchy = v!({
            "groups": v!({
                // p1 ranks g10 < g11 < g12 < g13; g10 implies g11 and g12
                // implies g13 (both regular); g20 has no privilege
                "10": v!({"privilege_id": 1, "implied_ids": v!([11])}),
                "11": v!({"privilege_id": 1, "implied_ids": v!([])}),
                "12": v!({"privilege_id": 1, "implied_ids": v!([13])}),
                "13": v!({"privilege_id": 1, "implied_ids": v!([])}),
                "20": v!({"privilege_id": null, "implied_ids": v!([])}),
            }),
            "privileges": v!({
                "1": v!({"group_ids": v!([10, 11, 12, 13])}),
            }),
        });
        let ids = regular_implied_ids(&hierarchy, &HashSet::from([10, 11, 12, 13, 20])).unwrap();
        // g20 (no privilege); g10 (first implying group of p1); g11 and g13
        // (no implied regular group); g12 is dropped (p1 was already kept)
        assert_eq!(ids.len(), 4);
        assert!(ids.contains(&20));
        assert!(ids.contains(&10));
        assert!(ids.contains(&11));
        assert!(ids.contains(&13));
        assert!(!ids.contains(&12));

        // without any implication, every group of the privilege is kept
        let hierarchy = v!({
            "groups": v!({
                "10": v!({"privilege_id": 1, "implied_ids": v!([])}),
                "11": v!({"privilege_id": 1, "implied_ids": v!([])}),
            }),
            "privileges": v!({"1": v!({"group_ids": v!([10, 11])})}),
        });
        let ids = regular_implied_ids(&hierarchy, &HashSet::from([10, 11])).unwrap();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&10) && ids.contains(&11));
    }

    #[test]
    fn test_regular_implied_ids_missing_group() {
        // a group missing from the hierarchy is an honest failure (Python
        // would raise a KeyError)
        let hierarchy = v!({"groups": v!({}), "privileges": v!({})});
        assert!(regular_implied_ids(&hierarchy, &HashSet::from([10])).is_err());
    }

    #[test]
    fn test_registered_methods_match_the_python_file() {
        let groups = ResGroups;
        let names: Vec<&str> = groups.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_check_disjoint_groups",
                "_check_inherited_view_groups",
                "_check_user_disjoint_groups",
                "_check_at_least_one_administrator",
                "_unlink_except_settings_group",
                "_compute_full_name",
                "_search_full_name",
                "_search",
                "write",
                "create",
                "unlink",
                "_ensure_xml_id",
                "_compute_all_user_ids",
                "_inverse_all_user_ids",
                "_search_all_user_ids",
                "_compute_implied_count",
                "_compute_all_implied_ids",
                "_search_all_implied_ids",
                "_compute_implied_by_count",
                "_compute_all_implied_by_ids",
                "_search_all_implied_by_ids",
                "_get_user_type_groups",
                "_compute_disjoint_ids",
                "_apply_group",
                "_remove_group",
                "_get_internal_group_ids",
                "_get_light_group_xmlids",
                "_apply_group_regular",
                "_is_light_groups",
                "_reduce_to_light_groups",
                "_compute_view_group_hierarchy",
                "_get_view_group_hierarchy",
                "_get_group_definitions",
                "_is_feature_enabled",
                "_compute_all_users_count",
                "_compute_access_count",
                "action_show_all_users",
                "action_view_implied_ids",
                "action_view_implied_by_ids",
                "action_view_access_ids",
            ]
        );
        // the ormcache flags (res_groups.py:543, :580)
        let methods = groups.methods();
        let hierarchy = methods.iter().find(|m| m.name == "_get_view_group_hierarchy").unwrap();
        assert!(matches!(&hierarchy.flags.ormcache, Some(spec) if spec.cache_name == "groups"));
        let definitions = methods.iter().find(|m| m.name == "_get_group_definitions").unwrap();
        assert!(matches!(&definitions.flags.ormcache, Some(spec) if spec.cache_name == "groups"));
        // the ondelete flag of _unlink_except_settings_group (res_groups.py:181)
        let ondelete = methods.iter().find(|m| m.name == "_unlink_except_settings_group").unwrap();
        assert!(ondelete.flags.ondelete.is_some());
    }

    #[test]
    fn test_fields_match_the_python_file() {
        let fields = ResGroups.fields();
        let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "user_ids",
                "all_user_ids",
                "all_users_count",
                "access_ids",
                "access_count",
                "menu_access",
                "view_access",
                "comment",
                "full_name",
                "share",
                "api_key_duration",
                "sequence",
                "privilege_id",
                "view_group_hierarchy",
                "implied_ids",
                "implied_count",
                "all_implied_ids",
                "implied_by_ids",
                "implied_by_count",
                "all_implied_by_ids",
                "disjoint_ids",
            ]
        );
        // the recursive flags (res_groups.py:79, :85)
        let all_implied = fields.iter().find(|f| f.name == "all_implied_ids").unwrap();
        assert_eq!(all_implied.recursive, Some(true));
        let all_implied_by = fields.iter().find(|f| f.name == "all_implied_by_ids").unwrap();
        assert_eq!(all_implied_by.recursive, Some(true));
        // the meta
        let meta = ResGroups.meta();
        assert_eq!(meta.name.as_deref(), Some("res.groups"));
        assert_eq!(meta.rec_name.as_deref(), Some("full_name"));
        assert_eq!(meta.order.as_deref(), Some("privilege_id, sequence, name, id"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "check_api_key_duration");
        assert_eq!(meta.sql_constraints[0].definition, "CHECK(api_key_duration >= 0)");
    }

    #[test]
    fn test_defs_lists_both_python_files() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![Some("res.groups".to_string()), Some("res.groups.privilege".to_string())]
        );
    }
}
