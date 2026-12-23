//! Port of `odoo/addons/analytic/models/analytic_plan.py`: the
//! `account.analytic.plan` model (analytic_plan.py:11-442) and the
//! `account.analytic.applicability` model (:445-496).
//!
//! The dynamic column names of the plans (`_column_name`, the
//! `account_id` / `x_plan{id}_id` fields created on the models of the
//! `analytic.plan.fields.mixin`) travel through dynamic calls; the plan
//! recordsets of `_get_all_plans` cross the `Value` boundary as ids (contract
//! §14): the registered `_get_all_plans` returns
//! `[project_plan_ids, other_plans_ids]`.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_tools::sql::{create_index, make_index_name};
use odoo_orm::fields::{MethodSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{ids_value, m2o_id_value, ret_records, ret_required, ret_value};

/// `re.search(r'\d+', root_name)` of `_is_subplan_field_used`
/// (analytic_plan.py:293).
static PLAN_ID_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\d+").expect("PLAN_ID_RE compiles"));

/// The `cr.cache` key of `get_relevant_plans` (analytic_plan.py:215).
const RELEVANT_PLANS_CACHE_KEY: &str = "get_relevant_plans";

/// `randint(1, 11)` of `_default_color` (analytic_plan.py:19). The `rand`
/// crate is not a dependency of this unit; a xorshift generator seeded from
/// the clock and the stack address stands in (this is a UI color, not
/// security-sensitive data -- the same stand-in as base/res_partner.rs).
fn randint_1_11() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E3779B97F4A7C15)
        ^ (&randint_1_11 as *const _ as usize as u64);
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    (seed % 11 + 1) as i64
}

/// `default=lambda self: self.env.company` (analytic_plan.py:470).
fn default_company_id() -> MethodSpec {
    MethodSpec::Default(std::sync::Arc::new(|recs: &Records| {
        Box::pin(async move {
            let company = recs.env().company().await?;
            m2o_id_value(&company)
        })
    }))
}

/// `self.env.cr.cache.pop('get_relevant_plans', None)`
/// (analytic_plan.py:275, 406, 411, 475, 479, 484).
pub(super) fn pop_relevant_plans_cache(recs: &Records) {
    recs.env()
        .cr()
        .cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(RELEVANT_PLANS_CACHE_KEY);
}

/// `_get_all_plans(self)` (analytic_plan.py:110) as a Rust call for the unit:
/// the two recordsets (the project plan and the other root plans). Python
/// always goes through `self.env['account.analytic.plan']._get_all_plans()`,
/// so the call is made on the plan model whatever ``recs`` is.
pub(super) async fn get_all_plans(recs: &Records) -> OdooResult<(Records, Records)> {
    let plans = recs.env().model("account.analytic.plan");
    let ret = plans.call("__get_all_plans", &[], &Object::new()).await?;
    let pair = ret_required(ret, "account.analytic.plan.__get_all_plans")?;
    let parts = pair
        .as_slice()
        .filter(|parts| parts.len() == 2)
        .ok_or_else(|| OdooError::internal("__get_all_plans() did not return (project_id, other_ids)"))?
        .to_vec();
    let project_ids: Vec<Id> = parts[0]
        .to_i64()
        .map(|id| vec![Id::Db(id)])
        .unwrap_or_default();
    let other_ids: Vec<Id> = parts[1]
        .as_slice()
        .unwrap_or_default()
        .iter()
        .filter_map(|id| id.to_i64().map(Id::Db))
        .collect();
    Ok((plans.browse(project_ids), plans.browse(other_ids)))
}

// ---------------------------------------------------------------------------
// `AccountAnalyticPlan` (analytic_plan.py:11).
// ---------------------------------------------------------------------------

/// `account.analytic.plan` (`models.Model`): the analytic plans, a tree whose
/// root plans are stored as dynamic columns on the models of the
/// `analytic.plan.fields.mixin`.
pub struct AccountAnalyticPlan;

impl ModelDef for AccountAnalyticPlan {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.analytic.plan") // _name
            .description("Analytic Plan") // _description
            .parent_store() // _parent_store = True
            .rec_name("complete_name") // _rec_name
            .order("sequence asc, id") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).translate(true).inverse("_inverse_name"),
            FieldDef::text("description").string("Description"),
            FieldDef::many2one("parent_id", "account.analytic.plan")
                .string("Parent")
                .inverse("_inverse_parent_id")
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull)
                .ondelete("cascade")
                .domain("['!', ('id', 'child_of', id)]"),
            FieldDef::char("parent_path").index(odoo_orm::fields::IndexSpec::BTree),
            FieldDef::many2one("root_id", "account.analytic.plan")
                .compute("_compute_root_id")
                .search("_search_root_id"),
            FieldDef::one2many("children_ids", "account.analytic.plan", "parent_id").string("Childrens"),
            FieldDef::integer("children_count")
                .string("Children Plans Count")
                .compute("_compute_children_count"),
            FieldDef::char("complete_name")
                .string("Complete Name")
                .compute("_compute_complete_name")
                .recursive(true)
                .store(true),
            FieldDef::one2many("account_ids", "account.analytic.account", "plan_id").string("Accounts"),
            FieldDef::integer("account_count")
                .string("Analytic Accounts Count")
                .compute("_compute_analytic_account_count"),
            FieldDef::integer("all_account_count")
                .string("All Analytic Accounts Count")
                .compute("_compute_all_analytic_account_count"),
            FieldDef::integer("color")
                .string("Color")
                .default(MethodSpec::Default(std::sync::Arc::new(|_recs: &Records| {
                    // `_default_color` (analytic_plan.py:18): `randint(1, 11)`
                    Box::pin(async move { Ok(Value::from(randint_1_11())) })
                }))),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::selection(
                "default_applicability",
                SelectionSpec::Static(vec![
                    ("optional".to_string(), "Optional".to_string()),
                    ("mandatory".to_string(), "Mandatory".to_string()),
                    ("unavailable".to_string(), "Unavailable".to_string()),
                ]),
            )
            .string("Default Applicability")
            .readonly(false)
            .company_dependent(),
            FieldDef::one2many("applicability_ids", "account.analytic.applicability", "analytic_plan_id")
                .string("Applicability")
                .domain("[('company_id', '=', current_company_id)]"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.ormcache()
            Method::new("__get_all_plans", __get_all_plans).ormcache("default", &[]),
            Method::new("_get_all_plans", _get_all_plans),
            Method::new("_strict_column_name", _strict_column_name),
            Method::new("_column_name", _column_name),
            Method::new("_inverse_name", _inverse_name),
            Method::new("_inverse_parent_id", _inverse_parent_id),
            Method::new("_compute_root_id", _compute_root_id).depends(&["parent_id", "parent_path"]),
            Method::new("_search_root_id", _search_root_id),
            Method::new("_compute_complete_name", _compute_complete_name)
                .depends(&["name", "parent_id.complete_name"]),
            Method::new("_compute_analytic_account_count", _compute_analytic_account_count)
                .depends(&["account_ids"]),
            Method::new("_compute_all_analytic_account_count", _compute_all_analytic_account_count)
                .depends(&["account_ids", "children_ids"]),
            Method::new("_compute_children_count", _compute_children_count).depends(&["children_ids"]),
            Method::new("_onchange_parent_id", _onchange_parent_id).onchange(&["parent_id"]),
            Method::new("action_view_analytical_accounts", action_view_analytical_accounts),
            Method::new("action_view_children_plans", action_view_children_plans),
            // @api.model
            Method::new("get_relevant_plans", get_relevant_plans).model(),
            Method::new("_get_applicability", _get_applicability),
            Method::new("unlink", unlink),
            Method::new("_hierarchy_name", _hierarchy_name),
            Method::new("_is_subplan_field_used", _is_subplan_field_used),
            Method::new("_find_plan_column", _find_plan_column),
            Method::new("_find_related_field", _find_related_field),
            Method::new("_sync_all_plan_column", _sync_all_plan_column),
            Method::new("_sync_plan_column", _sync_plan_column),
            // @api.model_create_multi
            Method::new("create", create).model().create_multi(),
            Method::new("write", write),
        ]
    }
}

