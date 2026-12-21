//! Port of the access part of `odoo/addons/base/models/ir_attachment.py`
//! (unit base-ir-attachment): `_check_serving_attachments`,
//! `_check_circular_attachment`, `check`, `_make_access_error_message`,
//! `_compute_res_access`, `_search_res_access`, `_inaccessible_comodel_records`
//! and the `_search` override (ir_attachment.py:654-943).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain, DomainCondition};
use odoo_orm::fields::{FieldDef, FieldType};
use odoo_orm::method::Method;
use odoo_orm::models_search::rpc_limit;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;

use super::{
    _logger, allow_sudo_search, call_value, condition_triple, condition_values,
    MAX_COMODELS_FOR_DOMAIN, MAX_SEARCH_LIMIT, SECURITY_FIELDS,
};
use odoo_tools::constants::IN_MAX;

/// Python `defaultdict(set)`: `{res_model: set(res_ids)}` — the comodel
/// records to check, kept as a small ordered map (a `Value` map cannot be
/// built: the keys may be `null`).
pub(crate) type ModelIds = Vec<(Value, Vec<Value>)>;

/// Add `(model, id)` to a [`ModelIds`], keeping the first-seen order and
/// de-duplicating like a set.
pub(crate) fn add_model_id(map: &mut ModelIds, model: Value, id: Value) {
    let entry = map.iter_mut().find(|(key, _)| key.py_eq(&model));
    match entry {
        Some((_key, ids)) => {
            if !ids.iter().any(|existing| existing.py_eq(&id)) {
                ids.push(id);
            }
        }
        None => map.push((model, vec![id])),
    }
}

/// `self.env.user._is_system()`.
async fn user_is_system(recs: &Records) -> OdooResult<bool> {
    Ok(call_value(
        recs.env().user().call("_is_system", &[], &Object::new()).await?,
        "res.users._is_system",
    )?
    .is_truthy())
}

