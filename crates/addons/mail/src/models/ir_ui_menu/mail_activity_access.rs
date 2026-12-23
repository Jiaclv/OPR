//! Port of the access machinery of `MailActivity`
//! (`odoo/addons/mail/models/mail_activity.py`, unit mail-mdl-ir_ui_menu):
//! `_compute_res_access`, `_make_access_error_message`, the `_search`
//! override and `_search_res_access`, with the local ports of the
//! `ir_attachment.py` helpers the Python module imports
//! (`condition_values`, `allow_sudo_search`) and of the `mail_message.py`
//! module constants (`MAX_COMODELS_FOR_DOMAIN`, `MAX_SEARCH_LIMIT`).

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain, DomainCondition};
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Ret;
use odoo_orm::models_search::rpc_limit;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;

/// `MAX_COMODELS_FOR_DOMAIN` (mail_message.py:31): the canonical port lives
/// in `models/mail_message.rs` (unit mail-mdl-mail_message) — keep in sync
/// until the integrator dedupes the two definitions.
const MAX_COMODELS_FOR_DOMAIN: usize = 5;

/// `MAX_SEARCH_LIMIT` (mail_message.py:32): idem, keep in sync.
const MAX_SEARCH_LIMIT: i64 = odoo_tools::constants::IN_MAX * 10;

/// ``{document_model_name: {document_id: [activity_ids]}}``: the
/// `model_docid_actids` argument of [`find_allowed_doc_ids`] (mirrors the
/// `DocIdsByModel` type of the `mail_message.rs` port).
pub(crate) type DocIdsByModel = BTreeMap<String, BTreeMap<i64, Vec<i64>>>;

/// `exists_in_cache(records, hint_field='')` (mail_message.py:44): the port
/// lives in `models/mail_message.rs` (unit mail-mdl-mail_message); the unit
/// crates do not see each other until integration, where this body is
/// replaced by the shared one.
async fn exists_in_cache(records: &Records, hint_field: &str) -> OdooResult<Records> {
    let _ = (records, hint_field);
    todo!("TODO(port): mail_activity.py:476 uses mail_message.exists_in_cache (unit mail-mdl-mail_message)")
}

/// `_find_allowed_doc_ids(env, model_ids, operation)` (mail_message.py:66):
/// idem, ported by unit mail-mdl-mail_message.
async fn find_allowed_doc_ids(env: &odoo_orm::environments::Environment, model_ids: &DocIdsByModel, operation: &str)
    -> OdooResult<BTreeSet<i64>>
{
    let _ = (env, model_ids, operation);
    todo!("TODO(port): mail_activity.py:313 uses mail_message._find_allowed_doc_ids (unit mail-mdl-mail_message)")
}

// ---------------------------------------------------------------------------
// The helpers mail_activity.py imports from base/models/ir_attachment.py
// (port of ir_attachment.py:53-80; the canonical port lives in the
// base-ir-attachment unit — the integrator hoists one shared version).
// ---------------------------------------------------------------------------

/// The `(field_expr, operator, value)` triple of a condition, through its
/// legacy leaf form (the port's `DomainCondition` fields are crate-private).
pub(crate) fn condition_triple(cond: &DomainCondition) -> (String, String, Value) {
    let legacy = Domain::from(cond.clone()).iter_legacy();
    match legacy.first().and_then(Value::as_slice) {
        Some([field, operator, value]) => (
            field.as_str().unwrap_or_default().to_string(),
            operator.as_str().unwrap_or_default().to_string(),
            value.clone(),
        ),
        _ => (String::new(), String::new(), Value::Null),
    }
}

