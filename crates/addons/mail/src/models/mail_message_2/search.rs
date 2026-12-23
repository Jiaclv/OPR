//! Port of the search/access methods of `mail.message`
//! (`odoo/addons/mail/models/mail_message.py`, unit mail-mdl-mail_message_2):
//! the `_search` override (line 443), `_filter_accessible_from_query`
//! (line 584), `_make_access_error_message` (line 759) and
//! `_get_with_access` (line 773).

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method::{Params, Ret};
use odoo_orm::models_search::rpc_limit;
use odoo_orm::query::{Query, TableOrName};
use odoo_orm::records::Records;
use odoo_tools::constants::IN_MAX;
use odoo_tools::sql::{SQL, SqlArg};

use super::computes::MAX_COMODELS_FOR_DOMAIN;
use super::{allow_sudo_search, condition_values, ids_value_list, ret_value};

/// `MAX_SEARCH_LIMIT` (mail_message.py:32). Transcribed from unit
/// mail-mdl-mail_message (`mail_message.rs`), which is not visible from a
/// unit crate. INTEGRATION: use `crate::models::mail_message::MAX_SEARCH_LIMIT`.
pub(crate) const MAX_SEARCH_LIMIT: i64 = 10_000;

/// `_logger` (mail_message.py:28). Transcribed from unit mail-mdl-mail_message.
/// INTEGRATION: use `crate::models::mail_message::LOGGER_NAME`.
pub(crate) const LOGGER_NAME: &str = "odoo.addons.mail.models.mail_message";

