//! Port of `odoo/addons/analytic/models/analytic_line.py`: the abstract
//! `analytic.plan.fields.mixin` (analytic_line.py:11-160) and the
//! `account.analytic.line` model (:163-289).
//!
//! `_patch_view` manipulates the view architecture: the arch crosses the
//! `_get_view` chain as an XML string (the convention of
//! `base/models/ir_ui_view_base`), so the port parses it with the
//! `odoo_tools::xml_utils` tree, patches the nodes and serializes it back.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{IndexSpec, MethodSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::RelativeDelta;
use odoo_tools::xml_utils::tree::XmlTree;
use odoo_tools::xml_utils::xpath::xpath_elements;

use super::analytic_plan::get_all_plans;
use super::shared::{ids_value, m2o_id_value};

/// `default=lambda self: self.env.context.get('user_id', self.env.user.id)`
/// (analytic_line.py:203).
fn default_user_id() -> MethodSpec {
    MethodSpec::Default(std::sync::Arc::new(|recs: &Records| {
        Box::pin(async move {
            let from_context = recs.env().context().get("user_id").cloned().unwrap_or(Value::Null);
            if from_context.is_truthy() {
                return Ok(from_context);
            }
            Ok(Value::Int(recs.env().uid()))
        })
    }))
}

/// `default=lambda self: self.env.company` (analytic_line.py:212).
fn default_company_id() -> MethodSpec {
    MethodSpec::Default(std::sync::Arc::new(|recs: &Records| {
        Box::pin(async move {
            let company = recs.env().company().await?;
            m2o_id_value(&company)
        })
    }))
}

/// `default=lambda self: self.env['decimal.precision'].precision_get("Percentage
/// Analytic")` (analytic_line.py:237).
fn default_analytic_precision() -> MethodSpec {
    MethodSpec::Default(std::sync::Arc::new(|recs: &Records| {
        Box::pin(async move {
            let ret = recs
                .model("decimal.precision")
                .call("precision_get", &[v!("Percentage Analytic")], &Object::new())
                .await?;
            match ret {
                Ret::Value(value) => Ok(value),
                _ => Ok(Value::Null),
            }
        })
    }))
}

// ---------------------------------------------------------------------------
// `AnalyticPlanFieldsMixin` (analytic_line.py:11).
// ---------------------------------------------------------------------------

/// `analytic.plan.fields.mixin` (`models.AbstractModel`): add one field per
/// analytic plan to the model.
pub struct AnalyticPlanFieldsMixin;

impl ModelDef for AnalyticPlanFieldsMixin {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("analytic.plan.fields.mixin")
            .abstract_()
            .description("Analytic Plan Fields")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("account_id", "account.analytic.account")
                .string("Project Account")
                .ondelete("restrict")
                .index(IndexSpec::BTreeNotNull)
                .check_company(true),
            // Magic column that represents all the plans at the same time,
            // except for the compute where it is context dependent, and needs
            // the id of the desired plan. Used as a syntactic sugar for search
            // views, and magic field for one2many relation.
            FieldDef::many2one("auto_account_id", "account.analytic.account")
                .string("Analytic Account")
                .compute("_compute_auto_account")
                .inverse("_inverse_auto_account")
                .search("_search_auto_account"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends_context('analytic_plan_id')
            Method::new("_compute_auto_account", _compute_auto_account).depends_context(&["analytic_plan_id"]),
            Method::new("_compute_partner_id", _compute_partner_id),
            Method::new("_inverse_auto_account", _inverse_auto_account),
            Method::new("_search_auto_account", _search_auto_account),
            Method::new("_get_plan_fnames", _get_plan_fnames),
            Method::new("_get_analytic_accounts", _get_analytic_accounts),
            Method::new("_get_distribution_key", _get_distribution_key),
            Method::new("_get_analytic_distribution", _get_analytic_distribution),
            Method::new("_get_mandatory_plans", _get_mandatory_plans),
            Method::new("_get_plan_domain", _get_plan_domain),
            Method::new("_get_account_node_context", _get_account_node_context),
            // @api.constrains(lambda self: self._get_plan_fnames()): the field
            // list is computed at run time in Python; the port registers the
            // root column `account_id` (see the status file).
            Method::new("_check_account_id", _check_account_id).constrains(&["account_id"]),
            // @api.model
            Method::new("default_get", default_get).model(),
            // @api.model
            Method::new("fields_get", fields_get).model(),
            Method::new("_get_view", _get_view).model(),
            Method::new("_patch_view", _patch_view).model(),
        ]
    }
}