// --- the plan tree and its columns (analytic_plan.py:102-119) ---

method! {
    /// `__get_all_plans(self)` (analytic_plan.py:103): the id of the project
    /// plan (`analytic.project_plan` system parameter, `None` when unset) and
    /// the ids of the other root plans, cached in the registry ormcache.
    async fn __get_all_plans(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // project_plan = self.browse(self.env['ir.config_parameter'].sudo().get_int('analytic.project_plan'))
        let ret = recs
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_int", &[v!("analytic.project_plan")], &Object::new())
            .await?;
        let project_id = ret_value(ret, "ir.config_parameter.get_int")?;
        let project_plan = recs.browse(project_id.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default());
        if project_plan.is_empty() && recs.env().registry().ready {
            return Err(OdooError::user(
                "A 'Project' plan needs to exist and its id needs to be set as `analytic.project_plan` in the system variables",
            ));
        }
        let other_plans = recs
            .sudo(true)
            .search(&v!([v!(["parent_id", "=", false])]), 0, None, None)
            .await?
            .difference(&project_plan)?;
        // return project_plan.id, other_plans.ids -- `project_plan.id` is
        // `None` on the empty recordset; the ids travel instead of recordsets
        let project_id = match project_plan.ids() {
            [] => null,
            [id] => id.to_value(),
            _ => return Err(OdooError::internal("__get_all_plans: several project plans")),
        };
        Ok(Ret::Value(Value::Tuple(vec![project_id, ids_value(&other_plans)])))
    }
}

method! {
    /// `_get_all_plans(self)` (analytic_plan.py:110): `map(self.browse,
    /// self.__get_all_plans())` — the two recordsets cross as ids: the port
    /// returns `[project_plan_ids, other_plans_ids]`.
    async fn _get_all_plans(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = recs.call("__get_all_plans", &[], &Object::new()).await?;
        let pair = ret_required(ret, "account.analytic.plan.__get_all_plans")?;
        let parts = pair
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("__get_all_plans() did not return (project_id, other_ids)"))?
            .to_vec();
        let project_ids: Vec<Value> = match parts[0].to_i64() {
            Some(id) => vec![Value::Int(id)],
            None => Vec::new(),
        };
        Ok(Ret::Value(v!([project_ids, parts[1].clone()])))
    }
}

method! {
    /// `_strict_column_name(self)` (analytic_plan.py:113): the stored column
    /// of the plan — `account_id` for the project plan, `x_plan{id}_id`
    /// otherwise.
    async fn _strict_column_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let (project_plan, _other_plans) = get_all_plans(recs).await?;
        if recs == &project_plan {
            return Ok(Ret::Value(v!("account_id")));
        }
        Ok(Ret::Value(v!(format!("x_plan{}_id", recs.id()?.to_value()))))
    }
}

method! {
    /// `_column_name(self)` (analytic_plan.py:118): the column of the root
    /// plan (`self.root_id._strict_column_name()`).
    async fn _column_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let root_id = recs.recs("root_id").await?;
        Ok(root_id.call("_strict_column_name", &[], &Object::new()).await?)
    }
}