odoo_orm::method! {
    /// `_search(self, domain, offset=0, limit=None, order=None, *,
    /// bypass_access=False, **kwargs)` — `@api.model` (mail_message.py:443):
    /// Override that adds specific access rights of mail.message, to remove
    /// ids uid could not see according to our custom rules. Please refer to
    /// res_access fields for more details about those rules.
    pub(crate) async fn _search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_value: Value = p.get("domain", v!([]))?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        let active_test: bool = p.get("active_test", true)?;
        let bypass_access: bool = p.get("bypass_access", false)?;
        // Python: `**kwargs` — forwarded to `super()._search`
        let (_, extra_kwargs) = p.remaining();
        let limit = rpc_limit(limit.as_ref());

        // `domain = Domain(domain).optimize(self)`
        let domain = Domain::new(&domain_value)?.optimize(recs).await?;
        if recs.env().su() || bypass_access || domain.is_false() {
            // `return super()._search(domain, offset, limit, order,
            //                         bypass_access=True, **kwargs)`
            let mut super_kwargs = Object::new();
            super_kwargs.insert("domain".to_string(), Value::from_vec(domain.iter_legacy()));
            super_kwargs.insert("offset".to_string(), Value::Int(offset));
            super_kwargs.insert("limit".to_string(), limit.map_or(null, Value::Int));
            super_kwargs.insert("order".to_string(), order.clone().map_or(null, Value::from));
            super_kwargs.insert("active_test".to_string(), Value::from(active_test));
            super_kwargs.insert("bypass_access".to_string(), v!(true));
            for (key, value) in extra_kwargs {
                super_kwargs.insert(key, value);
            }
            return cx.call_super(recs, &[], &super_kwargs).await;
        }
        if recs.env().context().get("_generating_sql_for_fields").is_some_and(Value::is_truthy) {
            return Err(OdooError::internal("ValueError: Cannot generate SQL for whole mail.message"));
        }

        // Python: `if limit is None or 0 < len(condition_values(self, 'model',
        //             domain) or ()) <= MAX_COMODELS_FOR_DOMAIN
        //         or not allow_sudo_search(self, order): return super()._search(...)`
        let model_values = condition_values(recs, "model", &domain).await?;
        let model_count = match model_values.as_ref().and_then(Value::as_slice) {
            Some(items) => items.len(),
            // Python: `condition_values(...) or ()` — a falsy value is `()`
            None => 0,
        };
        let order_allows_sudo = allow_sudo_search(recs.class(), order.as_deref().unwrap_or(""))?;
        if limit.is_none() || (0 < model_count && model_count <= MAX_COMODELS_FOR_DOMAIN) || !order_allows_sudo {
            let mut super_kwargs = Object::new();
            super_kwargs.insert("domain".to_string(), Value::from_vec(domain.iter_legacy()));
            super_kwargs.insert("offset".to_string(), Value::Int(offset));
            super_kwargs.insert("limit".to_string(), limit.map_or(null, Value::Int));
            super_kwargs.insert("order".to_string(), order.clone().map_or(null, Value::from));
            super_kwargs.insert("active_test".to_string(), Value::from(active_test));
            super_kwargs.insert("bypass_access".to_string(), Value::from(bypass_access));
            for (key, value) in extra_kwargs {
                super_kwargs.insert(key, value);
            }
            return cx.call_super(recs, &[], &super_kwargs).await;
        }

        // `if self._active_name and not kwargs.get('active_test', True):`
        //      domain &= Domain(self._active_name, 'in', [True, False])
        let mut domain = domain;
        if let Some(active_name) = recs.class().active_name() {
            if !active_test {
                domain = domain.and_(Domain::condition(
                    active_name,
                    "in",
                    CondValue::from_value(v!([true, false])),
                ));
            }
        }
        let ordered = order.is_some();
        let limit = limit.expect("checked above") + offset; // Python: `limit += offset`
        let mut looping_offset = 0;
        let mut result: Vec<i64> = Vec::new();
        // `if not ordered: order = 'model nulls first, id'` — by default, order
        // by model to batch access checks (mail_message.py:464-465)
        let order = order.unwrap_or_else(|| "model nulls first, id".to_string());
        // `base_domain = domain.map_conditions(lambda c: c if allow_sudo_search(self, c.field_expr) else Domain.TRUE)`
        // — the decisions are pre-computed per condition (the legacy leaves and
        // the conditions are the same pre-order walk); a KeyError of an unknown
        // field propagates like Python
        let mut allowed = Vec::with_capacity(domain.iter_conditions().len());
        for field_expr in super::condition_field_exprs(&domain) {
            allowed.push(allow_sudo_search(recs.class(), &field_expr)?);
        }
        let mut visited = 0_usize;
        let base_domain = domain.map_conditions(&mut |_cond| {
            let keep = allowed.get(visited).copied().unwrap_or(true);
            visited += 1;
            if keep {
                Domain::from(_cond.clone())
            } else {
                Domain::true_()
            }
        });
        // `if base_domain == domain: domain = Domain.TRUE` — nothing was
        // restricted by the sudo-search rule, the caller domain is checked
        // after the batching instead
        let domain = if base_domain == domain { Domain::true_() } else { domain };
        while (result.len() as i64) < limit {
            // `records = self.browse(super()._search(base_domain,
            //             offset=looping_offset, limit=IN_MAX, order=order,
            //             active_test=False, bypass_access=True))`
            let mut super_kwargs = Object::new();
            super_kwargs.insert("domain".to_string(), Value::from_vec(base_domain.iter_legacy()));
            super_kwargs.insert("offset".to_string(), Value::Int(looping_offset));
            super_kwargs.insert("limit".to_string(), Value::Int(IN_MAX));
            super_kwargs.insert("order".to_string(), Value::from(order.as_str()));
            super_kwargs.insert("active_test".to_string(), v!(false));
            super_kwargs.insert("bypass_access".to_string(), v!(true));
            let token = ret_value(cx.call_super(recs, &[], &super_kwargs).await?, "super()._search()")?;
            let query = Query::from_token(&token).ok_or_else(|| {
                OdooError::internal("super()._search() did not return its query as a token")
            })?;
            // Python: `self.browse(query)` — `Query.__iter__` is the result ids
            let records = recs.browse(query.get_result_ids().await?);
            // `result.extend(records._filtered_access('read').filtered(domain)._ids)`
            let accessible = records.filtered_access("read").await?.filtered_domain(&domain).await?;
            result.extend(accessible.int_ids()?);
            if records.len() < IN_MAX as usize {
                // There are no more records (mail_message.py:480)
                break;
            }
            looping_offset += IN_MAX;
        }
        // `return self.browse(result[offset:limit])._as_query(ordered)`
        let selected = result
            .into_iter()
            .skip(offset as usize)
            .take((limit - offset) as usize)
            .collect::<Vec<i64>>();
        let query = recs.browse(selected)._as_query(ordered)?;
        Ok(Ret::Value(query.to_token()))
    }
}