/// `self.env.user._is_internal()`.
async fn user_is_internal(recs: &Records) -> OdooResult<bool> {
    Ok(call_value(
        recs.env().user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy())
}

// (`self.env.user._is_portal()` lives in `crud.rs`, the only user.)

// ---------------------------------------------------------------------------
// `_inaccessible_comodel_records`
// ---------------------------------------------------------------------------

/// `_inaccessible_comodel_records(model_and_ids, operation)`: the (model, id)
/// pairs of ``model_and_ids`` the current user may not access with
/// ``operation`` (the Python yields them lazily; the port collects them).
pub(crate) async fn inaccessible_comodel_records(
    recs: &Records,
    model_and_ids: &ModelIds,
    operation: &str,
) -> OdooResult<Vec<(String, i64)>> {
    let mut result: Vec<(String, i64)> = Vec::new();
    // check access rights on the records
    if recs.env().su() {
        return Ok(result);
    }
    for (res_model_value, ids) in model_and_ids {
        // res_ids = OrderedSet(filter(None, res_ids))
        let mut seen: HashSet<i64> = HashSet::new();
        let res_ids: Vec<i64> = ids
            .iter()
            .filter(|value| value.is_truthy())
            .filter_map(|value| value.to_i64())
            .filter(|id| seen.insert(*id))
            .collect();
        let res_model = res_model_value.as_str().unwrap_or_default();
        if res_model.is_empty() || res_ids.is_empty() {
            // nothing to check
            continue;
        }
        // forbid access to attachments linked to removed models as we do not
        // know what persmissions should be checked
        if !recs.env().contains_model(res_model) {
            for res_id in res_ids {
                result.push((res_model.to_string(), res_id));
            }
            continue;
        }
        let records = recs.model(res_model).browse(res_ids.clone());
        if res_model == "res.users"
            && records.len() == 1
            && records.id().ok().and_then(|id| id.as_i64()) == Some(recs.env().uid())
        {
            // by default a user cannot write on itself, despite the list of
            // writeable fields e.g. in the case of a user inserting an image
            // into his image signature we need to bypass this check which
            // would needlessly throw us away
            continue;
        }
        let records = match records.filtered_access(operation).await {
            Ok(records) => records,
            Err(e) if e.exception_type() == "MissingError" => {
                records.exists().await?.filtered_access(operation).await?
            }
            Err(e) => return Err(e),
        };
        // res_ids.difference_update(records._ids)
        let accessible: HashSet<i64> = records.ids().iter().filter_map(Id::as_i64).collect();
        for res_id in res_ids {
            if !accessible.contains(&res_id) {
                result.push((res_model.to_string(), res_id));
            }
        }
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// `_search_res_access`: the pieces of the domain the port builds
// ---------------------------------------------------------------------------

/// `set(cond.value) == {True}`: the `in` value holds exactly `True`.
fn in_value_is_true_only(value: &Value) -> bool {
    match value.as_slice() {
        Some([only]) => only.py_eq(&Value::Bool(true)),
        _ => false,
    }
}

/// The `to_sql` closure of `_search` (ir_attachment.py:883-891): the
/// `res_access_*` conditions become SQL-expressible domains, the conditions on
/// non-searchable fields keep every attachment.
///
/// The Python checks `cond._field(self)._description_searchable`; the port has
/// no `_description_searchable` on `FieldDef`, so a condition is kept when its
/// root field exists on the model (see the status file).
fn to_sql_domain(cond: &DomainCondition, recs: &Records, is_system: bool) -> Domain {
    let (field_expr, operator, value) = condition_triple(cond);
    if field_expr == "res_access_read" || field_expr == "res_access_write" {
        if operator == "in" && in_value_is_true_only(&value) && !is_system {
            // a linked record, or no record and created by the user
            return Domain::condition("res_id", "!=", Value::Bool(false))
                .or_(Domain::condition("create_uid", "=", Value::from(recs.env().uid())));
        }
        return Domain::true_();
    }
    let root = field_expr.split('.').next().unwrap_or_default();
    if recs.class().field(root).is_none() {
        return Domain::true_();
    }
    Domain::from(cond.clone())
}

/// `_search_res_access(operation, domain_operator)`: the security domain
/// restricting a search on `res_access_read` / `res_access_write`.
async fn search_res_access_impl(
    recs: &Records,
    operation: &str,
    domain_operator: &str,
) -> OdooResult<Domain> {
    if !((operation == "read" || operation == "write") && recs.env().su()) {
        return Err(OdooError::internal(
            "assert operation in ('read', 'write') and self.env.su",
        ));
    }
    if domain_operator != "in" {
        // Python returns NotImplemented; the port raises the equivalent
        // internal error (see the status file)
        return Err(OdooError::internal(format!(
            "_search_res_access: unsupported domain operator {domain_operator:?} (Python returns NotImplemented)"
        )));
    }
    let env = recs
        .sudo(false)
        .with_context(vals! {"active_test": false})
        .env()
        .clone();
    let model = recs.with_env(env.clone());
    // domain = self.env.context.get('search_domain')
    let domain: Domain = match recs.env().context().get("search_domain").filter(|v| v.is_truthy()) {
        Some(value) => Domain::new(value)?
            .optimize_dynamic(&model)
            .await?
            .map_conditions(&mut |cond| {
                let (field_expr, _, _) = condition_triple(cond);
                match allow_sudo_search(recs.class(), &field_expr) {
                    Ok(true) => Domain::from(cond.clone()),
                    _ => Domain::true_(),
                }
            }),
        None => Domain::true_(),
    };
    let mut sec_domain = Domain::false_();

    // - res_id == False needs to be system user or creator
    let res_ids = condition_values(recs, "res_id", &domain).await?;
    let res_ids_items = res_ids.as_ref().and_then(Value::as_slice);
    let no_res_ids = res_ids.as_ref().map_or(true, |value| !value.is_truthy());
    if no_res_ids || res_ids_items.is_some_and(|items| items.iter().any(|value| !value.is_truthy()))
    {
        if user_is_system(recs).await? {
            sec_domain = sec_domain.or_(Domain::condition("res_id", "=", Value::Bool(false)));
        } else {
            sec_domain = sec_domain.or_(
                Domain::condition("res_id", "=", Value::Bool(false)).and_(Domain::condition(
                    "create_uid",
                    "=",
                    Value::from(recs.env().uid()),
                )),
            );
        }
    }

    // Search by res_model and res_id, filter using permissions from res_model
    // - res_id != False needs then check access on the linked res_model record
    // - res_field != False needs to check field access on the res_model
    let res_model_names = condition_values(recs, "res_model", &domain).await?;
    let names: Vec<String> = res_model_names
        .as_ref()
        .and_then(Value::as_slice)
        .map(|items| {
            items
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !names.is_empty() && names.len() <= MAX_COMODELS_FOR_DOMAIN {
        let res_field_values = condition_values(recs, "res_field", &domain).await?;
        // tuple(condition_values(...) or ()) != (False,)
        let pinned_to_false = matches!(
            res_field_values.as_ref().and_then(Value::as_slice),
            Some([only]) if !only.is_truthy()
        );
        let check_res_fields = !user_is_system(recs).await? && !pinned_to_false;
        for res_model_name in &names {
            let Ok(comodel) = env.try_model(res_model_name) else {
                continue;
            };
            let mut codomain = Domain::condition("res_model", "=", Value::from(comodel.model_name()));
            let comodel_res_ids = condition_values(
                recs,
                "res_id",
                &domain.map_conditions(&mut |cond| {
                    let (field_expr, _, _) = condition_triple(cond);
                    if field_expr == "res_model" {
                        codomain.clone().and_(Domain::from(cond.clone()))
                    } else {
                        Domain::true_()
                    }
                }),
            )
            .await?;
            let comodel_res_ids: Vec<Value> = comodel_res_ids
                .as_ref()
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            let mut comodel_domain = if comodel_res_ids.is_empty() {
                Domain::true_()
            } else {
                Domain::condition("id", "in", Value::Array(comodel_res_ids))
            };
            if operation != "read" {
                let access = comodel.access_domain(operation).await?;
                let access = access.optimize_full(&comodel.sudo(true), None).await?;
                comodel_domain = comodel_domain.and_(access);
            }
            let query = comodel._search(&comodel_domain, 0, None, None, true, false).await?;
            if query.is_empty() {
                continue;
            }
            if query.where_clause()?.is_truthy() {
                codomain =
                    codomain.and_(Domain::condition("res_id", "in", CondValue::Query(query)));
            }
            if check_res_fields {
                let mut accessible_fields: Vec<Value> = Vec::new();
                for field in comodel.class().fields.values() {
                    let relates_to_attachments = field
                        .ty
                        .is_relational()
                        && field.comodel() == Some(recs.model_name());
                    if field.ty == FieldType::Binary || relates_to_attachments {
                        if comodel.has_field_access(field, operation).await? {
                            accessible_fields.push(Value::from(field.name.as_str()));
                        }
                    }
                }
                accessible_fields.push(Value::Bool(false));
                codomain =
                    codomain.and_(Domain::condition("res_field", "in", Value::Array(accessible_fields)));
            }
            sec_domain = sec_domain.or_(codomain);
        }
        return Ok(sec_domain);
    }

    // We do not have a small restriction on res_model. We still need to
    // support other queries such as: `('id', 'in' ...)`.
    let fallback = domain
        .and_(Domain::condition("res_model", "!=", Value::Bool(false)))
        .and_(sec_domain.clone().not());
    let query = recs
        .with_env(env.clone())
        ._search(&fallback, 0, Some(MAX_SEARCH_LIMIT), Some("id"), true, true)
        .await?;
    let fields_to_fetch: Vec<FieldDef> = SECURITY_FIELDS
        .iter()
        .map(|name| Ok(recs.class().get_field(name)?.clone()))
        .collect::<OdooResult<Vec<_>>>()?;
    let records = recs._fetch_query(&query, &fields_to_fetch).await?.with_env(env);
    if records.len() as i64 == MAX_SEARCH_LIMIT {
        // avoid out of memory
        return Err(OdooError::user("Cannot search, too many attachments"));
    }
    let records = records.filtered_access(operation).await?;
    // [('id', 'any!', query_with_ids)] is optimized in sec_domain
    Ok(sec_domain.or_(Domain::condition(
        "id",
        "any!",
        CondValue::Query(records._as_query(false)?),
    )))
}

// ---------------------------------------------------------------------------
// `_compute_res_access`
// ---------------------------------------------------------------------------

/// `_compute_res_access(operation)`: check access for attachments.
///
/// Rules:
///
/// - If we have `res_model and res_id`, the attachment is accessible if the
///   referenced model is accessible. Also, when `res_field != False` and
///   the user is not an administrator, we check the access on the field.
/// - If we don't have a referenced record, the attachment is accessible to
///   the administrator and the creator of the attachment.
async fn compute_res_access_impl(recs: &Records, operation: &str) -> OdooResult<()> {
    if !((operation == "read" || operation == "write") && recs.env().su()) {
        return Err(OdooError::internal(
            "assert operation in ('read', 'write') and self.env.su",
        ));
    }
    let field_name = format!("res_access_{operation}");

    // collect the records to check (by model)
    let mut model_ids: ModelIds = Vec::new(); // {model_name: set(ids)}
    let mut att_model_ids: Vec<(Id, (String, i64))> = Vec::new(); // [(att_id, (res_model, res_id))]
    // DLE P173: `test_01_portal_attachment` — fetch only these fields
    let security_fnames: Vec<&str> = SECURITY_FIELDS.to_vec();
    recs.fetch(Some(security_fnames.as_slice())).await?;
    let user_model = recs.sudo(false);
    let mut forbidden_ids: Vec<Id> = Vec::new();
    let is_system = user_is_system(recs).await?;
    for attachment in recs.iter() {
        let att_id = attachment.id()?;
        let res_model = attachment.get("res_model").await?;
        let res_id = attachment.get("res_id").await?;
        if !is_system {
            if !res_id.is_truthy() {
                // `attachment.create_uid.id != self.env.uid`
                let create_uid = attachment.get("create_uid").await?;
                if create_uid.as_i64() != Some(recs.env().uid()) {
                    forbidden_ids.push(att_id);
                    continue;
                }
            }
            let res_field = attachment.get("res_field").await?;
            if res_field.is_truthy() {
                let res_field_name = res_field.as_str().unwrap_or_default();
                let field = recs
                    .env()
                    .try_model(res_model.as_str().unwrap_or_default())
                    .ok()
                    .and_then(|model| model.class().field(res_field_name).cloned());
                // field does not exist -> forbidden, like `field is None`
                let allowed = match &field {
                    Some(field) => user_model.has_field_access(field, operation).await?,
                    None => false,
                };
                if !allowed {
                    forbidden_ids.push(att_id);
                    continue;
                }
            }
        }
        if res_model.is_truthy() && res_id.is_truthy() {
            let model_name = res_model.as_str().unwrap_or_default().to_string();
            let res_id_int = res_id.as_i64().unwrap_or(0);
            add_model_id(&mut model_ids, res_model, res_id);
            att_model_ids.push((att_id, (model_name, res_id_int)));
        }
    }
    let forbidden_pairs = inaccessible_comodel_records(recs, &model_ids, operation).await?;
    for (att_id, (res_model, res_id)) in &att_model_ids {
        if forbidden_pairs.iter().any(|(model, id)| model == res_model && id == res_id) {
            forbidden_ids.push(att_id.clone());
        }
    }

    if !forbidden_ids.is_empty() {
        let mut forbidden = recs.browse(forbidden_ids);
        if model_ids.iter().any(|(model, _)| model.as_str() == Some("ir.attachment")) {
            // access depends on another attachment in self
            let attachment_res_ids: HashSet<i64> = model_ids
                .iter()
                .find(|(model, _)| model.as_str() == Some("ir.attachment"))
                .map(|(_, ids)| ids.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            let self_ids: HashSet<i64> = recs.ids().iter().filter_map(Id::as_i64).collect();
            loop {
                let forbidden_now: HashSet<i64> =
                    forbidden.ids().iter().filter_map(Id::as_i64).collect();
                let allowed = forbidden
                    .filtered(|att| {
                        let self_ids = self_ids.clone();
                        let attachment_res_ids = attachment_res_ids.clone();
                        let forbidden_now = forbidden_now.clone();
                        Box::pin(async move {
                            let res_model = att.get("res_model").await?;
                            let res_id = att.get("res_id").await?.as_i64();
                            Ok(
                                res_model.as_str() == Some("ir.attachment") // another attachment in self
                                    && res_id.is_some_and(|id| self_ids.contains(&id))
                                    && res_id.is_some_and(|id| !forbidden_now.contains(&id)) // that attachment is allowed
                                    && res_id.is_some_and(|id| attachment_res_ids.contains(&id)), // the attachment access depends on res_model
                            )
                        })
                    })
                    .await?;
                if allowed.is_empty() {
                    break;
                }
                forbidden = forbidden.difference(&allowed)?;
            }
        }
        // avoid cache pollution
        forbidden
            .invalidate_recordset(Some(security_fnames.as_slice()), true)
            .await?;
        let final_forbidden: HashSet<Id> = forbidden.ids().iter().cloned().collect();
        for attachment in recs.iter() {
            let allowed = !final_forbidden.contains(&attachment.id()?);
            attachment.set(&field_name, Value::Bool(allowed)).await?;
        }
    } else {
        recs.set(&field_name, Value::Bool(true)).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The `_search` override
// ---------------------------------------------------------------------------

/// `_search(domain, offset=0, limit=None, order=None, *, active_test=True,
/// bypass_access=False)`: filter the search by the read access in SQL, then
/// drop the rest in Python (`_filtered_access`).
///
/// Returns the `Query`, which the registered form converts to its SQL (the
/// calling convention cannot carry a `Query` — see the status file).
async fn search_impl(
    recs: &Records,
    domain_arg: &Domain,
    offset: i64,
    limit: Option<i64>,
    order: Option<&str>,
    active_test: bool,
    bypass_access: bool,
) -> OdooResult<Query> {
    // assert not self._active_name, "active name not supported on ir.attachment"
    if recs.class().active_name().is_some() {
        return Err(OdooError::internal("active name not supported on ir.attachment"));
    }
    let mut domain = domain_arg.clone();
    if !recs
        .env()
        .context()
        .get("skip_res_field_check")
        .is_some_and(Value::is_truthy)
        && !domain.iter_conditions().iter().any(|cond| {
            let (field_expr, _, _) = condition_triple(cond);
            field_expr == "id" || field_expr == "res_field"
        })
        && !bypass_access
    {
        domain = domain.and_(Domain::condition("res_field", "=", Value::Bool(false)));
    }

    let mut domain = domain.optimize_full(recs, None).await?;
    if recs.env().su() || bypass_access || domain.is_false() {
        return recs._search(&domain, offset, limit, order, active_test, bypass_access).await;
    }
    if recs
        .env()
        .context()
        .get("_generating_sql_for_fields")
        .is_some_and(Value::is_truthy)
    {
        return Err(OdooError::internal("Cannot generate SQL for whole ir.attachment"));
    }
    let res_models = condition_values(recs, "res_model", &domain).await?;
    let res_models_count =
        res_models.as_ref().and_then(Value::len).unwrap_or(0);
    if 0 < res_models_count && res_models_count <= MAX_COMODELS_FOR_DOMAIN {
        return recs._search(&domain, offset, limit, order, active_test, bypass_access).await;
    }

    // Filter in SQL with the read access domain, where res_access_* keep
    // the attachments they may accept and conditions SQL cannot express
    // keep every attachment. The check in Python drops the rest.
    let is_system = user_is_system(recs).await?;
    let ordered = order.is_some();
    let fields_to_fetch: Vec<FieldDef> = SECURITY_FIELDS
        .iter()
        .map(|name| Ok(recs.class().get_field(name)?.clone()))
        .collect::<OdooResult<Vec<_>>>()?;
    let mut base_domain = domain.map_conditions(&mut |cond| {
        let (field_expr, _, _) = condition_triple(cond);
        match allow_sudo_search(recs.class(), &field_expr) {
            Ok(true) => Domain::from(cond.clone()),
            _ => Domain::true_(),
        }
    });
    if base_domain.iter_legacy() == domain.iter_legacy() {
        domain = Domain::true_();
    }
    let access_domain = recs.access_domain("read").await?;
    let access_domain = access_domain.optimize(recs).await?;
    let access_domain = access_domain.map_conditions(&mut |cond| to_sql_domain(cond, recs, is_system));
    base_domain = base_domain.and_(access_domain);

    if !allow_sudo_search(recs.class(), order.unwrap_or_default())? {
        let query = recs
            ._search(
                &base_domain,
                0,
                Some(MAX_SEARCH_LIMIT),
                Some("res_model nulls first, res_id, id"),
                false,
                true,
            )
            .await?;
        let records = recs._fetch_query(&query, &fields_to_fetch).await?;
        if records.len() as i64 == MAX_SEARCH_LIMIT {
            // avoid out of memory
            return Err(OdooError::user("Cannot search, too many attachments"));
        }
        let until = limit.map(|limit| offset + limit);
        let records = records
            .filtered_access("read")
            .await?
            .filtered_domain(&domain)
            .await?
            .sorted(order, false)
            .await?;
        let start = offset.max(0) as usize;
        let end = until.map(|until| until.max(0) as usize);
        return Ok(records.slice(start, end)._as_query(ordered)?);
    }
    if limit.is_none() {
        let query = recs._search(&base_domain, 0, None, order, false, true).await?;
        let records = recs._fetch_query(&query, &fields_to_fetch).await?;
        let records = records
            .filtered_access("read")
            .await?
            .filtered_domain(&domain)
            .await?;
        return Ok(records.slice(offset.max(0) as usize, None)._as_query(ordered)?);
    }
    // Fetch by small batches
    let mut sub_offset = 0i64;
    let limit = limit.unwrap_or(0) + offset;
    let mut result: Vec<Id> = Vec::new();
    let order = if ordered { order } else { Some("res_model nulls first, id") };
    while (result.len() as i64) < limit {
        let query = recs
            ._search(&base_domain, sub_offset, Some(IN_MAX), order, false, true)
            .await?;
        let records = recs._fetch_query(&query, &fields_to_fetch).await?;
        let records = records
            .filtered_access("read")
            .await?
            .filtered_domain(&domain)
            .await?;
        result.extend(records.ids().iter().cloned());
        if records.len() < IN_MAX as usize {
            // There are no more records
            break;
        }
        sub_offset += IN_MAX;
    }
    let start = (offset.max(0) as usize).min(result.len());
    let end = (limit.max(0) as usize).min(result.len()).max(start);
    Ok(recs.browse(result[start..end].to_vec())._as_query(ordered)?)
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5), in the Python file order.
// ---------------------------------------------------------------------------

super::method! {
    /// `_check_serving_attachments(self)`: restrict writing on attachments
    /// that could be served by the ir.http's dispatch exception handling.
    pub async fn _check_serving_attachments(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        if recs.env().is_admin().await? {
            return Ok(Ret::None);
        }
        for attachment in recs.iter() {
            let type_ = attachment.get("type").await?;
            let url = attachment.get("url").await?;
            // XDO note: if read on sudo, read twice, one for constraints, one for _inverse_raw as user
            if type_.as_str() == Some("binary") && url.is_truthy() {
                let groups = call_value(
                    attachment.call("get_serving_groups", &[], &Object::new()).await?,
                    "get_serving_groups",
                )?;
                let mut allowed = false;
                if let Some(items) = groups.as_slice() {
                    for group in items {
                        let has_group = call_value(
                            recs.env()
                                .user()
                                .call("has_group", &[group.clone()], &Object::new())
                                .await?,
                            "res.users.has_group",
                        )?;
                        if has_group.is_truthy() {
                            allowed = true;
                            break;
                        }
                    }
                }
                if !allowed {
                    return Err(OdooError::validation(
                        "Sorry, you are not allowed to write on this document",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `_check_circular_attachment(self)`: an attachment cannot be attached
    /// to itself.
    pub async fn _check_circular_attachment(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        for record in recs.sudo(true).iter() {
            if record.get("res_model").await?.as_str() == Some("ir.attachment") {
                let id = record.id()?.as_i64();
                let res_id = record.get("res_id").await?.as_i64();
                if id.is_some() && id == res_id {
                    return Err(OdooError::validation(format!(
                        "You cannot attach an attachment to itself.\n\
                         Attachment {record} cannot have res_id: {record}"
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `check(mode, values=None)`: restricts the access to an ir.attachment,
    /// according to referred mode. Deprecated since 19.0: use `check_access`.
    pub async fn check(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mode: String = p.get("mode", String::new())?;
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        _logger().warning("Since 19.0, use check_access (DeprecationWarning)");
        // Always require an internal user (aka, employee) to access to a attachment
        if !(recs.env().is_admin().await? || user_is_internal(recs).await?) {
            return Err(OdooError::access("Sorry, you are not allowed to access this document."));
        }
        recs.check_access(&mode).await?;
        if let Some(values) = values {
            let model = values.get("res_model").cloned().unwrap_or(Value::Null);
            let res_id = values.get("res_id").cloned().unwrap_or(Value::Null);
            let model_and_ids: ModelIds = vec![(model, vec![res_id])];
            let inaccessible =
                inaccessible_comodel_records(recs, &model_and_ids, &mode).await?;
            if !inaccessible.is_empty() {
                return Err(OdooError::access(
                    "Sorry, you are not allowed to access this document.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `_make_access_error_message(operation, domain)`: the `AccessError` of
    /// the attachment model. The Python *returns* the exception; the
    /// registered form raises it, like the BaseModel implementation
    /// (models_access.rs).
    pub async fn _make_access_error_message(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        let domain_value: Value = p.get("domain", v!([]))?;
        p.done()?;
        let domain = Domain::and_values(&domain_value)?;
        if !domain.is_false() {
            let records = recs.slice(0, Some(6));
            let message = format!(
                "Sorry, you are not allowed to access this document. \
                 Please contact your system administrator.\n\n\
                 (Operation: {operation})\n\n\
                 Records: {records}, User: {}",
                recs.env().uid(),
            );
            return Err(OdooError::access(message));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

super::method! {
    /// `_compute_res_access(self, operation)`: the shared implementation of
    /// the `res_access_read` / `res_access_write` compute methods.
    pub async fn _compute_res_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        compute_res_access_impl(recs, &operation).await?;
        Ok(Ret::None)
    }
}

super::method! {
    /// `res_access_read` compute (`lambda self: self._compute_res_access('read')`).
    pub async fn _compute_res_access_read(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_res_access_impl(recs, "read").await?;
        Ok(Ret::None)
    }
}

super::method! {
    /// `res_access_write` compute (`lambda self: self._compute_res_access('write')`).
    pub async fn _compute_res_access_write(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_res_access_impl(recs, "write").await?;
        Ok(Ret::None)
    }
}

super::method! {
    /// `_search_res_access(self, operation, domain_operator)`: the shared
    /// implementation of the `res_access_*` search methods.
    pub async fn _search_res_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        let domain_operator: String = p.get("domain_operator", String::new())?;
        p.done()?;
        let domain = search_res_access_impl(recs, &operation, &domain_operator).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

super::method! {
    /// `res_access_read` search (`lambda self, operator, value:
    /// self._search_res_access('read', operator)`).
    pub async fn _search_res_access_read(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_operator: String = p.get("operator", String::new())?;
        let _value: Option<Value> = p.opt("value")?;
        p.done()?;
        let domain = search_res_access_impl(recs, "read", &domain_operator).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

super::method! {
    /// `res_access_write` search (`lambda self, operator, value:
    /// self._search_res_access('write', operator)`).
    pub async fn _search_res_access_write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_operator: String = p.get("operator", String::new())?;
        let _value: Option<Value> = p.opt("value")?;
        p.done()?;
        let domain = search_res_access_impl(recs, "write", &domain_operator).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

super::method! {
    /// `_inaccessible_comodel_records(model_and_ids, operation)`: the
    /// `(res_model, res_id)` pairs the current user may not access; the port
    /// collects the Python generator into a list of pairs.
    pub async fn _inaccessible_comodel_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_and_ids: Value = p.get("model_and_ids", Value::Null)?;
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let mut map: ModelIds = Vec::new();
        if let Some(object) = model_and_ids.as_object() {
            for (model, ids) in object {
                map.push((
                    Value::from(model.as_str()),
                    ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
                ));
            }
        }
        let pairs = inaccessible_comodel_records(recs, &map, &operation).await?;
        let rows = pairs
            .into_iter()
            .map(|(model, id)| Value::from_vec([Value::from(model), Value::Int(id)]))
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}

super::method! {
    /// `_search(domain, offset=0, limit=None, order=None, *, active_test=True,
    /// bypass_access=False)`: filter the search by the read access; the built
    /// `Query` cannot travel in a `Ret`, so the registered form returns the
    /// SQL of its select, like the BaseModel `_search` (models_search.rs).
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        let active_test: bool = p.get("active_test", true)?;
        let bypass_access: bool = p.get("bypass_access", false)?;
        p.done()?;
        let query = search_impl(
            recs,
            &Domain::new(&domain)?,
            offset,
            rpc_limit(limit.as_ref()),
            order.as_deref(),
            active_test,
            bypass_access,
        )
        .await?;
        Ok(Ret::Value(Value::from(query.select(&[])?.sql_tuple().0)))
    }
}

/// The methods of this module, in the Python file order.
pub fn methods() -> Vec<Method> {
    vec![
        Method::new("_check_serving_attachments", _check_serving_attachments),
        Method::new("_check_circular_attachment", _check_circular_attachment)
            .constrains(&["res_model", "res_id"]),
        Method::new("check", check).model(),
        Method::new("_make_access_error_message", _make_access_error_message),
        Method::new("_compute_res_access", _compute_res_access),
        Method::new("_compute_res_access_read", _compute_res_access_read),
        Method::new("_compute_res_access_write", _compute_res_access_write),
        Method::new("_search_res_access", _search_res_access),
        Method::new("_search_res_access_read", _search_res_access_read),
        Method::new("_search_res_access_write", _search_res_access_write),
        Method::new("_inaccessible_comodel_records", _inaccessible_comodel_records),
        Method::new("_search", _search).model(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `add_model_id`: the set semantics of the Python `defaultdict(set)`.
    #[test]
    fn test_add_model_id() {
        let mut map: ModelIds = Vec::new();
        add_model_id(&mut map, v!("res.partner"), v!(1));
        add_model_id(&mut map, v!("res.partner"), v!(2));
        add_model_id(&mut map, v!("res.partner"), v!(1)); // deduplicated
        add_model_id(&mut map, v!("res.users"), v!(3));
        assert_eq!(map.len(), 2);
        assert_eq!(map[0].0.as_str(), Some("res.partner"));
        assert_eq!(map[0].1.len(), 2);
        assert_eq!(map[1].0.as_str(), Some("res.users"));
        assert_eq!(map[1].1.len(), 1);
    }

    /// `in_value_is_true_only`: the `set(cond.value) == {True}` check of the
    /// `to_sql` closure (ir_attachment.py:885). Python's loose equality makes
    /// `set([1]) == {True}` true (`True == 1`), as the port's `py_eq`.
    #[test]
    fn test_in_value_is_true_only() {
        assert!(in_value_is_true_only(&v!([true])));
        assert!(in_value_is_true_only(&v!([1])));
        assert!(!in_value_is_true_only(&v!([true, false])));
        assert!(!in_value_is_true_only(&v!(true)));
        assert!(!in_value_is_true_only(&v!([])));
    }
}