/// `condition_values(model, field_name, domain)` (ir_attachment.py:53): get
/// the values in the domain for a specific field name — the values appearing
/// in the `in` conditions that would be restricted to by the domain.
pub(crate) async fn condition_values(model: &Records, field_name: &str, domain: &Domain) -> OdooResult<Option<Value>> {
    let domain = domain.optimize(model).await?;
    let mapped = domain.map_conditions(&mut |cond| {
        let (cond_field, cond_operator, _) = condition_triple(cond);
        if cond_field == field_name && cond_operator == "in" {
            Domain::from(cond.clone())
        } else {
            Domain::true_()
        }
    });
    let optimized = mapped.optimize(model).await?;
    Ok(optimized
        .iter_conditions()
        .first()
        .map(|condition| condition_triple(condition).2))
}

/// `allow_sudo_search(model, field_expr_or_order)` (ir_attachment.py:69):
/// whether every field of the comma-separated field expressions / order
/// allows searching with sudo.
///
/// Python reads the `allow_sudo_search` attribute of each field; the port
/// reads [`super::mail_activity::ALLOW_SUDO_SEARCH_FIELDS`]. An unknown field
/// name raises, like the Python `model._fields[field_name]` subscript.
pub(crate) fn allow_sudo_search(class: &odoo_orm::model_class::ModelClass, field_expr_or_order: &str) -> OdooResult<bool> {
    if field_expr_or_order.is_empty() {
        return Ok(true);
    }
    for part in field_expr_or_order.split(',') {
        // field_expr, _, _ = part.lstrip().partition(' ')
        let field_expr = part.trim_start();
        let field_expr = field_expr.split_once(' ').map_or(field_expr, |(head, _)| head);
        // field_name, _, _ = field_expr.partition('.')
        let field_name = field_expr.split_once('.').map_or(field_expr, |(head, _)| head);
        if odoo_orm::models_write::MAGIC_COLUMNS.contains(&field_name) {
            continue;
        }
        let Some(_field) = class.field(field_name) else {
            return Err(OdooError::internal(format!("KeyError: {field_name}")));
        };
        if !super::mail_activity::ALLOW_SUDO_SEARCH_FIELDS.contains(&field_name) {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// `_compute_res_access` (mail_activity.py:293)
// ---------------------------------------------------------------------------

/// The body of `_compute_res_access(operation)`: determine the subset of
/// ``self`` for which ``operation`` is allowed. A custom implementation is
/// done on activities as this document has some access rules and is based on
/// related document for activities that are not covered by those rules.
async fn compute_res_access_impl(recs: &Records, operation: &str) -> OdooResult<()> {
    // assert self.env.su
    if !recs.env().su() {
        return Err(OdooError::internal("assert self.env.su"));
    }
    let field_name = format!("res_access_{operation}");

    // if not self or not self.browse().sudo(False).has_access(operation):
    if recs.is_empty() || !recs.browse(()).sudo(false).has_access(operation).await? {
        recs.set(&field_name, Value::Bool(false)).await?;
        return Ok(());
    }

    // now check access on related document of 'activities', and collect the
    // ids of forbidden activities
    // model_docid_actids = defaultdict(lambda: defaultdict(list))
    let mut model_docid_actids: DocIdsByModel = BTreeMap::new();
    for activity in recs.iter() {
        let res_model = activity.get("res_model").await?;
        let res_id = activity.get("res_id").await?;
        if res_model.is_truthy() && res_id.is_truthy() {
            // model_docid_actids[activity.res_model][activity.res_id].append(activity.id)
            let Some(model) = res_model.as_str() else {
                return Err(OdooError::internal("_compute_res_access: res_model is not a string"));
            };
            let Some(res_id) = res_id.as_i64() else {
                return Err(OdooError::internal("_compute_res_access: res_id is not an id"));
            };
            let Some(activity_id) = activity.id()?.as_i64() else {
                continue; // Python appends the NewId too; the allowed set holds real ids
            };
            model_docid_actids
                .entry(model.to_string())
                .or_default()
                .entry(res_id)
                .or_default()
                .push(activity_id);
        }
    }

    // allowed = _find_allowed_doc_ids(self.env(su=False), model_docid_actids, operation)
    let env = recs.env().derived(None, None, Some(false))?;
    let allowed = find_allowed_doc_ids(&env, &model_docid_actids, operation).await?;
    // for activity in self: activity[field_name] = activity.id in allowed
    for activity in recs.iter() {
        let activity_id = activity.id()?.as_i64().unwrap_or(-1);
        activity.set(&field_name, Value::Bool(allowed.contains(&activity_id))).await?;
    }
    Ok(())
}

method! {
    /// `_compute_res_access(self, operation)` (mail_activity.py:293): the
    /// shared implementation of the `res_access_*` compute methods.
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

method! {
    /// `res_access_read` compute (`lambda self: self._compute_res_access('read')`).
    pub async fn _compute_res_access_read(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_res_access_impl(recs, "read").await?;
        Ok(Ret::None)
    }
}

method! {
    /// `res_access_write` compute (`lambda self: self._compute_res_access('write')`).
    pub async fn _compute_res_access_write(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_res_access_impl(recs, "write").await?;
        Ok(Ret::None)
    }
}

method! {
    /// `res_access_create` compute (`lambda self: self._compute_res_access('create')`).
    pub async fn _compute_res_access_create(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_res_access_impl(recs, "create").await?;
        Ok(Ret::None)
    }
}

method! {
    /// `res_access_unlink` compute (`lambda self: self._compute_res_access('unlink')`).
    pub async fn _compute_res_access_unlink(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        compute_res_access_impl(recs, "unlink").await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_make_access_error_message(operation, domain)` (mail_activity.py:317).
    pub async fn _make_access_error_message(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        let domain_value: Value = p.get("domain", v!([]))?;
        p.done()?;
        // self.invalidate_recordset()  # avoid cache pollution
        recs.invalidate_recordset(None, true).await?;
        let domain = Domain::and_values(&domain_value)?;
        if !domain.is_false() {
            // return AccessError(self.env._(...))
            let ids6 = Value::from_vec(
                recs.ids().iter().take(6).map(Id::to_value).collect::<Vec<_>>(),
            );
            let message = format!(
                "The requested operation cannot be completed due to security restrictions. \
                 Please contact your system administrator.\n\n\
                 (Document type: {}, Operation: {operation})\n\n\
                 Records: {}, User: {}",
                recs.class().description(),
                ids6.py_repr(),
                recs.env().uid(),
            );
            return Err(OdooError::access(message));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

// ---------------------------------------------------------------------------
// `_search` (mail_activity.py:440)
// ---------------------------------------------------------------------------

/// The body of the `_search` override: implement custom access rules and
/// `active_test` behavior.
///
/// This method enhances the standard search in two ways:
///
/// 1.  **Archived Records Search**: If the search domain includes a filter on
///     the 'Done Date' (`date_done`) field, the search automatically includes
///     archived records (`active_test=False`). This allows users to find
///     past activities that have been completed and subsequently archived.
///
/// 2.  **Custom Access Rights**: It filters search results to only include
///     activities the current user is allowed to see. An activity is
///     accessible if the user is the assignee (`user_id`), or if they have
///     read access to the related document (`res_model`, `res_id`). This
///     logic is detailed in res_access* fields.
///     Superusers bypass this and perform a standard search.
///
/// Returns the `Query` as a token, like the BaseModel `_search`.
async fn search_impl(
    recs: &Records,
    domain_arg: &Domain,
    offset: i64,
    limit: Option<i64>,
    order: Option<&str>,
    bypass_access: bool,
    extra_kwargs: &mut Object,
) -> OdooResult<odoo_orm::query::Query> {
    // domain = Domain(domain).optimize(self)
    let domain = domain_arg.optimize(recs).await?;

    // if any(condition.field_expr == 'date_done' and condition.value
    //        for condition in domain.iter_conditions()):
    //     kwargs['active_test'] = False
    if domain
        .iter_conditions()
        .iter()
        .any(|condition| {
            let (field_expr, _, value) = condition_triple(condition);
            field_expr == "date_done" && value.is_truthy()
        })
    {
        extra_kwargs.insert("active_test".to_string(), Value::Bool(false));
    }

    // domain = Domain(domain).optimize(self)
    let mut domain = domain.optimize(recs).await?;

    // active_test = kwargs.get('active_test', True)
    let active_test = extra_kwargs.get("active_test").map_or(true, Value::is_truthy);

    // Rules do not apply to administrator or when we search only activities assigned
    // to the current user
    let user_id_values = condition_values(recs, "user_id", &domain).await?;
    let pinned_to_current_user = matches!(
        user_id_values.as_ref().and_then(Value::as_slice),
        Some([only]) if only.py_eq(&Value::from(recs.env().uid())),
    );
    if recs.env().su() || bypass_access || domain.is_false() || pinned_to_current_user {
        // return super()._search(domain, offset, limit, order, bypass_access=bypass_access, **kwargs)
        return recs._search(&domain, offset, limit, order, active_test, bypass_access).await;
    }
    if recs.env().context().get("_generating_sql_for_fields").is_some_and(Value::is_truthy) {
        // raise ValueError("Cannot generate SQL for whole mail.activity")
        return Err(OdooError::internal("Cannot generate SQL for whole mail.activity"));
    }

    // search by ids
    if let Some(ids) = condition_values(recs, "id", &domain).await? {
        // (not order or order[:2] == 'id') and domain.map_conditions(...).is_true()
        let trivial_order = order.is_none() || order.is_some_and(|order| order.starts_with("id"));
        let only_id_conditions = domain
            .map_conditions(&mut |cond| {
                let (field_expr, operator, _) = condition_triple(cond);
                if field_expr == "id" && operator == "in" {
                    Domain::true_()
                } else {
                    Domain::from(cond.clone())
                }
            })
            .is_true();
        let ordered = order.is_some();
        let records = if trivial_order && only_id_conditions {
            // trivial domain, can skip search, in most cases check access removes inexisting records
            let records = exists_in_cache(&recs.browse(super::ids_of_value(&ids)), "res_model").await?;
            let ret = records.call("_filtered_access", &[v!("read")], &Object::new()).await?;
            let mut records = super::ret_records(ret, "_filtered_access")?;
            // if order: records = records.sorted(order)
            if let Some(order) = order {
                records = records.sorted(Some(order), false).await?;
            }
            records
        } else {
            // records = self.browse(super()._search(domain, order=order, **kwargs))
            let query = recs._search(&domain, 0, None, order, active_test, bypass_access).await?;
            let result_ids = query.get_result_ids().await?;
            let records = recs.browse(result_ids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>());
            let ret = records.call("_filtered_access", &[v!("read")], &Object::new()).await?;
            super::ret_records(ret, "_filtered_access")?
        };
        // if offset > 0: records = records[offset:]
        let records = if offset > 0 { records.slice(offset as usize, None) } else { records };
        // if limit is not None: records = records[:limit]
        let records = match limit {
            Some(limit) => records.slice(0, Some(limit as usize)),
            None => records,
        };
        // return records._as_query(ordered=bool(order))
        return records._as_query(ordered);
    }

    // searching for a subset of models
    // res_model_names = condition_values(self, 'res_model', domain) or ()
    let res_model_names = condition_values(recs, "res_model", &domain).await?;
    let res_model_names_len = res_model_names.as_ref().and_then(Value::len).unwrap_or(0);
    if 0 < res_model_names_len && res_model_names_len <= MAX_COMODELS_FOR_DOMAIN {
        // return super()._search(domain, offset, limit, order, bypass_access=bypass_access, **kwargs)
        return recs._search(&domain, offset, limit, order, active_test, bypass_access).await;
    }

    let ordered = order.is_some();
    // fields_to_fetch = [self._fields[name] for name in SECURITY_FIELDS]
    let fields_to_fetch: Vec<FieldDef> = super::mail_activity::SECURITY_FIELDS
        .iter()
        .map(|name| Ok(recs.class().get_field(name)?.clone()))
        .collect::<OdooResult<Vec<_>>>()?;
    // base_domain = domain.map_conditions(lambda c: c if allow_sudo_search(self, c.field_expr) else Domain.TRUE)
    let base_domain = domain.map_conditions(&mut |cond| {
        let (field_expr, _, _) = condition_triple(cond);
        match allow_sudo_search(recs.class(), &field_expr) {
            Ok(true) => Domain::from(cond.clone()),
            _ => Domain::true_(),
        }
    });
    // if base_domain == domain: domain = Domain.TRUE
    if base_domain.iter_legacy() == domain.iter_legacy() {
        domain = Domain::true_();
    }
    if !allow_sudo_search(recs.class(), order.unwrap_or_default())? {
        // query = super()._search(base_domain, order='res_model nulls first, res_id, id',
        //     limit=MAX_SEARCH_LIMIT, active_test=active_test, bypass_access=True)
        let query = recs
            ._search(
                &base_domain,
                0,
                Some(MAX_SEARCH_LIMIT),
                Some("res_model nulls first, res_id, id"),
                active_test,
                true,
            )
            .await?;
        let records = recs._fetch_query(&query, &fields_to_fetch).await?;
        if records.len() as i64 == MAX_SEARCH_LIMIT {
            // avoid out of memory
            return Err(OdooError::user("Cannot search, too many activities"));
        }
        // until = None if limit is None else offset + limit
        let until = limit.map(|limit| offset + limit);
        let ret = records.call("_filtered_access", &[v!("read")], &Object::new()).await?;
        let records = super::ret_records(ret, "_filtered_access")?;
        let records = records.filtered_domain(&domain).await?;
        let records = records.sorted(order, false).await?;
        let start = offset.max(0) as usize;
        let end = until.map(|until| until.max(0) as usize);
        // return records._filtered_access('read').filtered(domain).sorted(order)[offset:until]._as_query(ordered)
        return records.slice(start, end)._as_query(ordered);
    }
    if limit.is_none() {
        // query = super()._search(base_domain, order=order, active_test=active_test, bypass_access=True)
        let query = recs._search(&base_domain, 0, None, order, active_test, true).await?;
        let records = recs._fetch_query(&query, &fields_to_fetch).await?;
        let ret = records.call("_filtered_access", &[v!("read")], &Object::new()).await?;
        let records = super::ret_records(ret, "_filtered_access")?;
        let records = records.filtered_domain(&domain).await?;
        // return records._filtered_access('read').filtered(domain)[offset:]._as_query(ordered)
        return records.slice(offset.max(0) as usize, None)._as_query(ordered);
    }
    // Fetch by small batches
    let mut looping_offset = 0i64;
    // limit += offset
    let limit = limit.unwrap_or(0) + offset;
    let mut result: Vec<Id> = Vec::new();
    // if not ordered: order = 'res_model nulls first, id' — by default, order by
    // model to batch access checks.
    let order = if ordered { order } else { Some("res_model nulls first, id") };
    while (result.len() as i64) < limit {
        let query = recs
            ._search(&base_domain, looping_offset, Some(odoo_tools::constants::IN_MAX), order, active_test, true)
            .await?;
        let records = recs._fetch_query(&query, &fields_to_fetch).await?;
        let ret = records.call("_filtered_access", &[v!("read")], &Object::new()).await?;
        let records = super::ret_records(ret, "_filtered_access")?;
        let records = records.filtered_domain(&domain).await?;
        // result.extend(records._filtered_access('read').filtered(domain)._ids)
        result.extend(records.ids().iter().cloned());
        if records.len() < odoo_tools::constants::IN_MAX as usize {
            // There are no more records
            break;
        }
        looping_offset += odoo_tools::constants::IN_MAX;
    }
    // return self.browse(result[offset:limit])._as_query(ordered)
    let start = (offset.max(0) as usize).min(result.len());
    let end = (limit.max(0) as usize).min(result.len()).max(start);
    Ok(recs.browse(result[start..end].to_vec())._as_query(ordered)?)
}

method! {
    /// `_search(domain, offset=0, limit=None, order=None, *, bypass_access=False,
    /// **kwargs)` (mail_activity.py:440): the built `Query` is returned as a
    /// token, like the BaseModel `_search` (models_search.rs) — the
    /// high-level searches dispatch to this override.
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        let bypass_access: bool = p.get("bypass_access", false)?;
        // `**kwargs` — `active_test` in particular (see `search_impl`)
        let (extra_args, mut extra_kwargs) = p.remaining();
        if !extra_args.is_empty() {
            return Err(OdooError::internal("_search() takes no extra positional argument"));
        }
        let query = search_impl(
            recs,
            &Domain::new(&domain)?,
            offset,
            rpc_limit(limit.as_ref()),
            order.as_deref(),
            bypass_access,
            &mut extra_kwargs,
        )
        .await?;
        Ok(Ret::Value(query.to_token()))
    }
}

// ---------------------------------------------------------------------------
// `_search_res_access` (mail_activity.py:546)
// ---------------------------------------------------------------------------

/// The body of `_search_res_access(operation, domain_operator)`: the security
/// domain restricting a search on the `res_access_*` fields.
async fn search_res_access_impl(recs: &Records, operation: &str, domain_operator: &str) -> OdooResult<Domain> {
    // assert self.env.su
    if !recs.env().su() {
        return Err(OdooError::internal("assert self.env.su"));
    }
    if domain_operator != "in" {
        // Python returns NotImplemented; the port raises the equivalent
        // internal error (see the status file)
        return Err(OdooError::internal(format!(
            "_search_res_access: unsupported domain operator {domain_operator:?} (Python returns NotImplemented)"
        )));
    }
    // env = self.sudo(False).with_context(active_test=False).env
    let env = recs.sudo(false).with_context(vals! {"active_test": false}).env().clone();
    // domain = self.env.context.get('search_domain')
    let domain: Domain = match recs.env().context().get("search_domain").filter(|value| value.is_truthy()) {
        Some(value) => Domain::new(value)?
            .optimize_dynamic(&recs.with_env(env.clone()))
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

    let res_model_names = condition_values(recs, "res_model", &domain).await?;
    if operation != "read" || res_model_names.is_none() {
        // query = self.with_env(env)._search(domain, order='id', limit=MAX_SEARCH_LIMIT,
        //     bypass_access=True)
        let query = recs
            .with_env(env.clone())
            ._search(&domain, 0, Some(MAX_SEARCH_LIMIT), Some("id"), true, true)
            .await?;
        let fields_to_fetch: Vec<FieldDef> = super::mail_activity::SECURITY_FIELDS
            .iter()
            .map(|name| Ok(recs.class().get_field(name)?.clone()))
            .collect::<OdooResult<Vec<_>>>()?;
        let records = recs._fetch_query(&query, &fields_to_fetch).await?;
        if records.len() as i64 == MAX_SEARCH_LIMIT {
            // avoid out of memory
            return Err(OdooError::user("Cannot search, too many activities"));
        }
        let records = records.sudo(false);
        let ret = records.call("_filtered_access", &[Value::from(operation)], &Object::new()).await?;
        let records = super::ret_records(ret, "_filtered_access")?;
        // [('id', 'any!', query_with_ids)] is optimized in sec_domain
        return Ok(Domain::condition("id", "any!", CondValue::Query(records._as_query(false)?)));
    }

    // search by model and res_id
    let mut sec_domain = Domain::false_();
    for res_model_name in res_model_names.as_ref().and_then(Value::as_slice).unwrap_or_default() {
        let Some(res_model_name) = res_model_name.as_str() else {
            continue;
        };
        // if res_model_name not in env: continue
        if !env.contains_model(res_model_name) {
            continue;
        }
        let comodel = env.model(res_model_name);
        // codomain = Domain('res_model', '=', comodel._name)
        let mut codomain = Domain::condition("res_model", "=", Value::from(comodel.model_name()));
        // comodel_res_ids = condition_values(self, 'res_id', domain.map_conditions(
        //     lambda cond: codomain & cond if cond.field_expr == 'res_model' else cond))
        let comodel_res_ids = condition_values(
            recs,
            "res_id",
            &domain.map_conditions(&mut |cond| {
                let (field_expr, _, _) = condition_triple(cond);
                if field_expr == "res_model" {
                    codomain.clone().and_(Domain::from(cond.clone()))
                } else {
                    Domain::from(cond.clone())
                }
            }),
        )
        .await?;
        // similar implementation to what is in mail.message._search
        let mut comodel_domain = Domain::false_();
        let mut comodel_domain_remaining = Domain::true_();
        // for domain_operation, doc_operation in
        //     comodel._mail_get_operation_for_mail_message_operation('read'):
        let ret = comodel
            .call("_mail_get_operation_for_mail_message_operation", &[v!("read")], &Object::new())
            .await?;
        let pairs = super::ret_value(ret, "_mail_get_operation_for_mail_message_operation")?;
        for pair in pairs.as_slice().unwrap_or_default() {
            let Some(parts) = pair.as_slice().filter(|parts| parts.len() == 2) else {
                return Err(OdooError::internal(
                    "_mail_get_operation_for_mail_message_operation entries must be (domain, operation) pairs",
                ));
            };
            let domain_operation = Domain::new_internal(&parts[0])?;
            let doc_operation = parts[1]
                .as_str()
                .ok_or_else(|| OdooError::internal("KeyError: 1"))?
                .to_string();
            // domain_operation, comodel_domain_remaining = (
            //     comodel_domain_remaining & domain_operation,
            //     comodel_domain_remaining & ~domain_operation)
            let next_operation = comodel_domain_remaining.clone().and_(domain_operation.clone());
            comodel_domain_remaining = comodel_domain_remaining.and_(domain_operation.clone().not());
            // comodel_rule = comodel._access_domain(doc_operation)
            let mut comodel_rule = comodel.access_domain(&doc_operation).await?;
            if comodel_rule.is_false() {
                continue;
            }
            if doc_operation == "read" {
                comodel_rule = Domain::true_(); // covered by the search below
            }
            // comodel_domain |= (domain_operation & comodel_rule)
            comodel_domain = comodel_domain.or_(next_operation.and_(comodel_rule));
        }
        // if comodel_res_ids is not None: comodel_domain &= Domain('id', 'in', comodel_res_ids)
        if let Some(comodel_res_ids) = comodel_res_ids {
            comodel_domain = comodel_domain.and_(Domain::condition("id", "in", CondValue::from_value(comodel_res_ids)));
        }
        // comodel_domain = comodel_domain.optimize_full(comodel.sudo())
        let comodel_domain = comodel_domain.optimize_full(&comodel.sudo(true), None).await?;
        // query = comodel._search(comodel_domain)
        let query = comodel._search(&comodel_domain, 0, None, None, true, false).await?;
        if query.is_empty() {
            continue;
        }
        // if query.where_clause: codomain &= Domain('res_id', 'any!', query)
        if query.where_clause()?.is_truthy() {
            codomain = codomain.and_(Domain::condition("res_id", "any!", CondValue::Query(query)));
        }
        // sec_domain |= codomain
        sec_domain = sec_domain.or_(codomain);
    }
    Ok(sec_domain)
}

method! {
    /// `_search_res_access(self, operation, domain_operator)` (mail_activity.py:546):
    /// the shared implementation of the `res_access_*` search methods.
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

method! {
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

method! {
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

method! {
    /// `res_access_create` search (`lambda self, operator, value:
    /// self._search_res_access('create', operator)`).
    pub async fn _search_res_access_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_operator: String = p.get("operator", String::new())?;
        let _value: Option<Value> = p.opt("value")?;
        p.done()?;
        let domain = search_res_access_impl(recs, "create", &domain_operator).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `res_access_unlink` search (`lambda self, operator, value:
    /// self._search_res_access('unlink', operator)`).
    pub async fn _search_res_access_unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_operator: String = p.get("operator", String::new())?;
        let _value: Option<Value> = p.opt("value")?;
        p.done()?;
        let domain = search_res_access_impl(recs, "unlink", &domain_operator).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// A registry with a bare `mail.activity` class (null cursor: statements
    /// succeed and queries return no rows).
    fn test_env() -> Environment {
        let mut class = ModelClass::new("mail.activity", ModelMeta::new("mail.activity"));
        for field in super::super::mail_activity::MailActivity.fields() {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("mail.activity", &name);
            class.fields.insert(name, field);
        }
        let mut registry = Registry::init("test_db", Vec::new());
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("mail.activity", Arc::new(class));
        Environment::null_cursor(Arc::new(registry))
    }

    /// `condition_triple` through the legacy leaf form.
    #[test]
    fn test_condition_triple() {
        let domain = Domain::new(&v!([v!(["res_model", "=", "crm.lead"])])).unwrap();
        let cond = domain.as_condition().expect("a condition");
        let (field, operator, value) = condition_triple(cond);
        assert_eq!(field, "res_model");
        assert_eq!(operator, "=");
        assert_eq!(value, v!("crm.lead"));
    }

    /// `condition_values(model, field_name, domain)` (ir_attachment.py:53):
    /// the `in` values of the field, or none when the domain does not
    /// restrict it. (The helper optimizes the domain first, like Python; the
    /// fixture uses a plain stored char field, whose `in` leaf the optimizer
    /// keeps as a set.)
    #[tokio::test]
    async fn test_condition_values() {
        let env = test_env();
        let recs = env.model("mail.activity");
        let domain = Domain::new(&v!([
            v!(["summary", "in", v!(["Call", "Meeting"])]),
            v!(["feedback", "=", "done"]),
        ]))
        .unwrap();
        let values = condition_values(&recs, "summary", &domain).await.unwrap();
        assert_eq!(values, Some(v!(["Call", "Meeting"])));
        // `=` is rewritten into `in` by the optimizer (`_operator_equal_as_in`,
        // Python and the port alike), so it reads as a restriction too
        let domain = Domain::new(&v!([v!(["summary", "=", "Call"])])).unwrap();
        let values = condition_values(&recs, "summary", &domain).await.unwrap();
        assert_eq!(values, Some(v!(["Call"])));
        // a condition with another operator is not a restriction
        let domain = Domain::new(&v!([v!(["summary", "like", "Call"])])).unwrap();
        let values = condition_values(&recs, "summary", &domain).await.unwrap();
        assert_eq!(values, None);
    }

    /// `allow_sudo_search(class, field_expr_or_order)` (ir_attachment.py:69)
    /// over [`ALLOW_SUDO_SEARCH_FIELDS`].
    #[tokio::test]
    async fn test_allow_sudo_search() {
        let env = test_env();
        let recs = env.model("mail.activity");
        // declared with allow_sudo_search=True
        assert!(allow_sudo_search(recs.class(), "res_model").unwrap());
        assert!(allow_sudo_search(recs.class(), "res_model, res_id").unwrap());
        // not declared
        assert!(!allow_sudo_search(recs.class(), "summary").unwrap());
        // dotted expressions and orders: only the field names matter
        assert!(allow_sudo_search(recs.class(), "res_model.name res_model nulls first").unwrap());
        assert!(!allow_sudo_search(recs.class(), "summary, res_id").unwrap());
        // magic columns pass
        assert!(allow_sudo_search(recs.class(), "id").unwrap());
        // empty is true
        assert!(allow_sudo_search(recs.class(), "").unwrap());
        // an unknown field raises, like `model._fields[field_name]`
        assert!(allow_sudo_search(recs.class(), "no_such_field").is_err());
    }
}