/// `_filter_accessible_from_query(self, query, operation)` (mail_message.py:584):
/// Return the subset of ``self`` that satisfies the specific conditions
/// for messages. Flush current recordset or the model on empty self.
///
/// Access rules of mail.message:
///     - read: if any
///         - author_id == pid, uid is the author
///         - create_uid == uid, uid is the creator
///         - pid is in the recipients (partner_ids + partner_cc_ids)
///         - pid has been notified (needaction)
///         - uid has access on the related document
///     - write: if any
///         - author_id == pid, uid is the author
///         - pid is in the recipients (partner_ids + partner_cc_ids)
///         - pid has been notified (needaction)
///         - uid has access on the related document
///     - create: if any
///         - no model, no res_id (private message)
///         - is a user notification (private message)
///         - pid in message_follower_ids if model, res_id
///         - uid has access on the related document
///     - unlink: if
///         - uid has access on the related document
///
/// Access on related document is custom custom per model. The rule only
/// applies for messages that are not user notifications.
///
/// Global restriction: non employee users cannot see internal messages (aka logs):
/// 'is_internal' flag on message, 'internal' flag on subtype.
pub(crate) async fn filter_accessible_from_query_impl(
    self_: &Records,
    query: &Query,
    operation: &str,
) -> OdooResult<Records> {
    // Python: `assert query._model._name == self._name`
    let query_model = query
        .model()
        .ok_or_else(|| OdooError::internal("AssertionError: query._model"))?;
    if query_model.model_name() != self_.model_name() {
        return Err(OdooError::internal(format!(
            "AssertionError: query._model._name == self._name ({} != {})",
            query_model.model_name(),
            self_.model_name(),
        )));
    }
    if query.is_empty() {
        return Ok(self_.browse(()));
    }

    // Read the value of messages in order to determine their accessibility.
    // The values are put in 'messages_to_check', and entries are popped
    // once we know they are accessible. At the end, the remaining entries
    // are the invalid ones. (mail_message.py:618-627)
    let fnames = [
        "model",
        "res_id",
        "author_id",
        "create_uid",
        "parent_id",
        "message_type",
        "partner_ids",
        "partner_cc_ids",
    ];
    if !self_.is_empty() {
        self_.flush_recordset(Some(&fnames)).await?;
    } else {
        self_.flush_model(Some(&fnames)).await?;
    }
    self_.model("mail.notification").flush_model(Some(&["mail_message_id", "res_partner_id"])).await?;
    let pid = self_.env().user().recs("partner_id").await?.id()?;

    // Non internal users see only non-private messages (mail_message.py:629-654)
    let table = query.table();
    if query.limit().is_none() {
        query.set_limit(Some(MAX_SEARCH_LIMIT));
    }
    let sql = if operation == "read" || operation == "write" {
        let id_sql = table.id()?;
        query.set_groupby(Some(id_sql.clone()));
        // notified: partner_ids or partner_cc_ids or needaction
        query.add_join(
            "LEFT JOIN",
            "partner_rel".to_string(),
            Some(TableOrName::Name("mail_message_res_partner_rel".to_string())),
            SQL::format(
                "partner_rel.mail_message_id = %s AND partner_rel.res_partner_id = %s",
                [SqlArg::Sql(id_sql.clone()), SqlArg::Value(pid.to_value())],
            )?,
        )?;
        query.add_join(
            "LEFT JOIN",
            "partner_cc_rel".to_string(),
            Some(TableOrName::Name("mail_message_res_partner_cc_rel".to_string())),
            SQL::format(
                "partner_cc_rel.mail_message_id = %s AND partner_cc_rel.res_partner_id = %s",
                [SqlArg::Sql(id_sql.clone()), SqlArg::Value(pid.to_value())],
            )?,
        )?;
        query.add_join(
            "LEFT JOIN",
            "needaction_rel".to_string(),
            Some(TableOrName::Name("mail_notification".to_string())),
            SQL::format(
                "needaction_rel.mail_message_id = %s AND needaction_rel.res_partner_id = %s",
                [SqlArg::Sql(id_sql.clone()), SqlArg::Value(pid.to_value())],
            )?,
        )?;
        let mut selects: Vec<SQL> = Vec::new();
        for fname in ["id", "model", "res_id", "author_id", "parent_id", "message_type", "create_uid"] {
            selects.push(table.get(fname)?);
        }
        selects.push(SQL::new(
            "bool_or(partner_rel.res_partner_id IS NOT NULL OR partner_cc_rel.res_partner_id IS NOT NULL \
             OR needaction_rel.res_partner_id IS NOT NULL) AS notified",
        )?);
        query.select(&selects)?
    } else if operation == "create" || operation == "unlink" {
        let mut selects: Vec<SQL> = Vec::new();
        for fname in ["id", "model", "res_id", "author_id", "parent_id", "message_type"] {
            selects.push(table.get(fname)?);
        }
        query.select(&selects)?
    } else {
        // Python: `raise ValueError(_('Wrong operation name (%s)', operation))`
        return Err(OdooError::internal(format!("Wrong operation name ({operation})")));
    };
    // skip flush which is already done (mail_message.py:656)
    let (code, params) = sql.sql_tuple();
    self_.env().cr().execute(&code, &params).await?;
    let rows = self_.env().cr().dictfetchall().await?;
    // `messages_to_check = {values['id']: values for values in dictfetchall()}`
    // — kept as a list to preserve the row order
    let mut messages_to_check = rows;
    if messages_to_check.len() as i64 == MAX_SEARCH_LIMIT {
        // avoid out of memory (mail_message.py:661)
        return Err(OdooError::user(
            "Too many messages to be processed.\nPlease apply additional filters to reduce the number of potential messages.",
        ));
    }
    let accessible_ids: Vec<i64> = messages_to_check
        .iter()
        .filter_map(|values| values.get("id"))
        .filter_map(Value::as_i64)
        .collect();
    let accessible = self_.browse(accessible_ids);
    if messages_to_check.is_empty() {
        return Ok(accessible);
    }

    // Author condition (READ, WRITE, CREATE (private)) (mail_message.py:670-691):
    // keep the messages the author/creator conditions do not already grant
    let uid = self_.env().uid();
    let pid_int = pid.as_i64().unwrap_or_default();
    let operation_owned = operation.to_string();
    messages_to_check.retain(|message| {
        let author_id = message.get("author_id").cloned().unwrap_or(null);
        let create_uid = message.get("create_uid").cloned().unwrap_or(null);
        let model = message.get("model").cloned().unwrap_or(null);
        let res_id = message.get("res_id").cloned().unwrap_or(null);
        let message_type = message.get("message_type").cloned().unwrap_or(null);
        match operation_owned.as_str() {
            // `if message['author_id'] != pid and message['create_uid'] != uid`
            "read" => !author_id.py_eq(&Value::Int(pid_int)) && !create_uid.py_eq(&Value::Int(uid)),
            // `if message['author_id'] != pid`
            "write" => !author_id.py_eq(&Value::Int(pid_int)),
            // `if message['model'] and message['res_id']
            //     if message['message_type'] != 'user_notification'`
            "create" => model.is_truthy() && res_id.is_truthy() && message_type.to_string() != "user_notification",
            _ => true,
        }
    });
    if messages_to_check.is_empty() {
        return Ok(accessible);
    }

    // Recipients condition, for read and write (partner_ids)
    // keep on top, useful for systray notifications (mail_message.py:696-705)
    if operation == "read" || operation == "write" {
        messages_to_check.retain(|message| {
            let notified = message.get("notified").cloned().unwrap_or(null);
            !notified.is_truthy()
        });
        if messages_to_check.is_empty() {
            return Ok(accessible);
        }
    }

    // CRUD: Access rights related to the document
    // {document_model_name: {document_id: message_ids}} (mail_message.py:707-716)
    let mut model_docid_msgids: std::collections::BTreeMap<String, std::collections::BTreeMap<i64, Vec<i64>>> =
        std::collections::BTreeMap::new();
    for message in &messages_to_check {
        let model = message.get("model").cloned().unwrap_or(null);
        let res_id = message.get("res_id").cloned().unwrap_or(null);
        let message_type = message.get("message_type").cloned().unwrap_or(null);
        if model.is_truthy() && res_id.is_truthy() && message_type.to_string() != "user_notification" {
            let mid = message.get("id").and_then(Value::as_i64).unwrap_or_default();
            let res_id = res_id.as_i64().unwrap_or_default();
            model_docid_msgids
                .entry(model.to_string())
                .or_default()
                .entry(res_id)
                .or_default()
                .push(mid);
        }
    }

    // Python: `for mid in _find_allowed_doc_ids(self.env, model_docid_msgids,
    //             operation): messages_to_check.pop(mid)` — the helper is a
    // module-level function of mail_message.py lines 66-97, ported by unit
    // mail-mdl-mail_message; the parent-condition block that follows
    // (mail_message.py:724-755) and the final difference (line 757) resume
    // at this call site once the units are merged.
    todo!("TODO(port): mail_message.py:718 uses mail_message._find_allowed_doc_ids (unit mail-mdl-mail_message)")
}