/// The plan column of a record for the plan in the context of
/// `_compute_auto_account`: `plan._column_name()` through a dynamic call.
async fn plan_column(plan: &Records) -> OdooResult<String> {
    let ret = plan.call("_column_name", &[], &Object::new()).await?;
    Ok(super::shared::ret_required(ret, "plan._column_name")?.to_string())
}

method! {
    /// `_compute_auto_account(self)` (analytic_line.py:35): the account of the
    /// plan given in the context (`analytic_plan_id`).
    async fn _compute_auto_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let plan_id = recs.env().context().get("analytic_plan_id").cloned().unwrap_or(Value::Null);
        let plan = recs
            .model("account.analytic.plan")
            .browse(plan_id.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default());
        let fname = if plan.is_empty() { None } else { Some(plan_column(&plan).await?) };
        for line in recs.iter() {
            // `line.auto_account_id = bool(plan) and line[plan._column_name()]`
            let value = match &fname {
                Some(fname) => line.get(fname).await?,
                None => v!(false),
            };
            line.set("auto_account_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_partner_id(self)` (analytic_line.py:40): to override.
    async fn _compute_partner_id(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_auto_account(self)` (analytic_line.py:44): write the account
    /// in the column of its plan.
    async fn _inverse_auto_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let account = line.recs("auto_account_id").await?;
            if account.is_empty() {
                continue;
            }
            let plan = account.recs("plan_id").await?;
            let fname = plan_column(&plan).await?;
            line.set(&fname, m2o_id_value(&account)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_auto_account(self, operator, value)` (analytic_line.py:48):
    /// the union of the plan columns. Python returns `NotImplemented` for the
    /// negative operators; the port returns `None` (the domain machinery then
    /// falls back like on the Python sentinel -- see the status file).
    async fn _search_auto_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if odoo_orm::domains::operators::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Ok(Ret::None); // Python: return NotImplemented
        }
        let (project_plan, other_plans) = get_all_plans(recs).await?;
        let all_plans = project_plan.concat_one(&other_plans)?;
        let mut leaves: Vec<Domain> = Vec::new();
        for plan in all_plans.iter() {
            let fname = plan_column(&plan).await?;
            leaves.push(Domain::leaf(
                &v!(fname),
                &v!(operator.as_str()),
                &value,
            )?);
        }
        let domain = Domain::or_all(leaves);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_plan_fnames(self)` (analytic_line.py:57): the plan column names
    /// that exist as fields on the model.
    async fn _get_plan_fnames(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let fnames = get_plan_fnames(recs).await?;
        Ok(Ret::Value(Value::from_vec(fnames.into_iter().map(Value::from).collect::<Vec<_>>())))
    }
}

/// The body of `_get_plan_fnames(self)` (analytic_line.py:57), the shape the
/// Rust callers use: `(fname for plan in ... if fname in self._fields)`.
pub(super) async fn get_plan_fnames(recs: &Records) -> OdooResult<Vec<String>> {
    let (project_plan, other_plans) = get_all_plans(recs).await?;
    let all_plans = project_plan.concat_one(&other_plans)?;
    let mut fnames = Vec::new();
    for plan in all_plans.iter() {
        let fname = plan_column(&plan).await?;
        // `(fname := plan._column_name()) in self` -- `in self` is `in self._fields`
        if recs.contains_field(&fname) {
            fnames.push(fname);
        }
    }
    Ok(fnames)
}

method! {
    /// `_get_analytic_accounts(self)` (analytic_line.py:61).
    async fn _get_analytic_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut ids: Vec<Id> = Vec::new();
        for fname in get_plan_fnames(recs).await? {
            let value = recs.get(&fname).await?;
            if value.is_truthy() {
                if let Some(id) = value.to_i64() {
                    ids.push(Id::Db(id));
                }
            }
        }
        Ok(Ret::Records(recs.model("account.analytic.account").browse(ids)))
    }
}

method! {
    /// `_get_distribution_key(self)` (analytic_line.py:68).
    async fn _get_distribution_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let accounts = super::shared::ret_records(
            recs.call("_get_analytic_accounts", &[], &Object::new()).await?,
            &recs.model("account.analytic.account"),
            "_get_analytic_accounts",
        )?;
        let key = accounts
            .ids()
            .iter()
            .map(|id| id.to_value().to_string())
            .collect::<Vec<_>>()
            .join(",");
        Ok(Ret::Value(v!(key)))
    }
}

method! {
    /// `_get_analytic_distribution(self)` (analytic_line.py:71).
    async fn _get_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let key = super::shared::ret_value(
            recs.call("_get_distribution_key", &[], &Object::new()).await?,
            "_get_distribution_key",
        )?;
        if !key.is_truthy() {
            return Ok(Ret::Value(v!({})));
        }
        let mut distribution = Object::new();
        distribution.insert(key.to_string(), v!(100));
        Ok(Ret::Value(Value::Object(distribution)))
    }
}

method! {
    /// `_get_mandatory_plans(self, company, business_domain)`
    /// (analytic_line.py:75).
    async fn _get_mandatory_plans(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company: Value = p.get("company", Value::Null)?;
        let business_domain: Value = p.get("business_domain", Value::Null)?;
        p.done()?;
        let company_recs = recs.model("res.company").browse(
            company.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default(),
        );
        let plans_model = recs.model("account.analytic.plan").sudo(true).with_company(&company_recs).await?;
        let call_kwargs = vals! {
            "business_domain": business_domain,
            "company_id": m2o_id_value(&company_recs)?,
        };
        let ret = plans_model.call("get_relevant_plans", &[], &call_kwargs).await?;
        let plans = match ret {
            Ret::Value(value) => value,
            _ => Value::Null,
        };
        let mut mandatory: Vec<Value> = Vec::new();
        for plan in plans.as_slice().unwrap_or_default() {
            let applicability = plan.get("applicability").cloned().unwrap_or(Value::Null);
            if applicability.as_str() == Some("mandatory") {
                mandatory.push(Value::Object(vals! {
                    "name": plan.get("name").cloned().unwrap_or(Value::Null),
                    "column_name": plan.get("column_name").cloned().unwrap_or(Value::Null),
                }));
            }
        }
        Ok(Ret::Value(Value::from_vec(mandatory)))
    }
}

method! {
    /// `_get_plan_domain(self, plan)` (analytic_line.py:87).
    async fn _get_plan_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let plan: Value = p.get("plan", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([v!(["plan_id", "child_of", plan])])))
    }
}

method! {
    /// `_get_account_node_context(self, plan)` (analytic_line.py:90).
    async fn _get_account_node_context(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let plan: Value = p.get("plan", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(Value::Object(vals! {"default_plan_id": plan})))
    }
}

method! {
    /// `_check_account_id(self)` (analytic_line.py:94): at least one plan
    /// column must be set on each line.
    async fn _check_account_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let fnames = get_plan_fnames(recs).await?;
        for line in recs.iter() {
            let mut any_set = false;
            for fname in &fnames {
                if line.get(fname).await?.is_truthy() {
                    any_set = true;
                    break;
                }
            }
            if !any_set {
                return Err(OdooError::validation("At least one analytic account must be set"));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `default_get(fields)` (analytic_line.py:101): the default account of
    /// the context lands in the column of its plan.
    async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let defaults = cx.call_super(recs, args, kwargs).await?;
        let mut defaults = match defaults {
            Ret::Value(value) => Object::from_value(&value)?,
            Ret::Records(_) | Ret::None => Object::new(),
        };
        let account_id = recs.env().context().get("default_auto_account_id").cloned().unwrap_or(Value::Null);
        let account = recs
            .model("account.analytic.account")
            .browse(account_id.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default())
            .exists()
            .await?;
        if !account.is_empty() {
            let plan = account.recs("plan_id").await?;
            let fname = plan_column(&plan).await?;
            defaults.insert(fname, m2o_id_value(&account)?);
        }
        Ok(Ret::Value(Value::Object(defaults)))
    }
}

method! {
    /// `fields_get(allfields=None, attributes=None)` (analytic_line.py:110):
    /// rename the plan columns to the plan names and add their domains.
    async fn fields_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut fields = match ret {
            Ret::Value(value) => Object::from_value(&value)?,
            _ => Object::new(),
        };
        let studio = recs.env().context().get("studio").is_some_and(Value::is_truthy);
        if studio {
            return Ok(Ret::Value(Value::Object(fields)));
        }
        let plans = recs.model("account.analytic.plan");
        let can_read = plans.has_access("read").await?;
        if !can_read {
            return Ok(Ret::Value(Value::Object(fields)));
        }
        let (project_plan, other_plans) = get_all_plans(recs).await?;
        let all_plans = project_plan.concat_one(&other_plans)?;
        for plan in all_plans.iter() {
            let fname = plan_column(&plan).await?;
            if let Some(field) = fields.get_mut(&fname) {
                if let Value::Object(field_object) = field {
                    field_object.insert("string".to_string(), plan.get("name").await?);
                    // Python: `repr(self._get_plan_domain(plan))`
                    let domain = super::shared::ret_value(
                        recs.call("_get_plan_domain", &[ids_value(&plan)], &Object::new()).await?,
                        "_get_plan_domain",
                    )?;
                    field_object.insert("domain".to_string(), Value::from(domain.py_repr()));
                }
            }
        }
        Ok(Ret::Value(Value::Object(fields)))
    }
}

method! {
    /// `_get_view(view_id=None, view_type='form', **options)`
    /// (analytic_line.py:121): patch the view arch with the plan fields.
    async fn _get_view(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // arch, view = super()._get_view(view_id, view_type, **options)
        let ret = cx.call_super(recs, args, kwargs).await?;
        let pair = match ret {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_get_view() did not return (arch, view)")),
        };
        let parts = pair
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("_get_view() did not return (arch, view)"))?
            .to_vec();
        let view_type: String = match kwargs.get("view_type") {
            Some(value) => value.to_string(),
            None => args
                .get(1)
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| "form".to_string()),
        };
        let patched = patch_view(recs, parts[0].clone(), &parts[1], &view_type).await?;
        Ok(Ret::Value(v!([Value::from(patched.0), patched.1])))
    }
}

method! {
    /// `_patch_view(arch, view, view_type)` (analytic_line.py:125).
    async fn _patch_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let arch: Value = p.get("arch", Value::Null)?;
        let view: Value = p.get("view", Value::Null)?;
        let view_type: String = p.get("view_type", "form".to_string())?;
        p.done()?;
        let (arch, view) = patch_view(recs, arch, &view, &view_type).await?;
        Ok(Ret::Value(v!([Value::from(arch), view])))
    }
}

/// The pre-computed patch operations of `_patch_view`: everything the Python
/// method needs from the plans, computed while the view arch is still a
/// string (the `XmlTree` of odoo-tools is not `Send`, so the XML phase below
/// must not hold the tree across an `await`).
struct ViewPatch {
    /// `repr(self._get_plan_domain(project_plan))`, set on the account node of
    /// a search view.
    account_domain: String,
    /// `repr(self._get_account_node_context(project_plan))`.
    account_context: String,
    /// One entry per other plan (`other_plans[::-1]`): `(fname, domain,
    /// context)` for the `field` nodes added next to `account_id`.
    other_fields: Vec<(String, String, String)>,
    /// The `filter` nodes added next to `filter[@name="account_id"]`, in the
    /// `other_plans[::-1] + project_plan` iteration order: `(name, context)`.
    filters: Vec<(String, String)>,
}

/// Phase 1 of [`patch_view`]: compute [`ViewPatch`].
async fn compute_view_patch(recs: &Records, view_type: &str) -> OdooResult<ViewPatch> {
    let (project_plan, other_plans) = get_all_plans(recs).await?;
    let project_domain = super::shared::ret_value(
        recs.call("_get_plan_domain", &[ids_value(&project_plan)], &Object::new()).await?,
        "_get_plan_domain",
    )?
    .py_repr();
    let project_context = super::shared::ret_value(
        recs.call("_get_account_node_context", &[ids_value(&project_plan)], &Object::new()).await?,
        "_get_account_node_context",
    )?
    .py_repr();
    let _ = view_type;
    let mut other_fields = Vec::new();
    let others: Vec<Records> = other_plans.iter().collect();
    for plan in others.iter().rev() {
        let fname = plan_column(plan).await?;
        let domain = super::shared::ret_value(
            recs.call("_get_plan_domain", &[ids_value(plan)], &Object::new()).await?,
            "_get_plan_domain",
        )?
        .py_repr();
        let context = super::shared::ret_value(
            recs.call("_get_account_node_context", &[ids_value(plan)], &Object::new()).await?,
            "_get_account_node_context",
        )?
        .py_repr();
        other_fields.push((fname, domain, context));
    }
    let mut filters = Vec::new();
    let mut filters_others: Vec<Records> = other_plans.iter().collect();
    for plan in filters_others.iter_mut().rev().map(|r| r.clone()).chain(std::iter::once(project_plan.clone())) {
        let fname = plan_column(&plan).await?;
        if plan != project_plan {
            filters.push((fname.clone(), format!("{{'group_by': '{fname}'}}")));
        }
        // current = plan; while current := current.children_ids: ...
        let mut current = plan.recs("children_ids").await?;
        while !current.is_empty() {
            let first = current.at(0)?;
            let hierarchy = super::shared::ret_required(
                first.call("_hierarchy_name", &[], &Object::new()).await?,
                "current[0]._hierarchy_name",
            )?;
            let subfname = hierarchy
                .idx(1)
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_default();
            if recs.contains_field(&subfname) {
                filters.push((subfname.clone(), format!("{{'group_by': '{subfname}'}}")));
            }
            current = first.recs("children_ids").await?;
        }
    }
    Ok(ViewPatch { account_domain: project_domain, account_context: project_context, other_fields, filters })
}

/// The body of `_patch_view` (analytic_line.py:125): force the domain of the
/// plan columns on the account nodes of the view, and add a node per plan.
async fn patch_view(recs: &Records, arch: Value, view: &Value, view_type: &str) -> OdooResult<(String, Value)> {
    let studio = recs.env().context().get("studio").is_some_and(Value::is_truthy);
    let arch_string = arch.to_string();
    let plans = recs.model("account.analytic.plan");
    if studio || !plans.has_access("read").await? {
        return Ok((arch_string, view.clone()));
    }
    // Phase 1: everything that needs `await`, before the tree is parsed.
    let patch = compute_view_patch(recs, view_type).await?;

    // Phase 2: the XML walk (no `await` from here on).
    let tree = XmlTree::parse_str(&arch_string)?;
    let root = tree
        .root_element()
        .ok_or_else(|| OdooError::internal("_patch_view: the view arch has no root element"))?;
    // Find main account nodes
    let account_node = xpath_elements(root, ".//field[@name='account_id']", &[])?.into_iter().next();
    let account_filter_node = xpath_elements(root, ".//filter[@name='account_id']", &[])?.into_iter().next();

    // Force domain on main account node as the fields_get doesn't do the trick
    if let Some(account_node) = &account_node {
        if view_type == "search" {
            account_node.set("domain", &patch.account_domain);
        }
    }
    // If there is a main node, append the ones for other plans
    if let Some(account_node) = &account_node {
        account_node.set("context", &patch.account_context);
        // E.field(optional='show', **account_node.attrib, name=fname,
        //         domain=..., context=...)
        for (fname, domain, context) in &patch.other_fields {
            let new_node = tree.create_element("field");
            new_node.set("optional", "show");
            for (name, value) in account_node.attrib() {
                new_node.set(&name, &value);
            }
            new_node.set("name", fname);
            new_node.set("domain", domain);
            new_node.set("context", context);
            account_node.addnext(new_node);
        }
    }
    if let Some(account_filter_node) = &account_filter_node {
        for (name, context) in &patch.filters {
            let filter = tree.create_element("filter");
            filter.set("name", name);
            filter.set("context", context);
            account_filter_node.addnext(filter);
        }
    }
    Ok((tree.tostring()?, view.clone()))
}

// ---------------------------------------------------------------------------
// `AccountAnalyticLine` (analytic_line.py:163).
// ---------------------------------------------------------------------------

/// `account.analytic.line` (`models.Model`): an analytic item.
pub struct AccountAnalyticLine;

impl ModelDef for AccountAnalyticLine {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = ['analytic.plan.fields.mixin']`
            inherit: vec!["analytic.plan.fields.mixin".to_string()],
            ..ModelMeta::new("account.analytic.line") // _name
        }
        .description("Analytic Line") // _description
        .order("date desc, id desc") // _order
        .check_company_auto(true) // _check_company_auto
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Description"),
            FieldDef::date("date")
                .string("Date")
                .required(true)
                .index(true)
                .default("_default_date"),
            FieldDef::monetary("amount", "currency_id").string("Amount").required(true).default(v!(0.0)),
            FieldDef::float("unit_amount").string("Quantity").default(v!(0.0)),
            FieldDef::many2one("product_uom_id", "uom.uom")
                .string("Unit")
                .compute("_compute_product_uom_id")
                .store(true)
                .readonly(false),
            FieldDef::many2one("partner_id", "res.partner").string("Partner").check_company(true),
            FieldDef::many2one("user_id", "res.users")
                .string("User")
                .default(default_user_id())
                .index(true),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .required(true)
                .index(true)
                .readonly(true)
                .default(default_company_id()),
            FieldDef::many2one("currency_id", "res.currency")
                .related("company_id.currency_id")
                .string("Currency")
                .readonly(true)
                .store(true)
                .compute_sudo(true),
            FieldDef::selection(
                "category",
                odoo_orm::fields::SelectionSpec::Static(vec![("other".to_string(), "Other".to_string())]),
            )
            .default(v!("other")),
            FieldDef::boolean("fiscal_year_search")
                .search("_search_fiscal_date")
                .store(false)
                .exportable(false),
            FieldDef::json("analytic_distribution")
                .string("Analytic Distribution")
                .compute("_compute_analytic_distribution")
                .inverse("_inverse_analytic_distribution"),
            FieldDef::integer("analytic_precision").store(false).default(default_analytic_precision()),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("write", line_write),
            Method::new("_compute_analytic_distribution", line_compute_analytic_distribution),
            Method::new("_inverse_analytic_distribution", _inverse_analytic_distribution),
            Method::new("_compute_product_uom_id", _compute_product_uom_id),
            Method::new("_split_amount_fname", _split_amount_fname),
            Method::new("_search_fiscal_date", _search_fiscal_date),
            // Hook to be shared between non related modules
            Method::new("_check_can_write", _check_can_write),
            // `default=fields.Date.context_today` (analytic_line.py:177)
            Method::new("_default_date", _default_date).private(),
        ]
    }
}

method! {
    /// The default of `date` (analytic_line.py:177): `fields.Date.context_today`.
    async fn _default_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
        Ok(Ret::Value(Value::from(today)))
    }
}

method! {
    /// `write(self, vals)` (analytic_line.py:240).
    async fn line_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        recs.call("_check_can_write", &[Value::Object(vals.clone())], &Object::new()).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_compute_analytic_distribution(self)` (analytic_line.py:244).
    async fn line_compute_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let key = super::shared::ret_value(
                line.call("_get_distribution_key", &[], &Object::new()).await?,
                "line._get_distribution_key",
            )?;
            let mut distribution = Object::new();
            distribution.insert(key.to_string(), v!(100));
            line.set("analytic_distribution", Value::Object(distribution)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_analytic_distribution(self)` (analytic_line.py:248): write
    /// the first distribution line on the record and copy the record for the
    /// others.
    async fn _inverse_analytic_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // empty_account = dict.fromkeys(self._get_plan_fnames(), False)
        let mut empty_account = Object::new();
        for fname in get_plan_fnames(recs).await? {
            empty_account.insert(fname, v!(false));
        }
        let mut to_create_vals: Vec<Object> = Vec::new();
        for line in recs.iter() {
            let own_key = super::shared::ret_value(
                line.call("_get_distribution_key", &[], &Object::new()).await?,
                "line._get_distribution_key",
            )?;
            let line_distribution = line.get("analytic_distribution").await?;
            // Python: self.env['analytic.mixin']._merge_distribution(
            //     {line._get_distribution_key(): 100},
            //     line.analytic_distribution or {})
            let mut own_distribution = Object::new();
            own_distribution.insert(own_key.to_string(), v!(100));
            let mixin = recs.model("analytic.mixin");
            let ret = mixin
                .call(
                    "_merge_distribution",
                    &[Value::Object(own_distribution), line_distribution],
                    &Object::new(),
                )
                .await?;
            let final_distribution = match ret {
                Ret::Value(value) => value,
                _ => v!({}),
            };
            if !final_distribution.is_truthy() {
                continue;
            }
            let amount_fname = super::shared::ret_value(
                line.call("_split_amount_fname", &[], &Object::new()).await?,
                "line._split_amount_fname",
            )?
            .to_string();
            let mut vals_list: Vec<Object> = Vec::new();
            for (account_ids, percent) in final_distribution.as_object().unwrap_or(&Object::new()) {
                let percent = percent.to_f64().unwrap_or(0.0);
                let mut vals = Object::new();
                vals.insert(amount_fname.clone(), Value::from(line.get(&amount_fname).await?.to_f64().unwrap_or(0.0) * percent / 100.0));
                for (fname, value) in &empty_account {
                    vals.insert(fname.clone(), value.clone());
                }
                let ids: Vec<Id> = account_ids
                    .to_string()
                    .split(',')
                    .filter_map(|aid| aid.trim().parse::<i64>().ok())
                    .map(Id::Db)
                    .collect();
                let accounts = recs.model("account.analytic.account").browse(ids).exists().await?;
                for account in accounts.iter() {
                    let plan = account.recs("plan_id").await?;
                    let fname = plan_column(&plan).await?;
                    vals.insert(fname, m2o_id_value(&account)?);
                }
                vals_list.push(vals);
            }
            // line.write(vals_list[0]); to_create_vals += [line.copy_data(vals)[0] ...]
            if let Some(first) = vals_list.first() {
                line.write(first.clone()).await?;
            }
            for vals in vals_list.iter().skip(1) {
                let copies = recs.copy_data(Some(vals.clone())).await?;
                if let Some(Some(copy)) = copies.into_iter().next() {
                    to_create_vals.push(copy);
                }
            }
        }
        if !to_create_vals.is_empty() {
            let count = to_create_vals.len();
            recs.model("account.analytic.line").create(to_create_vals).await?;
            // self.env.user._bus_send('simple_notification', {...})
            let message = format!("{count} analytic lines created");
            recs.env()
                .user()
                .call(
                    "_bus_send",
                    &[v!("simple_notification")],
                    &vals! {
                        "type": "success",
                        "message": message,
                    },
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_uom_id(self)` (analytic_line.py:276): to override.
    async fn _compute_product_uom_id(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_split_amount_fname(self)` (analytic_line.py:279): to override.
    async fn _split_amount_fname(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!("amount")))
    }
}

method! {
    /// `_search_fiscal_date(self, operator, value)` (analytic_line.py:282).
    async fn _search_fiscal_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _operator: String = p.get("operator", String::new())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
        let company = recs.env().company().await?;
        // fiscalyear_date_range = self.env.company.compute_fiscalyear_dates(today)
        let ret = company
            .call(
                "compute_fiscalyear_dates",
                &[Value::from(today)],
                &Object::new(),
            )
            .await?;
        let range = match ret {
            Ret::Value(value) => value,
            _ => Value::Null,
        };
        let date_from = range
            .get("date_from")
            .and_then(Value::as_date)
            .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates() did not return a 'date_from' date"))?;
        // `- relativedelta(years=1)`
        let start = odoo_tools::date_utils::subtract(date_from, RelativeDelta::years(1))?;
        Ok(Ret::Value(v!([v!(["date", ">=", Value::from(start)])])))
    }
}

method! {
    /// `_check_can_write(self, vals)` (analytic_line.py:287): hook to be
    /// shared between non related modules.
    async fn _check_can_write(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        Ok(Ret::Value(v!(true)))
    }
}

// ---------------------------------------------------------------------------
// Tests: the mixin surface, the auto-account search, the line hooks.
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
    fn test_plan_fields_mixin_surface() {
        let meta = AnalyticPlanFieldsMixin.meta();
        assert_eq!(meta.name.as_deref(), Some("analytic.plan.fields.mixin"));
        assert!(meta.abstract_);
        assert_eq!(meta.description.as_deref(), Some("Analytic Plan Fields"));
        let fields = AnalyticPlanFieldsMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["account_id", "auto_account_id"]);
        let account_id = &fields[0];
        assert_eq!(account_id.comodel(), Some("account.analytic.account"));
        assert!(matches!(
            &account_id.args,
            odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(policy), .. } if policy == "restrict"
        ));
        let auto_account = &fields[1];
        assert_eq!(auto_account.compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_auto_account"));
        assert_eq!(auto_account.inverse.as_ref().and_then(MethodSpec::as_name), Some("_inverse_auto_account"));
        assert_eq!(auto_account.search.as_ref().and_then(MethodSpec::as_name), Some("_search_auto_account"));
        let names: Vec<&str> = AnalyticPlanFieldsMixin.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_auto_account",
                "_compute_partner_id",
                "_inverse_auto_account",
                "_search_auto_account",
                "_get_plan_fnames",
                "_get_analytic_accounts",
                "_get_distribution_key",
                "_get_analytic_distribution",
                "_get_mandatory_plans",
                "_get_plan_domain",
                "_get_account_node_context",
                "_check_account_id",
                "default_get",
                "fields_get",
                "_get_view",
                "_patch_view",
            ]
        );
        let methods = AnalyticPlanFieldsMixin.methods();
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        // @api.depends_context('analytic_plan_id')
        assert_eq!(flags_of("_compute_auto_account").depends_context, vec!["analytic_plan_id"]);
        // @api.model
        assert!(flags_of("default_get").model);
        assert!(flags_of("fields_get").model);
        assert!(flags_of("_get_view").model);
        assert!(flags_of("_patch_view").model);
    }

    #[test]
    fn test_analytic_line_surface() {
        let meta = AccountAnalyticLine.meta();
        assert_eq!(meta.name.as_deref(), Some("account.analytic.line"));
        assert_eq!(meta.description.as_deref(), Some("Analytic Line"));
        assert_eq!(meta.order.as_deref(), Some("date desc, id desc"));
        assert_eq!(meta.check_company_auto, Some(true));
        // `_inherit = ['analytic.plan.fields.mixin']`
        assert_eq!(meta.inherit, vec!["analytic.plan.fields.mixin".to_string()]);
        // the fields of the definition (the mixin columns are composed in)
        let fields = AccountAnalyticLine.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "date",
                "amount",
                "unit_amount",
                "product_uom_id",
                "partner_id",
                "user_id",
                "company_id",
                "currency_id",
                "category",
                "fiscal_year_search",
                "analytic_distribution",
                "analytic_precision",
            ]
        );
        let names: Vec<&str> = AccountAnalyticLine.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "write",
                "_compute_analytic_distribution",
                "_inverse_analytic_distribution",
                "_compute_product_uom_id",
                "_split_amount_fname",
                "_search_fiscal_date",
                "_check_can_write",
                "_default_date",
            ]
        );
    }

    #[tokio::test]
    #[ignore = "the ORM snapshot has no sync TableSQL::get (query.rs:847 todo): the plan search needs the real database-backed setup"]
    async fn test_search_auto_account() {
        // analytic_line.py:48: the negative operators are not implemented
        // (Python returns NotImplemented; the port returns None).
        let mixin = fixture::recs("analytic.plan.fields.mixin");
        let ret = mixin.call("_search_auto_account", &[v!("not in"), v!(1)], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::None));
        // positive operator: the OR of the plan columns -- no plan in the
        // fixture database, so an empty OR (Python: Domain.OR([]) == TRUE).
        let ret = mixin.call("_search_auto_account", &[v!("="), v!(1)], &Object::new()).await.unwrap();
        let domain = value_of(ret);
        assert_eq!(domain, v!([]), "an empty OR optimizes to the empty domain (TRUE)");
    }

    #[tokio::test]
    #[ignore = "needs the ORM search path (query.rs:847 todo), see test_search_auto_account"]
    async fn test_get_plan_fnames_without_plans() {
        let mixin = fixture::recs("analytic.plan.fields.mixin");
        let ret = mixin.call("_get_plan_fnames", &[], &Object::new()).await.unwrap();
        assert_eq!(value_of(ret), v!([]), "no plan in the fixture database, no column");
    }

    #[tokio::test]
    #[ignore = "needs the ORM search path (query.rs:847 todo), see test_search_auto_account"]
    async fn test_get_analytic_distribution_of_an_empty_record() {
        // analytic_line.py:71: `{}` without a distribution key.
        let mixin = fixture::recs("analytic.plan.fields.mixin");
        let ret = mixin.call("_get_analytic_distribution", &[], &Object::new()).await.unwrap();
        assert_eq!(value_of(ret), v!({}));
    }

    #[tokio::test]
    async fn test_line_hooks() {
        // analytic_line.py:279: `_split_amount_fname` of the base model.
        let lines = fixture::recs("account.analytic.line");
        let ret = lines.call("_split_amount_fname", &[], &Object::new()).await.unwrap();
        assert_eq!(value_of(ret), v!("amount"));
        // analytic_line.py:287: the `_check_can_write` hook returns True.
        let ret = lines.call("_check_can_write", &[Value::Object(vals! {"amount": 1.0})], &Object::new()).await.unwrap();
        assert_eq!(value_of(ret), v!(true));
        // analytic_line.py:276: `_compute_product_uom_id` does nothing.
        lines.call("_compute_product_uom_id", &[], &Object::new()).await.unwrap();
    }

    #[tokio::test]
    async fn test_default_date_is_today() {
        // analytic_line.py:177: `default=fields.Date.context_today`.
        let lines = fixture::env().model("account.analytic.line");
        let record = lines.new_record(vals! {}, None, None).await.unwrap();
        let ret = record.call("_default_date", &[], &Object::new()).await.unwrap();
        let value = value_of(ret);
        assert!(value.as_date().is_some(), "the default of date is a date, got {value}");
    }
}