method! {
    /// `_inverse_name(self)` (analytic_plan.py:121).
    async fn _inverse_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_sync_all_plan_column", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_parent_id(self)` (analytic_plan.py:124).
    async fn _inverse_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_sync_all_plan_column", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_root_id(self)` (analytic_plan.py:128): the root plan is the
    /// first ancestor in the parent path, the plan itself at the root.
    async fn _compute_root_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for plan in recs.sudo(true).iter() {
            let parent_path = plan.get("parent_path").await?;
            let value = if parent_path.is_truthy() {
                let path = parent_path.to_string();
                // `int(plan.parent_path[:-1].split('/')[0])`
                let trimmed = &path[..path.len().saturating_sub(1)];
                let first = trimmed.split('/').next().unwrap_or_default();
                let id = first
                    .trim()
                    .parse::<i64>()
                    .map_err(|_| OdooError::internal(format!("invalid parent path {path:?}")))?;
                Value::Int(id)
            } else {
                // `plan.root_id = plan`
                plan.id()?.to_value()
            };
            plan.set("root_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_root_id(self, operator, value)` (analytic_plan.py:132): a
    /// prefix search in the parent path. Python returns `NotImplemented` for
    /// the other operators; the port returns `None`, which the domain
    /// machinery treats like the Python fallback (see the status file).
    async fn _search_root_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "=" {
            return Ok(Ret::None); // Python: return NotImplemented
        }
        Ok(Ret::Value(v!([v!(["parent_path", "=like", format!("{}/%", value)])])))
    }
}

method! {
    /// `_compute_complete_name(self)` (analytic_plan.py:138): the name with
    /// the ancestors, `parent / child`.
    async fn _compute_complete_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for plan in recs.iter() {
            let parent = plan.recs("parent_id").await?;
            let complete_name = if !parent.is_empty() {
                let parent_complete_name = parent.get("complete_name").await?.to_string();
                let name = plan.get("name").await?.to_string();
                Value::from(format!("{parent_complete_name} / {name}"))
            } else {
                plan.get("name").await?
            };
            plan.set("complete_name", complete_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_analytic_account_count(self)` (analytic_plan.py:146).
    async fn _compute_analytic_account_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for plan in recs.iter() {
            let accounts = plan.recs("account_ids").await?;
            plan.set("account_count", Value::from(accounts.len() as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_all_analytic_account_count(self)` (analytic_plan.py:151):
    /// the account count of the plan and of all its sub plans.
    async fn _compute_all_analytic_account_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.is_empty() {
            // Python: `self.all_account_count = 0; return` (an empty recordset)
            return Ok(Ret::None);
        }
        recs.env()
            .cr()
            .execute(
                r#"
            SELECT parent.id,
                   array_agg(child.id) as children_ids
              FROM account_analytic_plan parent
              JOIN account_analytic_plan child ON child.parent_path LIKE parent.parent_path || '%%'
             WHERE parent.id IN %s
          GROUP BY parent.id
        "#,
                &[Value::Tuple(recs.ids().iter().map(Id::to_value).collect())],
            )
            .await?;
        let rows = recs.env().cr().fetchall().await?;
        // all_children_ids = dict(rows)
        let mut all_children_ids: std::collections::HashMap<i64, Value> = std::collections::HashMap::new();
        for row in rows {
            let parent_id = row
                .first()
                .and_then(Value::as_i64)
                .ok_or_else(|| OdooError::internal("_compute_all_analytic_account_count: no parent id"))?;
            if let Some(children) = row.get(1) {
                all_children_ids.insert(parent_id, children.clone());
            }
        }
        // plans_count = dict(self.env['account.analytic.account']._read_group(...))
        let counts = recs
            .model("account.analytic.account")
            ._read_group(
                &v!([v!(["plan_id", "child_of", ids_value(recs)])]),
                &["plan_id".to_string()],
                &["id:count".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        let mut plans_count: std::collections::HashMap<i64, f64> = std::collections::HashMap::new();
        for row in counts {
            let parts = row.as_slice().unwrap_or_default();
            let plan_id = parts
                .first()
                .and_then(Value::to_i64)
                .ok_or_else(|| OdooError::internal("_compute_all_analytic_account_count: no plan id"))?;
            let count = parts.get(1).and_then(Value::to_f64).unwrap_or(0.0);
            plans_count.insert(plan_id, count);
        }
        for plan in recs.iter() {
            let plan_id = plan.id()?.to_value().to_i64().unwrap_or_default();
            let children = all_children_ids.get(&plan_id).cloned().unwrap_or_else(|| v!([]));
            let total: f64 = children
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|child| child.to_i64())
                .map(|child_id| plans_count.get(&child_id).copied().unwrap_or(0.0))
                .sum();
            plan.set("all_account_count", Value::from(total)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_children_count(self)` (analytic_plan.py:178).
    async fn _compute_children_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for plan in recs.iter() {
            let children = plan.recs("children_ids").await?;
            plan.set("children_count", Value::from(children.len() as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_parent_id(self)` (analytic_plan.py:183): the base plan
    /// cannot get a parent.
    async fn _onchange_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let (project_plan, __) = get_all_plans(recs).await?;
        // `self._origin.id == project_plan.id`
        let origin_id = recs.origin().ids().first().map(Id::to_value);
        let project_id = project_plan.ids().first().map(Id::to_value);
        if origin_id == project_id {
            let name = project_plan.get("name").await?.to_string();
            return Err(OdooError::user(format!(
                "You cannot add a parent to the base plan '{name}'"
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_view_analytical_accounts(self)` (analytic_plan.py:188).
    async fn action_view_analytical_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let plan_id = recs.id()?.to_value();
        Ok(Ret::Value(Value::Object(vals! {
            "type": "ir.actions.act_window",
            "res_model": "account.analytic.account",
            "domain": v!([v!(["plan_id", "child_of", plan_id.clone()])]),
            "context": vals! {"default_plan_id": plan_id},
            "name": "Analytical Accounts",
            "view_mode": "list,form",
        })))
    }
}

method! {
    /// `action_view_children_plans(self)` (analytic_plan.py:199).
    async fn action_view_children_plans(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let plan_id = recs.id()?.to_value();
        let color = recs.get("color").await?;
        Ok(Ret::Value(Value::Object(vals! {
            "type": "ir.actions.act_window",
            "res_model": "account.analytic.plan",
            "domain": v!([v!(["parent_id", "=", plan_id.clone()])]),
            "context": vals! {"default_parent_id": plan_id, "default_color": color},
            "name": "Analytical Plans",
            "view_mode": "list,form",
        })))
    }
}

/// The cache key of `get_relevant_plans` (Python: `frozendict(kwargs)`): the
/// JSON of the keyword arguments with sorted keys, so that the key does not
/// depend on the argument order.
fn relevant_plans_cache_key(kwargs: &Object) -> String {
    let mut keys: Vec<&String> = kwargs.keys().collect();
    keys.sort();
    let mut sorted = Object::new();
    for key in keys {
        sorted.insert(key.clone(), kwargs.get(key).cloned().unwrap_or(Value::Null));
    }
    serde_json::to_string(&Value::Object(sorted).to_json()).unwrap_or_default()
}

method! {
    /// `get_relevant_plans(self, **kwargs)` (analytic_plan.py:212): the list
    /// of plans that should be available, based on the applicabilities of the
    /// root plans; cached in `cr.cache` for the transaction.
    async fn get_relevant_plans(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // **kwargs: the keyword arguments are the whole parameter list
        let mut p = Params::new(args, kwargs);
        let (_, kwargs) = p.remaining();
        let cache_key = relevant_plans_cache_key(&kwargs);
        // cache = self.env.cr.cache.setdefault('get_relevant_plans', {})
        let cached: Option<Value> = {
            let mut cache = recs.env().cr().cache.lock().unwrap_or_else(|e| e.into_inner());
            let entry = cache
                .entry(RELEVANT_PLANS_CACHE_KEY.to_string())
                .or_insert_with(|| v!({}));
            entry.get(&cache_key).cloned()
        };
        if let Some(cached) = cached {
            return Ok(Ret::Value(cached));
        }

        // record_account_ids = kwargs.get('existing_account_ids', [])
        let record_account_ids = kwargs.get("existing_account_ids").cloned().unwrap_or_else(|| v!([]));
        let (project_plan, other_plans) = get_all_plans(recs).await?;
        let plans_model = recs.model("account.analytic.plan");
        // root_plans = (project_plan + other_plans).filtered(...)
        let all_plans = project_plan.concat_one(&other_plans)?;
        let kwargs_for_filter = kwargs.clone();
        let root_plans = all_plans
            .filtered(|plan| {
                let kwargs = kwargs_for_filter.clone();
                Box::pin(async move {
                    let count = plan.get("all_account_count").await?;
                    if !(count.to_f64().unwrap_or(0.0) > 0.0) {
                        return Ok(false);
                    }
                    if !plan.recs("parent_id").await?.is_empty() {
                        return Ok(false);
                    }
                    let applicability =
                        ret_value(plan.call("_get_applicability", &[], &kwargs).await?, "plan._get_applicability")?;
                    Ok(applicability.as_str() != Some("unavailable"))
                })
            })
            .await?;
        // forced_plans = ...browse(record_account_ids).exists().mapped('root_plan_id') - root_plans
        let forced_ids: Vec<Id> = record_account_ids
            .to_ids()
            .unwrap_or_default()
            .into_iter()
            .map(Id::Db)
            .collect();
        let forced_plans = recs
            .model("account.analytic.account")
            .browse(forced_ids)
            .exists()
            .await?
            .mapped_recs("root_plan_id")
            .await?
            .difference(&root_plans)?;

        let combined = root_plans.concat_one(&forced_plans)?;
        let sorted_plans = combined.sorted(Some("sequence"), false).await?;
        let mut plans_value: Vec<Value> = Vec::new();
        for plan in sorted_plans.iter() {
            let applicability = if root_plans.contains(&plan)? {
                ret_value(plan.call("_get_applicability", &[], &kwargs).await?, "plan._get_applicability")?
            } else {
                v!("optional")
            };
            let column_name = ret_value(plan.call("_column_name", &[], &Object::new()).await?, "plan._column_name")?;
            plans_value.push(Value::Object(vals! {
                "id": m2o_id_value(&plan)?,
                "name": plan.get("name").await?,
                "color": plan.get("color").await?,
                "applicability": applicability,
                "all_account_count": plan.get("all_account_count").await?,
                "column_name": column_name,
            }));
        }
        let result = Value::from_vec(plans_value);
        // cache[key] = result
        {
            let mut cache = recs.env().cr().cache.lock().unwrap_or_else(|e| e.into_inner());
            let entry = cache
                .entry(RELEVANT_PLANS_CACHE_KEY.to_string())
                .or_insert_with(|| v!({}));
            entry.insert(cache_key, result.clone());
        }
        let _ = plans_model;
        Ok(Ret::Value(result))
    }
}

method! {
    /// `_get_applicability(self, **kwargs)` (analytic_plan.py:244): the
    /// applicability of the best applicability line, or the default one.
    async fn _get_applicability(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_, kwargs) = p.remaining();
        recs.ensure_one()?;
        // For models for example, we want all plans to be visible, so we force
        // the applicability
        if let Some(applicability) = kwargs.get("applicability") {
            return Ok(Ret::Value(applicability.clone()));
        }
        // Baseline: the sum of all low-priority criteria (e.g. company) must
        // not exceed this alone, and must stay below 1 (a single
        // high-priority criterion's weight) or it would effectively become a
        // high-priority match.
        let mut score = 0.5f64;
        let mut applicability = recs.get("default_applicability").await?;
        let rules = recs.recs("applicability_ids").await?;
        let rules = rules
            .filtered(|rule| {
                let kwargs = kwargs.clone();
                Box::pin(async move {
                    let company = rule.recs("company_id").await?;
                    if company.is_empty() {
                        return Ok(true);
                    }
                    let kw_company = kwargs.get("company_id").cloned().unwrap_or(Value::Null);
                    Ok(!kw_company.is_truthy() || m2o_id_value(&company)?.py_eq(&kw_company))
                })
            })
            .await?;
        for rule in rules.iter() {
            let score_rule = ret_value(rule.call("_get_score", &[], &kwargs).await?, "rule._get_score")?
                .to_f64()
                .unwrap_or(0.0);
            if score_rule > score {
                applicability = rule.get("applicability").await?;
                score = score_rule;
            }
        }
        Ok(Ret::Value(applicability))
    }
}

method! {
    /// `unlink(self)` (analytic_plan.py:268): remove the dynamic fields of the
    /// plans and invalidate the caches.
    async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Remove the dynamic field created with the plan (see `_inverse_name`)
        let ir_model_fields = recs.model("ir.model.fields");
        let plan_column = ret_records(
            recs.call("_find_plan_column", &[], &Object::new()).await?,
            &ir_model_fields,
            "_find_plan_column",
        )?;
        plan_column.unlink().await?;
        let related_fields = ret_records(
            recs.call("_find_related_field", &[], &Object::new()).await?,
            &ir_model_fields,
            "_find_related_field",
        )?;
        let res = cx.call_super(recs, args, kwargs).await?;
        // related_fields.filtered(lambda f: not self._is_subplan_field_used(f)).unlink()
        let recs_for_filter = recs.clone();
        let unused = related_fields
            .filtered(|field| {
                let recs = recs_for_filter.clone();
                Box::pin(async move {
                    let used = ret_value(
                        recs.call("_is_subplan_field_used", &[m2o_id_value(&field)?], &Object::new()).await?,
                        "self._is_subplan_field_used",
                    )?;
                    Ok(!used.is_truthy())
                })
            })
            .await?;
        unused.unlink().await?;
        recs.env().transaction().invalidate_ormcache("stable");
        pop_relevant_plans_cache(recs);
        Ok(res)
    }
}

method! {
    /// `_hierarchy_name(self)` (analytic_plan.py:278): the depth of the plan
    /// and the name of the related field created for the group-bys of the
    /// sub plans: `(depth, fname)`.
    async fn _hierarchy_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let parent_path = recs.get("parent_path").await?.to_string();
        let depth = parent_path.matches('/').count() as i64 - 1;
        let column_name = ret_value(recs.call("_column_name", &[], &Object::new()).await?, "self._column_name")?
            .to_string();
        let mut fname = format!("{column_name}_{depth}");
        if fname.starts_with("account_id") {
            fname = format!("x_{fname}");
        }
        Ok(Ret::Value(v!([depth, fname])))
    }
}

method! {
    /// `_is_subplan_field_used(self, field)` (analytic_plan.py:285): whether
    /// analytic plans still exist on the hierarchy level the field was
    /// created for. ``field`` crosses as the ids of the `ir.model.fields`
    /// recordset (contract §14).
    async fn _is_subplan_field_used(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_ids: Vec<i64> = p.get("field", Vec::new())?;
        p.done()?;
        let field = recs.model("ir.model.fields").browse(field_ids);
        // assert '_id_' in field.name
        let name = field.get("name").await?.to_string();
        if !name.contains("_id_") {
            return Err(OdooError::internal(format!("AssertionError: '_id_' in {name:?}")));
        }
        // root_name, depth = field.name.rsplit('_', maxsplit=1)
        let (root_name, depth) = name
            .rsplit_once('_')
            .ok_or_else(|| OdooError::internal(format!("cannot split field name {name:?}")))?;
        let depth: i64 = depth
            .parse()
            .map_err(|_| OdooError::internal(format!("cannot parse depth of field name {name:?}")))?;
        // plan_id = int(plan_id_match.group() if plan_id_match else next(self._get_all_plans()))
        let plan_id = match PLAN_ID_RE.find(root_name) {
            Some(m) => m
                .as_str()
                .parse::<i64>()
                .map_err(|_| OdooError::internal(format!("cannot parse plan id of {root_name:?}")))?,
            None => {
                let (project_plan, _other_plans) = get_all_plans(recs).await?;
                project_plan
                    .ids()
                    .first()
                    .and_then(|id| id.as_i64())
                    .ok_or_else(|| OdooError::internal("no project plan found"))?
            }
        };
        // `'%'.join('/' * (int(depth) + 1))`: depth 1 -> '/%/'
        let pattern = vec!["%"; (depth + 1).max(0) as usize].join("/");
        let plans = recs
            .model("account.analytic.plan")
            .search(
                &v!([v!(["root_id", "=", plan_id]), v!(["parent_path", "like", pattern])]),
                0,
                None,
                None,
            )
            .await?;
        Ok(Ret::Value(Value::from(!plans.is_empty())))
    }
}

/// `_find_plan_column(model=False)` / `_find_related_field(model=False)`
/// (analytic_plan.py:300-310): the `ir.model.fields` records of the dynamic
/// columns (respectively the related hierarchy fields) of the plans.
async fn find_fields(recs: &Records, names: Vec<Value>, model: Option<String>) -> OdooResult<Ret> {
    let mut domain: Vec<Value> = vec![v!(["name", "in", names])];
    if let Some(model) = model {
        domain.push(v!(["model", "=", model]));
    }
    let fields = recs
        .model("ir.model.fields")
        .sudo(true)
        .search(&Value::from_vec(domain), 0, None, None)
        .await?;
    Ok(Ret::Records(fields))
}

method! {
    /// `_find_plan_column(self, model=False)` (analytic_plan.py:300).
    async fn _find_plan_column(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: Option<String> = p.opt("model")?;
        p.done()?;
        let mut names = Vec::new();
        for plan in recs.iter() {
            let name = ret_value(plan.call("_strict_column_name", &[], &Object::new()).await?, "plan._strict_column_name")?;
            names.push(name);
        }
        find_fields(recs, names, model).await
    }
}

method! {
    /// `_find_related_field(self, model=False)` (analytic_plan.py:306).
    async fn _find_related_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: Option<String> = p.opt("model")?;
        p.done()?;
        let mut names = Vec::new();
        for plan in recs.iter() {
            let hierarchy = ret_required(plan.call("_hierarchy_name", &[], &Object::new()).await?, "plan._hierarchy_name")?;
            let fname = hierarchy
                .idx(1)
                .cloned()
                .ok_or_else(|| OdooError::internal("_hierarchy_name() did not return (depth, fname)"))?;
            names.push(fname);
        }
        find_fields(recs, names, model).await
    }
}

method! {
    /// `_sync_all_plan_column(self)` (analytic_plan.py:312): sync the dynamic
    /// column on every model of the mixin.
    async fn _sync_all_plan_column(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mixin = "analytic.plan.fields.mixin".to_string();
        let mut model_names = recs.env().registry().descendants(&[mixin.clone()], &["_inherit"])?;
        model_names.retain(|name| name != &mixin);
        for model in model_names {
            recs.call("_sync_plan_column", &[Value::from(model.as_str())], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

/// One entry of the `to_write` map of `_sync_plan_column`: the description and
/// the fields to rename (Python: `{description: [fields]}`).
type FieldsToWrite = Vec<(String, Vec<Records>)>;

method! {
    /// `_sync_plan_column(self, model)` (analytic_plan.py:317): create or
    /// delete the dynamic field/column of the plans (and their sub plans) on
    /// ``model``, keeping the names in sync.
    async fn _sync_plan_column(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        // plans |= todo; todo = todo.children_ids - plans (the whole subtree)
        let mut plans = recs.browse(());
        let mut todo = recs.clone();
        while !todo.is_empty() {
            plans = plans.union_one(&todo)?;
            todo = todo.recs("children_ids").await?.difference(&plans)?;
        }
        let roots = plans
            .filtered(|plan| Box::pin(async move { Ok(plan.recs("parent_id").await?.is_empty()) }))
            .await?;
        let subplans = plans.difference(&roots)?;
        let mut stored_vals: Vec<(String, Value)> = Vec::new(); // {column: description}
        let mut related_vals: Vec<(String, (Records, i64))> = Vec::new(); // {fname: (root plan, depth)}
        let mut to_remove: Vec<String> = Vec::new();
        for plan in roots.iter() {
            let column = ret_value(plan.call("_strict_column_name", &[], &Object::new()).await?, "plan._strict_column_name")?;
            stored_vals.push((column.to_string(), plan.get("name").await?));
        }
        for plan in subplans.iter() {
            let column = ret_value(plan.call("_strict_column_name", &[], &Object::new()).await?, "plan._strict_column_name")?;
            to_remove.push(column.to_string());
            let hierarchy = ret_required(plan.call("_hierarchy_name", &[], &Object::new()).await?, "plan._hierarchy_name")?;
            let depth = hierarchy.idx(0).and_then(Value::to_i64).unwrap_or_default();
            let fname = hierarchy
                .idx(1)
                .cloned()
                .ok_or_else(|| OdooError::internal("_hierarchy_name() did not return (depth, fname)"))?;
            let root = plan.recs("root_id").await?;
            related_vals.push((fname.to_string(), (root, depth)));
        }

        let ir_model_fields = recs.model("ir.model.fields").sudo(true);
        let mut all_names: Vec<String> = Vec::new();
        all_names.extend(stored_vals.iter().map(|(name, _)| name.clone()));
        all_names.extend(related_vals.iter().map(|(name, _)| name.clone()));
        all_names.extend(to_remove.iter().cloned());
        let existing = ir_model_fields
            .search(
                &v!([v!(["model", "=", model.as_str()]), v!(["name", "in", all_names])]),
                0,
                None,
                None,
            )
            .await?
            .grouped_field("name")
            .await?;
        // {name: the records of that name}
        let mut existing_by_name: std::collections::HashMap<String, Records> = std::collections::HashMap::new();
        for (name, (_value, fields)) in existing {
            existing_by_name.insert(name, fields);
        }

        // Remove the stored fields of the plans that got a parent and the
        // related fields of the plans that lost it
        let mut to_unlink_ids: Vec<Id> = Vec::new();
        for fname in &to_remove {
            if let Some(fields) = existing_by_name.get(fname) {
                if let Some(id) = fields.ids().first() {
                    to_unlink_ids.push(id.clone());
                }
            }
        }
        ir_model_fields
            .browse(to_unlink_ids)
            .with_context(vals! {"force_delete": true})
            .unlink()
            .await?;

        let mut to_create: Vec<Object> = Vec::new();
        let mut to_write: FieldsToWrite = Vec::new();
        let ret = recs
            .model("ir.model")
            .call("_get_id", &[v!(model.as_str())], &Object::new())
            .await?;
        let model_id = ret_value(ret, "ir.model._get_id")?;

        // `field_vals(fname, description)` (analytic_plan.py:356)
        let field_vals = |fname: &str, description: Value| -> Object {
            vals! {
                "name": fname,
                "field_description": description,
                "state": "manual",
                "model": model.as_str(),
                "model_id": model_id.clone(),
                "ttype": "many2one",
            }
        };

        for (column, description) in &stored_vals {
            if let Some(existing_field) = existing_by_name.get(column.as_str()) {
                push_to_write(&mut to_write, description.clone(), existing_field);
            } else {
                let mut vals = field_vals(column, description.clone());
                vals.insert("relation".to_string(), v!("account.analytic.account"));
                vals.insert("copied".to_string(), v!(true));
                vals.insert("on_delete".to_string(), v!("restrict"));
                to_create.push(vals);
            }
        }
        for (fname, (root, depth)) in &related_vals {
            let root_name = root.get("name").await?;
            let description = Value::from(format!("{root_name} ({depth})"));
            if let Some(existing_field) = existing_by_name.get(fname.as_str()) {
                push_to_write(&mut to_write, description.clone(), existing_field);
            } else {
                let root_column =
                    ret_value(root.call("_strict_column_name", &[], &Object::new()).await?, "root._strict_column_name")?;
                let mut vals = field_vals(fname, description.clone());
                vals.insert("relation".to_string(), v!("account.analytic.plan"));
                vals.insert(
                    "related".to_string(),
                    v!(format!(
                        "{}.plan_id{}",
                        root_column,
                        ".parent_id".repeat((depth - 1).max(0) as usize)
                    )),
                );
                vals.insert("store".to_string(), v!(false));
                vals.insert("readonly".to_string(), v!(true));
                to_create.push(vals);
            }
        }

        if !to_create.is_empty() {
            let created = ir_model_fields
                .with_context(vals! {"update_custom_fields": true})
                .create(to_create)
                .await?;
            let model_recs = recs.model(&model);
            if model_recs.class().is_auto() {
                let tablename = model_recs.class().table();
                let stored = created.filtered_field("store").await?;
                for column in stored.mapped("name").await? {
                    let column = column.to_string();
                    let indexname = make_index_name(&tablename, &column);
                    create_index(
                        recs.env().cr(),
                        &indexname,
                        &tablename,
                        &[column.as_str()],
                        "btree",
                        &format!("{column} IS NOT NULL"),
                        None,
                        false,
                    )
                    .await?;
                }
                stored.set("index", true).await?;
            }
        }
        for (description, fields_list) in to_write {
            let mut ids: Vec<Id> = Vec::new();
            for field in &fields_list {
                // `f.field_description != description`
                let current = field.get("field_description").await?;
                if current.to_string() != description {
                    if let Some(id) = field.ids().first() {
                        ids.push(id.clone());
                    }
                }
            }
            ir_model_fields
                .browse(ids)
                .set("field_description", Value::from(description))
                .await?;
        }
        Ok(Ret::None)
    }
}

/// `to_write.setdefault(description, []).append(existing[column])`.
fn push_to_write(to_write: &mut FieldsToWrite, description: Value, field: &Records) {
    let description = description.to_string();
    if let Some(entry) = to_write.iter_mut().find(|(key, _)| *key == description) {
        entry.1.push(field.clone());
    } else {
        to_write.push((description, vec![field.clone()]));
    }
}

method! {
    /// `create(self, vals_list)` (analytic_plan.py:405): the plans cache of
    /// `get_relevant_plans` is stale.
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        pop_relevant_plans_cache(recs);
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `write(self, vals)` (analytic_plan.py:409): move the analytic items of
    /// the plans around the columns, and sync the dynamic fields.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if vals.contains_key("default_applicability") {
            pop_relevant_plans_cache(recs);
        }
        // new_parent = self.env['account.analytic.plan'].browse(vals.get('parent_id'))
        let new_parent = recs.model("account.analytic.plan").browse(
            vals.get("parent_id")
                .and_then(Value::to_i64)
                .map(|id| vec![Id::Db(id)])
                .unwrap_or_default(),
        );
        // plan2previous_parent = {plan: plan.parent_id for plan in self if plan.parent_id}
        let mut plan2previous_parent: Vec<(Records, Records)> = Vec::new();
        for plan in recs.iter() {
            let parent = plan.recs("parent_id").await?;
            if !parent.is_empty() {
                plan2previous_parent.push((plan.clone(), parent));
            }
        }
        if vals.contains_key("parent_id") && !new_parent.is_empty() {
            // Update accounts in analytic lines before _sync_plan_column()
            // unlinks child plan's column
            for plan in recs.iter() {
                let new_fname =
                    ret_value(new_parent.call("_column_name", &[], &Object::new()).await?, "new_parent._column_name")?;
                let current_fname = ret_value(plan.call("_column_name", &[], &Object::new()).await?, "plan._column_name")?;
                let accounts = recs
                    .model("account.analytic.account")
                    .search(&v!([v!(["plan_id", "child_of", m2o_id_value(&plan)?])]), 0, None, None)
                    .await?;
                recs.model("account.analytic.account")
                    .call(
                        "_update_accounts_in_analytic_lines",
                        &[new_fname, current_fname, ids_value(&accounts)],
                        &Object::new(),
                    )
                    .await?;
            }
        }

        // prev_related = self.env['ir.model.fields']
        let mut prev_related = recs.model("ir.model.fields");
        if vals.contains_key("parent_id") {
            // Related fields of the hierarchy levels the moved plans (and
            // their sub plans) were on
            let subtree = recs
                .search(&v!([v!(["id", "child_of", ids_value(recs)])]), 0, None, None)
                .await?;
            prev_related = ret_records(
                subtree.call("_find_related_field", &[], &Object::new()).await?,
                &prev_related,
                "subtree._find_related_field",
            )?;
        }

        let res = cx.call_super(recs, args, kwargs).await?;

        // Remove the related fields of the hierarchy levels left empty by the
        // move (see `unlink`). The ones of a demoted root plan are already
        // gone with its column.
        let existing = prev_related.exists().await?;
        let recs_for_filter = recs.clone();
        let unused = existing
            .filtered(|field| {
                let recs = recs_for_filter.clone();
                Box::pin(async move {
                    let used = ret_value(
                        recs.call("_is_subplan_field_used", &[m2o_id_value(&field)?], &Object::new()).await?,
                        "self._is_subplan_field_used",
                    )?;
                    Ok(!used.is_truthy())
                })
            })
            .await?;
        unused.unlink().await?;

        if vals.contains_key("parent_id") && new_parent.is_empty() {
            // Update accounts in analytic lines after _sync_plan_column()
            // creates the new column
            for (plan, previous_parent) in &plan2previous_parent {
                let new_fname = ret_value(plan.call("_column_name", &[], &Object::new()).await?, "plan._column_name")?;
                let current_fname =
                    ret_value(previous_parent.call("_column_name", &[], &Object::new()).await?, "previous_parent._column_name")?;
                let accounts = recs
                    .model("account.analytic.account")
                    .search(&v!([v!(["plan_id", "child_of", m2o_id_value(plan)?])]), 0, None, None)
                    .await?;
                recs.model("account.analytic.account")
                    .call(
                        "_update_accounts_in_analytic_lines",
                        &[new_fname, current_fname, ids_value(&accounts)],
                        &Object::new(),
                    )
                    .await?;
            }
        }
        Ok(res)
    }
}

// ---------------------------------------------------------------------------
// `AccountAnalyticApplicability` (analytic_plan.py:445).
// ---------------------------------------------------------------------------

/// `account.analytic.applicability` (`models.Model`): an applicability rule of
/// a plan for a business domain.
pub struct AccountAnalyticApplicability;

impl ModelDef for AccountAnalyticApplicability {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.analytic.applicability")
            .description("Analytic Plan's Applicability")
            .check_company_auto(true)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("analytic_plan_id", "account.analytic.plan")
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull),
            FieldDef::selection(
                "business_domain",
                SelectionSpec::Static(vec![("general".to_string(), "Miscellaneous".to_string())]),
            )
            .required(true)
            .string("Domain"),
            FieldDef::selection(
                "applicability",
                SelectionSpec::Static(vec![
                    ("optional".to_string(), "Optional".to_string()),
                    ("mandatory".to_string(), "Mandatory".to_string()),
                    ("unavailable".to_string(), "Unavailable".to_string()),
                ]),
            )
            .required(true)
            .string("Applicability"),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default(default_company_id()),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", applicability_create).model().create_multi(),
            Method::new("write", applicability_write),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_clear_cache", _unlink_clear_cache).ondelete(false),
            Method::new("_get_score", _get_score),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (analytic_plan.py:474).
    async fn applicability_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        pop_relevant_plans_cache(recs);
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `write(self, vals)` (analytic_plan.py:478).
    async fn applicability_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        pop_relevant_plans_cache(recs);
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_unlink_clear_cache(self)` (analytic_plan.py:483).
    async fn _unlink_clear_cache(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        pop_relevant_plans_cache(recs);
        Ok(Ret::None)
    }
}

method! {
    /// `_get_score(self, **kwargs)` (analytic_plan.py:486): the score of an
    /// applicability rule.
    async fn _get_score(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_, kwargs) = p.remaining();
        recs.ensure_one()?;
        // 0.5 is because company is less important than other fields for an
        // equal number of valid fields. No company on the applicability and
        // the kwargs together are not considered a more fitting rule.
        let has_company = !recs.recs("company_id").await?.is_empty();
        let kw_company = kwargs.get("company_id").cloned().unwrap_or(Value::Null);
        let mut score = if has_company && kw_company.is_truthy() { 0.5 } else { 0.0 };
        let kw_business_domain = kwargs.get("business_domain").cloned().unwrap_or(Value::Null);
        if !kw_business_domain.is_truthy() {
            return Ok(Ret::Value(Value::from(score)));
        }
        let business_domain = recs.get("business_domain").await?;
        if kw_business_domain.py_eq(&business_domain) {
            score += 1.0;
        } else {
            score = -1.0;
        }
        Ok(Ret::Value(Value::from(score)))
    }
}

// ---------------------------------------------------------------------------
// Tests: the plan surface, the cache key, the root search and the compute.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::shared::fixture;

    fn value_of(ret: Ret) -> Value {
        match ret {
            Ret::Value(value) => value,
            _ => panic!("expected a value, got {ret:?}"),
        }
    }

    #[test]
    fn test_meta_and_fields_match_the_python_class() {
        let meta = AccountAnalyticPlan.meta();
        assert_eq!(meta.name.as_deref(), Some("account.analytic.plan"));
        assert_eq!(meta.description.as_deref(), Some("Analytic Plan"));
        assert!(meta.parent_store, "_parent_store = True");
        assert_eq!(meta.rec_name.as_deref(), Some("complete_name"));
        assert_eq!(meta.order.as_deref(), Some("sequence asc, id"));
        let fields = AccountAnalyticPlan.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "description",
                "parent_id",
                "parent_path",
                "root_id",
                "children_ids",
                "children_count",
                "complete_name",
                "account_ids",
                "account_count",
                "all_account_count",
                "color",
                "sequence",
                "default_applicability",
                "applicability_ids",
            ]
        );
        // default_applicability is company dependent
        let field = fields.iter().find(|f| f.name == "default_applicability").unwrap();
        assert!(field.company_dependent);
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let names: Vec<&str> = AccountAnalyticPlan.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "__get_all_plans",
                "_get_all_plans",
                "_strict_column_name",
                "_column_name",
                "_inverse_name",
                "_inverse_parent_id",
                "_compute_root_id",
                "_search_root_id",
                "_compute_complete_name",
                "_compute_analytic_account_count",
                "_compute_all_analytic_account_count",
                "_compute_children_count",
                "_onchange_parent_id",
                "action_view_analytical_accounts",
                "action_view_children_plans",
                "get_relevant_plans",
                "_get_applicability",
                "unlink",
                "_hierarchy_name",
                "_is_subplan_field_used",
                "_find_plan_column",
                "_find_related_field",
                "_sync_all_plan_column",
                "_sync_plan_column",
                "create",
                "write",
            ]
        );
        let methods = AccountAnalyticPlan.methods();
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        // @api.ormcache()
        let ormcache = flags_of("__get_all_plans").ormcache.expect("__get_all_plans is ormcache'ed");
        assert_eq!(ormcache.cache_name, "default");
        assert!(ormcache.keys.is_empty());
        // @api.model / @api.model_create_multi / @api.onchange
        assert!(flags_of("get_relevant_plans").model);
        assert!(flags_of("create").model && flags_of("create").create_multi);
        assert_eq!(flags_of("_onchange_parent_id").onchange, vec!["parent_id"]);
        // @api.depends of the computes
        assert_eq!(flags_of("_compute_root_id").depends, vec!["parent_id", "parent_path"]);
        assert_eq!(flags_of("_compute_complete_name").depends, vec!["name", "parent_id.complete_name"]);
    }

    #[test]
    fn test_applicability_surface() {
        let meta = AccountAnalyticApplicability.meta();
        assert_eq!(meta.name.as_deref(), Some("account.analytic.applicability"));
        assert_eq!(meta.description.as_deref(), Some("Analytic Plan's Applicability"));
        assert_eq!(meta.check_company_auto, Some(true));
        let names: Vec<&str> = AccountAnalyticApplicability.methods().iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["create", "write", "_unlink_clear_cache", "_get_score"]);
        // @api.ondelete(at_uninstall=False)
        let methods = AccountAnalyticApplicability.methods();
        let ondelete = methods
            .iter()
            .find(|m| m.name == "_unlink_clear_cache")
            .map(|m| m.flags.ondelete.clone())
            .unwrap();
        let ondelete = ondelete.expect("_unlink_clear_cache is ondelete'ed");
        assert!(!ondelete.at_uninstall);
    }

    #[test]
    fn test_relevant_plans_cache_key_ignores_the_order() {
        // Python: `frozendict(kwargs)` -- the key does not depend on the order
        // the keyword arguments were given in.
        let a = relevant_plans_cache_key(&vals! {"company_id": 1, "business_domain": "invoice"});
        let b = relevant_plans_cache_key(&vals! {"business_domain": "invoice", "company_id": 1});
        assert_eq!(a, b);
        assert_ne!(a, relevant_plans_cache_key(&vals! {"company_id": 2, "business_domain": "invoice"}));
    }

    #[tokio::test]
    async fn test_search_root_id() {
        // analytic_plan.py:132: only '=' is supported, a parent-path prefix.
        let plans = fixture::recs("account.analytic.plan");
        let ret = plans.call("_search_root_id", &[v!("="), v!(5)], &Object::new()).await.unwrap();
        assert_eq!(value_of(ret), v!([v!(["parent_path", "=like", "5/%"])]));
        // Python returns NotImplemented for the other operators; the port
        // returns None (the domain machinery falls back like on the sentinel).
        let ret = plans.call("_search_root_id", &[v!("!="), v!(5)], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    async fn test_compute_root_id_from_the_parent_path() {
        // analytic_plan.py:128: the root is the first ancestor, or the plan
        // itself without a parent path.
        let plans = fixture::env().model("account.analytic.plan");
        let plan = plans.browse(vec![Id::Db(7)]);
        plan.update_cache(vals! {"parent_path": "3/7/"}, false).await.unwrap();
        plan.call("_compute_root_id", &[], &Object::new()).await.unwrap();
        assert_eq!(plan.get("root_id").await.unwrap(), v!(3));

        let plan = plans.browse(vec![Id::Db(8)]);
        plan.update_cache(vals! {"parent_path": v!(false)}, false).await.unwrap();
        plan.call("_compute_root_id", &[], &Object::new()).await.unwrap();
        assert_eq!(plan.get("root_id").await.unwrap(), v!(8), "the root of a root plan is itself");
    }

    #[tokio::test]
    #[ignore = "needs the ORM search path (query.rs:847 todo), see test_search_auto_account"]
    async fn test_get_all_plans_without_a_project_plan() {
        // With `analytic.project_plan` unset (the stub answers null), the
        // project plan is empty and the other root plans are what the search
        // finds (nothing on the null cursor).
        let plans = fixture::recs("account.analytic.plan");
        let ret = plans.call("_get_all_plans", &[], &Object::new()).await.unwrap();
        assert_eq!(value_of(ret), v!([v!([]), v!([])]));
    }

    #[tokio::test]
    #[ignore = "needs the ORM search path (query.rs:847 todo), see test_search_auto_account"]
    async fn test_get_relevant_plans_is_cached_per_transaction() {
        // analytic_plan.py:215: the second call with the same kwargs hits the
        // `cr.cache` entry (the same list value comes back).
        let plans = fixture::recs("account.analytic.plan");
        let kwargs = vals! {"business_domain": "general"};
        let first = plans.call("get_relevant_plans", &[], &kwargs).await.unwrap();
        let second = plans.call("get_relevant_plans", &[], &kwargs).await.unwrap();
        assert_eq!(value_of(first), value_of(second));
    }

    #[tokio::test]
    async fn test_get_score_rules() {
        // analytic_plan.py:486: the score of an applicability rule.
        let applicabilities = fixture::env().model("account.analytic.applicability");
        // no company, matching business domain: 0 + 1
        let rule = applicabilities.browse(vec![Id::Db(1)]);
        rule.update_cache(vals! {"business_domain": "general", "company_id": false}, false)
            .await
            .unwrap();
        let ret = rule
            .call("_get_score", &[], &vals! {"business_domain": "general"})
            .await
            .unwrap();
        assert_eq!(value_of(ret), v!(1.0));
        // no company, other business domain: -1
        let ret = rule
            .call("_get_score", &[], &vals! {"business_domain": "invoice"})
            .await
            .unwrap();
        assert_eq!(value_of(ret), v!(-1.0));
        // no business_domain in the kwargs: the bare score
        let ret = rule.call("_get_score", &[], &Object::new()).await.unwrap();
        assert_eq!(value_of(ret), v!(0.0));
    }
}