odoo_orm::method! {
    /// `_filter_accessible_from_query(self, query, operation)` (mail_message.py:584):
    /// the `query` argument travels through the dynamic call as its token
    /// (`Query::to_token`).
    pub(crate) async fn _filter_accessible_from_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let query_token: Value = p.get("query", null)?;
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let query = Query::from_token(&query_token)
            .ok_or_else(|| OdooError::internal("_filter_accessible_from_query: expected a query token"))?;
        let accessible = filter_accessible_from_query_impl(recs, &query, &operation).await?;
        Ok(Ret::Records(accessible))
    }
}

odoo_orm::method! {
    /// `_make_access_error_message(self, operation, domain)` (mail_message.py:759):
    /// Python *returns* the `AccessError` object; the registered base form
    /// raises it, so the override raises too (see the base `_make_access_error_message`).
    pub(crate) async fn _make_access_error_message(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        let domain_value: Value = p.get("domain", v!([]))?;
        p.done()?;
        let domain = Domain::new(&domain_value)?;
        if !domain.is_false() {
            // AccessError(self.env._("The requested operation cannot be
            // completed due to security restrictions. ..."), ...)
            let records = Value::from_vec(ids_value_list(recs)?.into_iter().take(6).collect::<Vec<Value>>());
            return Err(OdooError::access(format!(
                "The requested operation cannot be completed due to security restrictions. \
                 Please contact your system administrator.\n\n\
                 (Document type: {}, Operation: {})\n\n\
                 Records: {}, User: {}",
                recs.class().description(),
                operation,
                records.py_repr(),
                recs.env().uid(),
            )));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

/// `_get_with_access(self, mode="read", **kwargs)` (mail_message.py:773).
pub(crate) async fn get_with_access_impl(recs: &Records, mode: &str, kwargs: &Object) -> OdooResult<Records> {
    if recs.is_empty() {
        return Ok(recs.clone());
    }
    recs.ensure_one()?;
    // `if self.env.user._is_admin(): return self`
    let is_admin = ret_value(recs.env().user().call("_is_admin", &[], &Object::new()).await?, "res.users._is_admin")?
        .is_truthy();
    if is_admin {
        return Ok(recs.clone());
    }
    // `allowed_params = self.env[self.sudo().model or 'mail.thread']._get_allowed_access_params()`
    let model_value = recs.sudo(true).get("model").await?;
    let thread_model = match model_value.as_str() {
        Some(model) if !model.is_empty() => recs.env().try_model(model)?,
        _ => recs.env().model("mail.thread"),
    };
    let allowed_params = match thread_model.call("_get_allowed_access_params", &[], &Object::new()).await? {
        Ret::Value(value) => value
            .as_slice()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect::<Vec<String>>()
            })
            .unwrap_or_default(),
        _ => return Err(OdooError::internal("_get_allowed_access_params did not return a list")),
    };
    // sanity check on kwargs (mail_message.py:779-782)
    let invalid: Vec<&str> = kwargs.keys().map(String::as_str).filter(|key| !allowed_params.iter().any(|p| p == key)).collect();
    if !invalid.is_empty() {
        odoo::logging::Logger::new(LOGGER_NAME).warning(format!(
            "Invalid parameters to _get_with_access: {}",
            Value::from_vec(invalid.iter().map(|key| Value::from(*key))).py_repr(),
        ));
    }
    if recs.sudo(false).has_access(mode).await? {
        return Ok(recs.clone());
    }
    let model = recs.get("model").await?;
    let res_id = recs.get("res_id").await?;
    if model.is_truthy() && res_id.is_truthy() {
        let model_name = model.as_str().unwrap_or_default().to_string();
        let comodel = recs.env().model(&model_name);
        let res_id_int = res_id.as_i64().unwrap_or_default();
        // `thread_su = self.env[self.model].browse(self.res_id).sudo().exists()`
        let thread_su = comodel.browse(vec![odoo_orm::identifiers::Id::Db(res_id_int)]).sudo(true).exists().await?;
        if thread_su.is_empty() {
            return Ok(recs.browse(()));
        }
        // `for domain, access_mode in thread_su._mail_get_operation_for_mail_message_operation(mode):`
        // — the (domain, operation) pairs travel as [[legacy_domain, operation], ...]
        let ret = thread_su
            .call("_mail_get_operation_for_mail_message_operation", &[Value::from(mode)], &Object::new())
            .await?;
        let pairs = ret_value(ret, "_mail_get_operation_for_mail_message_operation")?;
        for pair in pairs.as_slice().unwrap_or_default() {
            let parts = pair.as_slice().unwrap_or_default();
            let domain = Domain::new_internal(
                parts.first().ok_or_else(|| OdooError::internal("KeyError: 0"))?,
            )?;
            let access_mode = parts
                .get(1)
                .and_then(Value::as_str)
                .ok_or_else(|| OdooError::internal("KeyError: 1"))?;
            // `if thread_su.filtered_domain(domain):`
            if !thread_su.filtered_domain(&domain).await?.is_empty() {
                // `if self.env[self.model]._get_thread_with_access(self.res_id,
                //                 mode=access_mode, **kwargs):`
                let mut call_kwargs = kwargs.clone();
                call_kwargs.insert("mode".to_string(), Value::from(access_mode));
                let has_access = ret_value(
                    comodel.call("_get_thread_with_access", &[res_id.clone()], &call_kwargs).await?,
                    "_get_thread_with_access",
                )?;
                if has_access.is_truthy() {
                    return Ok(recs.clone());
                }
                break;
            }
        }
    }
    Ok(recs.browse(()))
}

odoo_orm::method! {
    /// `_get_with_access(self, mode="read", **kwargs)` (mail_message.py:773).
    pub(crate) async fn _get_with_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mode: String = p.get("mode", "read".to_string())?;
        let (_, extra_kwargs) = p.remaining();
        let records = get_with_access_impl(recs, &mode, &extra_kwargs).await?;
        Ok(Ret::Records(records))
    }
}
