//! Port of `odoo/addons/web/models/models.py` lines 36-1300, the record read
//! and save side of the `Base` extension (unit web-base-1): `web_name_search`,
//! `web_search_read`, `web_save`, `web_save_offline`, `web_save_multi`,
//! `web_unlink`, `web_read`, `web_resequence`.

use std::collections::HashSet;

use odoo::prelude::*;

use odoo_orm::domains::value::OrderedSet;
use odoo_orm::fields::{FieldDef, FieldType};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::{ContextReplace, Records};

use super::{id_key, is_blocking_violation, unlink_blocked_error_message, PENDING_ATTACHMENTS_KEY, PENDING_ATTACHMENT_FIELDS_KEY};

//
// web_name_search (models.py:48)
//

odoo_orm::method! {
    /// `web_name_search(name, specification, domain=None, operator='ilike',
    /// limit=100)` (models.py:48): search the records whose display name
    /// matches ``name``, and read them according to ``specification``,
    /// traversing relational fields in a single call.
    pub async fn web_name_search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let specification: Object = p.get("specification", Object::new())?;
        let domain: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        let limit: i64 = p.get("limit", 100)?;
        p.done()?;
        // Python: `id_name_pairs = self.name_search(name, domain, operator, limit)`
        let id_name_pairs = recs.name_search(&name, domain.as_ref(), &operator, limit).await?;
        // Python: `records = self.browse([id for id, _ in id_name_pairs])`
        let records = recs.browse(
            id_name_pairs.iter().map(|(id, _)| Id::from_value(id)).collect::<OdooResult<Vec<_>>>()?,
        );
        // Python: `read_vals_list = records.web_read(specification)`
        let read_vals_list = web_read_dispatch(&records, specification.clone()).await?;
        if specification.contains_key("display_name") {
            let mut result = read_vals_list;
            // Python: `read_vals['__formatted_display_name'] =
            //     record.with_context(formatted_display_name=True).display_name`
            for (read_vals, record) in result.iter_mut().zip(records.iter()) {
                let display_name = record
                    .with_context(vals! {"formatted_display_name": true})
                    .get("display_name")
                    .await?;
                read_vals.insert("__formatted_display_name".to_string(), display_name);
            }
            return Ok(Ret::Value(rows_value(result)));
        }
        Ok(Ret::Value(rows_value(read_vals_list)))
    }
}

//
// web_search_read (models.py:131)
//

odoo_orm::method! {
    /// `web_search_read(domain, specification, offset=0, limit=None,
    /// order=None, count_limit=None)` (models.py:131): a search followed by a
    /// structured read, with the total length for the web client's pager.
    pub async fn web_search_read(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let specification: Object = p.get("specification", Object::new())?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<i64> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        let count_limit: Option<i64> = p.opt("count_limit")?;
        p.done()?;
        // Python: `records = self.search_fetch(domain, list(specification), offset=offset,
        //     limit=limit, order=order)`
        let spec_keys: Vec<&str> = specification.keys().map(String::as_str).collect();
        let records = recs.search_fetch(&domain, Some(&spec_keys), offset, limit, order.as_deref()).await?;
        // Python: `values_records = records.web_read(specification)`
        let values_records: Vec<Value> = web_read_dispatch(&records, specification)
            .await?
            .into_iter()
            .map(Value::Object)
            .collect();
        let result = _format_web_search_read_results_impl(recs, &domain, values_records, offset, limit, count_limit).await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `_format_web_search_read_results(domain, records, offset=0, limit=None,
    /// count_limit=None)` (models.py:167): the `{'length', 'records'}` answer
    /// of `web_search_read`, computing the length with a `search_count` only
    /// when the limit/count_limit makes it necessary.
    pub async fn _format_web_search_read_results(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        let records: Vec<Value> = p.get("records", Vec::new())?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<i64> = p.opt("limit")?;
        let count_limit: Option<i64> = p.opt("count_limit")?;
        p.done()?;
        let result = _format_web_search_read_results_impl(recs, &domain, records, offset, limit, count_limit).await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The body of `_format_web_search_read_results`, shared by the registered
/// form and `web_search_read`.
pub(crate) async fn _format_web_search_read_results_impl(
    recs: &Records,
    domain: &Value,
    records: Vec<Value>,
    offset: i64,
    limit: Option<i64>,
    count_limit: Option<i64>,
) -> OdooResult<Object> {
    if records.is_empty() {
        return Ok(vals! {"length": 0, "records": v!([])});
    }
    let current_length = records.len() as i64 + offset;
    let limit_reached = limit.is_some() && records.len() as i64 == limit.unwrap_or_default();
    let force_search_count = recs
        .env()
        .context()
        .get("force_search_count")
        .map(Value::is_truthy)
        .unwrap_or(false);
    // Python: `count_limit and count_limit <= current_length`
    let count_limit_reached = count_limit.map(|cl| cl <= current_length).unwrap_or(false);
    let length = if limit.is_some() && ((limit_reached && !count_limit_reached) || force_search_count) {
        // Python: `length = self.search_count(domain, limit=count_limit)`
        recs.search_count(domain, count_limit).await?
    } else {
        current_length
    };
    Ok(vals! {"length": length, "records": object_list_value(records)})
}

//
// web_save (models.py:193)
//

odoo_orm::method! {
    /// `web_save(vals, specification, next_id=None)` (models.py:193): write
    /// ``vals`` (or create when ``self`` is empty), then read according to
    /// ``specification``. The pending attachments carried by the context are
    /// linked to the saved record.
    pub async fn web_save(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        let specification: Object = p.get("specification", Object::new())?;
        let next_id: Value = p.get("next_id", Value::Null)?;
        p.done()?;

        // Python: `attachments = self.env['ir.attachment'].browse(
        //     ctx.get(PENDING_ATTACHMENTS_KEY, ())).exists()`
        let pending_ids: Vec<Id> = match recs.env().context().get(PENDING_ATTACHMENTS_KEY) {
            Some(ids) if ids.is_truthy() => {
                ids.as_slice()
                    .ok_or_else(|| OdooError::internal(format!("{PENDING_ATTACHMENTS_KEY} must be a list")))?
                    .iter()
                    .map(Id::from_value)
                    .collect::<OdooResult<Vec<_>>>()?
            }
            _ => Vec::new(),
        };
        let attachments = recs.env().model("ir.attachment").browse(pending_ids).exists().await?;
        // Python: `attachment_fields = ctx.get(PENDING_ATTACHMENT_FIELDS_KEY) or {}`
        let attachment_fields: Object = match recs.env().context().get(PENDING_ATTACHMENT_FIELDS_KEY) {
            Some(fields) if fields.is_truthy() => {
                fields.as_object().cloned().ok_or_else(|| {
                    OdooError::internal(format!("{PENDING_ATTACHMENT_FIELDS_KEY} must be a dict"))
                })?
            }
            _ => Object::new(),
        };
        let mut record = recs.clone();
        if !attachments.is_empty() {
            // Python: `attachments.check_access('read')` and a context without
            // the two pending-attachment keys
            attachments.check_access("read").await?;
            let mut filtered = Object::new();
            for (key, value) in recs.env().context() {
                if key != PENDING_ATTACHMENTS_KEY && key != PENDING_ATTACHMENT_FIELDS_KEY {
                    filtered.insert(key.clone(), value.clone());
                }
            }
            record = recs.with_context(ContextReplace(filtered));
        }
        // Python: `if record: record.write(vals) else: record = record.create(vals)`
        if !record.is_empty() {
            record.write(vals).await?;
        } else {
            record = record.create(vec![vals]).await?;
        }

        if !attachments.is_empty() && record.len() == 1 {
            // Python: `pending = attachments.filtered(lambda a: not a.res_id)`
            let mut pending = attachments
                .filtered(|a| {
                    Box::pin(async move { Ok(!a.get("res_id").await?.is_truthy()) })
                })
                .await?;
            // In the case that the field is related, we want to instead link
            // the attachment to that record.
            for (fname, ids) in &attachment_fields {
                let Some(field) = record.class().field(fname) else { continue };
                let Some(related) = field.related.clone() else { continue };
                let mut target = record.clone();
                let parts: Vec<&str> = related.split('.').collect();
                for name in &parts[..parts.len().saturating_sub(1)] {
                    let co_records = target.recs(name).await?;
                    target = co_records.browse(co_records.ids().iter().take(1).cloned().collect::<Vec<_>>());
                }
                let ids: HashSet<i64> = ids
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::to_i64)
                    .collect();
                let field_attachments = pending
                    .filtered(move |a| {
                        let ids = ids.clone();
                        Box::pin(async move {
                            Ok(match a.id() {
                                Ok(Id::Db(id)) => ids.contains(&id),
                                _ => false,
                            })
                        })
                    })
                    .await?;
                if !target.is_empty() && target != record && !field_attachments.is_empty() {
                    let target_id = match target.id()? {
                        Id::Db(id) => id,
                        Id::New(_) => {
                            return Err(OdooError::internal(
                                "the related target of a pending attachment has no database id",
                            ))
                        }
                    };
                    field_attachments
                        .write(vals! {"res_model": target.model_name(), "res_id": target_id})
                        .await?;
                    pending = pending.difference(&field_attachments)?;
                }
            }
            if !pending.is_empty() {
                let record_id = match record.id()? {
                    Id::Db(id) => id,
                    Id::New(_) => {
                        return Err(OdooError::internal("the record of pending attachments has no database id"))
                    }
                };
                pending
                    .write(vals! {"res_model": record.model_name(), "res_id": record_id})
                    .await?;
            }
        }
        // Python: `if next_id: record = record.browse(next_id)`
        if next_id.is_truthy() {
            record = record.browse(vec![Id::from_value(&next_id)?]);
        }
        // Python: `return record.web_read(specification)`
        let values_list = web_read_dispatch(&record, specification).await?;
        Ok(Ret::Value(rows_value(values_list)))
    }
}

//
// web_save_offline (models.py:250)
//

odoo_orm::method! {
    /// `web_save_offline(vals, onchange_fields, vals_w_readonly,
    /// onchange_spec, changed_fields, fields_to_save)` (models.py:250): replay
    /// of a `web_save` scheduled while offline — the onchanges that could not
    /// be made at that time are made first and their values are added to
    /// ``vals``, except for the fields the user changed.
    pub async fn web_save_offline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        let onchange_fields: Vec<String> = p.get("onchange_fields", Vec::new())?;
        let vals_w_readonly: Object = p.get("vals_w_readonly", Object::new())?;
        let onchange_spec: Object = p.get("onchange_spec", Object::new())?;
        let changed_fields: Vec<String> = p.get("changed_fields", Vec::new())?;
        let fields_to_save: Vec<String> = p.get("fields_to_save", Vec::new())?;
        p.done()?;

        // Python: `if onchange_fields: result = self.onchange(dict(vals_w_readonly),
        //     onchange_fields, onchange_spec)` — onchange() is implemented in the
        // second part of this Python file; without onchange fields the result is
        // empty and the merge below iterates nothing.
        let result: Object = if !onchange_fields.is_empty() {
            let ret = recs
                .call(
                    "onchange",
                    &[
                        Value::Object(vals_w_readonly.clone()),
                        Value::from_vec(
                            onchange_fields.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>(),
                        ),
                        Value::Object(onchange_spec.clone()),
                    ],
                    &Object::new(),
                )
                .await?;
            let Ret::Value(result) = ret else {
                return Err(OdooError::internal("onchange() did not return a value"));
            };
            result
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("onchange() did not return a dict"))?
        } else {
            Object::new()
        };
        // Python: `for fname, value in result.get('value', {}).items(): ...`
        let result_value = result.get("value").and_then(Value::as_object).cloned().unwrap_or_default();
        for (fname, value) in &result_value {
            // Python: `field = self._fields[fname]`
            let field = recs.class().get_field(fname)?.clone();
            let is_x2many = matches!(field.ty, FieldType::One2many | FieldType::Many2many);
            let in_vals = vals.get(fname).map(Value::is_truthy).unwrap_or(false);
            if !fields_to_save.iter().any(|name| name == fname)
                || changed_fields.iter().any(|name| name == fname)
                || (is_x2many && in_vals)
            {
                continue;
            }
            let mut value = value.clone();
            if field.ty == FieldType::Many2one && value.is_truthy() {
                // Python: `value = value['id']`
                value = value
                    .get("id")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: 'id'"))?;
            } else if is_x2many {
                // Python: `comodel = self.env[field.comodel_name]`; the many2one
                // values of the command payloads are written as ids
                let comodel_name = field
                    .comodel()
                    .ok_or_else(|| OdooError::internal(format!("field {fname:?} has no comodel")))?
                    .to_string();
                let comodel = recs.env().model(&comodel_name);
                let Some(commands) = value.as_array_mut() else {
                    return Err(OdooError::internal(format!("the value of {fname:?} is not a list of commands")));
                };
                for command in commands.iter_mut() {
                    let code = command.idx(0).and_then(Value::as_i64);
                    if code != Some(Command::Create.code()) && code != Some(Command::Update.code()) {
                        continue;
                    }
                    let Some(command_parts) = command.as_array_mut() else { continue };
                    let Some(payload) = command_parts.get_mut(2).and_then(Value::as_object_mut) else {
                        continue;
                    };
                    for (name, line_value) in payload.iter_mut() {
                        // Python: `if comodel._fields[name].type == 'many2one' and line_value`
                        let line_field = comodel.class().get_field(name)?.clone();
                        if line_field.ty == FieldType::Many2one && line_value.is_truthy() {
                            *line_value = line_value
                                .get("id")
                                .cloned()
                                .ok_or_else(|| OdooError::internal("KeyError: 'id'"))?;
                        }
                    }
                }
            }
            vals.insert(fname.clone(), value);
        }
        // Python: `return self.web_save(vals, {})`
        recs.call(
            "web_save",
            &[Value::Object(vals), Value::Object(Object::new())],
            &Object::new(),
        )
        .await
    }
}

//
// web_save_multi (models.py:297)
//

odoo_orm::method! {
    /// `web_save_multi(vals_list, specification)` (models.py:297): write one
    /// vals dict per record of ``self``, then read according to
    /// ``specification``.
    pub async fn web_save_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_values: Vec<Value> = p.get("vals_list", Vec::new())?;
        let specification: Object = p.get("specification", Object::new())?;
        p.done()?;

        let mut vals_list: Vec<Object> = Vec::with_capacity(vals_values.len());
        for vals in vals_values {
            vals_list.push(
                vals.as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("the vals of web_save_multi() must be dicts"))?,
            );
        }
        if recs.len() != vals_list.len() {
            // Python: `raise ValueError("Each record must have a corresponding vals entry.")`
            return Err(OdooError::internal(
                "Each record must have a corresponding vals entry.",
            ));
        }
        // Python: `for record, val in zip(self, vals_list): record.write(val)`
        for (record, val) in recs.iter().zip(vals_list) {
            record.write(val).await?;
        }
        // Python: `return self.web_read(specification)`
        let values_list = web_read_dispatch(recs, specification).await?;
        Ok(Ret::Value(rows_value(values_list)))
    }
}

//
// web_unlink (models.py:325)
//

odoo_orm::method! {
    /// `web_unlink()` (models.py:325): delete the records in ``self``, the way
    /// the web client's own delete flows do it. When a foreign key blocks the
    /// deletion, pinpoint the blocked records by retrying one by one (each
    /// attempt rolled back), and raise the `UnlinkBlockedError` enriched with
    /// that information.
    pub async fn web_unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let cr = recs.env().cr().clone();
        // Python: `with self.env.cr.savepoint(): return self.unlink()`
        let first_attempt = cr
            .in_savepoint(|_cr| Box::pin(async move { recs.unlink().await }))
            .await;
        let err = match first_attempt {
            Ok(()) => return Ok(Ret::None),
            Err(err) => err,
        };
        if !is_blocking_violation(&err) {
            return Err(err);
        }
        // Python: `blocking_model = next((rclass._name for rclass in
        //     self.env.registry.values() if rclass._table == e.diag.table_name), None)`
        let table_name = match &err {
            OdooError::Sql(sql_error) => sql_error.table_name.clone(),
            _ => None,
        };
        let Some(table_name) = table_name else {
            return Err(err);
        };
        let Some(blocking_model) = recs
            .env()
            .registry()
            .models
            .values()
            .find(|class| class.table() == table_name)
            .map(|class| class.name.clone())
        else {
            // Python: `if not blocking_model: raise`
            return Err(err);
        };
        // Pinpoint exactly which records are the problem: one savepoint per
        // record, rolled back after every attempt (Python: `finally:
        // sp.rollback()`).
        let mut blocked_ids: Vec<Value> = Vec::new();
        {
            let mut sp = cr.savepoint(true).await?;
            let mut propagated: Option<OdooError> = None;
            for record in recs.iter() {
                match record.unlink().await {
                    Err(e) if is_blocking_violation(&e) => {
                        blocked_ids.push(record.id().map(|id| id.to_value()).unwrap_or(Value::Bool(false)));
                    }
                    Err(e) => propagated = Some(e),
                    Ok(()) => {}
                }
                sp.rollback().await?;
                if let Some(e) = propagated {
                    // a non-FK error: leave the savepoint rolled back and re-raise
                    sp.close(true).await?;
                    return Err(e);
                }
            }
            sp.release().await?;
        }
        if blocked_ids.is_empty() {
            // Python: `if not blocked_ids: raise`
            return Err(err);
        }
        // Python: `blocking_model_name = self.env['ir.model']._get(blocking_model).name or blocking_model`
        let get_ret = recs
            .model("ir.model")
            .call("_get", &[Value::from(blocking_model.as_str())], &Object::new())
            .await?;
        let Ret::Records(blocking) = get_ret else {
            return Err(OdooError::internal("ir.model._get() did not return a recordset"));
        };
        let name = blocking.get("name").await?;
        let blocking_model_name = if name.is_truthy() { name.to_string() } else { blocking_model };
        // Python: `error = UnlinkBlockedError(self.env._(...)); error.context = {...}`
        let error = OdooError::validation(unlink_blocked_error_message(&blocking_model_name));
        let context = vals! {
            "archivable": recs.class().active_name().map(|name| !name.is_empty()).unwrap_or(false),
            "model_name": blocking_model_name,
            "res_model": recs.model_name(),
            "res_ids": Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
            "blocked_ids": Value::from_vec(blocked_ids),
        };
        let _ = (error, context);
        todo!(
            "TODO(port): models.py:367 UnlinkBlockedError carries a .context dict read by the web client's dialog; OdooError cannot carry it (exceptions.rs contract gap)"
        )
    }
}

//
// web_read (models.py:378)
//

odoo_orm::method! {
    /// `web_read(specification)` (models.py:378): read the requested fields
    /// for the records in ``self``, traversing relational fields to fetch
    /// nested values in a single call.
    pub async fn web_read(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let specification: Object = p.get("specification", Object::new())?;
        p.done()?;
        let values_list = web_read_records(recs, specification).await?;
        Ok(Ret::Value(rows_value(values_list)))
    }
}

/// `records.web_read(specification)` as the Python code calls it (a dispatch
/// through the method chain, so that overrides compose): the rows of the
/// `web_read` answer as objects.
pub(crate) async fn web_read_dispatch(recs: &Records, specification: Object) -> OdooResult<Vec<Object>> {
    let ret = recs.call("web_read", &[Value::Object(specification)], &Object::new()).await?;
    let Ret::Value(value) = ret else {
        return Err(OdooError::internal("web_read() did not return a value"));
    };
    let rows = value
        .as_array()
        .ok_or_else(|| OdooError::internal("web_read() did not return a list of dicts"))?;
    rows.iter()
        .map(|row| {
            row.as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("web_read() returned a non-dict row"))
        })
        .collect()
}

/// The body of `web_read` (models.py:430-601), called in place by the unit
/// (and by `web_save`, `web_resequence`, ... through [`web_read_dispatch`]).
pub(crate) async fn web_read_records(recs: &Records, specification: Object) -> OdooResult<Vec<Object>> {
    // Python: `fields_to_read = list(specification) or ['id']`
    //         `if fields_to_read == ['id']: ... build the dicts from the ids`
    let only_ids = specification.is_empty() || (specification.len() == 1 && specification.contains_key("id"));
    let mut values_list: Vec<Object> = if only_ids {
        recs.ids().iter().map(|id_| vals! {"id": id_.to_value()}).collect()
    } else {
        let fields_to_read: Vec<&str> = specification.keys().map(String::as_str).collect();
        // Python: `values_list = self.read(fields_to_read, load='web')`
        recs.read(Some(&fields_to_read), "web").await?
    };
    if values_list.is_empty() {
        return Ok(values_list);
    }

    for (field_name, field_spec_value) in &specification {
        let Some(field_spec) = field_spec_value.as_object() else {
            return Err(OdooError::internal(format!(
                "the specification of {field_name:?} must be a dict"
            )));
        };
        let Some(field) = recs.class().field(field_name).cloned() else {
            // Python: `field = self._fields.get(field_name); if field is None: continue`
            continue;
        };

        if field.ty == FieldType::Many2one {
            web_read_many2one(recs, &mut values_list, field_name, field_spec, &field).await?;
        } else if matches!(field.ty, FieldType::One2many | FieldType::Many2many) {
            web_read_x2many(recs, &mut values_list, field_name, field_spec, &field).await?;
        } else if matches!(field.ty, FieldType::Reference | FieldType::Many2oneReference) {
            web_read_reference(recs, &mut values_list, field_name, field_spec, &field).await?;
        } else if field.ty == FieldType::Properties {
            web_read_properties(recs, &mut values_list, field_name, field_spec).await?;
        }
    }

    Ok(values_list)
}

/// The many2one branch of `web_read` (models.py:453-480).
async fn web_read_many2one(
    recs: &Records,
    values_list: &mut [Object],
    field_name: &str,
    field_spec: &Object,
    field: &FieldDef,
) -> OdooResult<()> {
    let _ = field;
    if field_spec.get("fields").is_none() {
        // Python: `if isinstance(values[field_name], NewId): values[field_name] =
        //     values[field_name].origin`
        for values in values_list.iter_mut() {
            let new_origin = values
                .get(field_name)
                .and_then(odoo_orm::identifiers::NewId::from_value)
                .and_then(|new_id| new_id.origin());
            if let Some(origin) = new_origin {
                values.insert(field_name.to_string(), Value::Int(origin));
            }
        }
        return Ok(());
    }

    // Python: `co_records = self[field_name]`
    let mut co_records = recs.recs(field_name).await?;
    if let Some(context) = field_spec.get("context") {
        let context = context
            .as_object()
            .ok_or_else(|| OdooError::internal(format!("the context of {field_name:?} must be a dict")))?;
        co_records = co_records.with_context(context.clone());
    }

    // Python: `extra_fields = dict(field_spec['fields']); extra_fields.pop('display_name', None)`
    let spec_fields = field_spec
        .get("fields")
        .and_then(Value::as_object)
        .ok_or_else(|| OdooError::internal(format!("the fields of {field_name:?} must be a dict")))?
        .clone();
    let mut extra_fields = spec_fields.clone();
    extra_fields.shift_remove("display_name");

    // Python: `many2one_data = {vals['id']: cleanup(vals) for vals in co_records.web_read(extra_fields)}`
    // (the key is the id *before* the cleanup, like the Python dict
    // comprehension keys the raw id value)
    let mut many2one_data = Object::new();
    for mut vals in web_read_dispatch(&co_records, extra_fields).await? {
        let key = vals
            .get("id")
            .map(id_key)
            .ok_or_else(|| OdooError::internal("KeyError: 'id'"))?;
        cleanup_vals_id(&mut vals);
        many2one_data.insert(key, Value::Object(vals));
    }

    if spec_fields.contains_key("display_name") {
        // Python: `for rec in co_records.sudo(): many2one_data[rec.id]['display_name'] = rec.display_name`
        for rec in co_records.sudo(true).iter() {
            let key = id_key(&rec.id()?.to_value());
            let display_name = rec.get("display_name").await?;
            let vals = many2one_data
                .get_mut(&key)
                .and_then(Value::as_object_mut)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {key}")))?;
            vals.insert("display_name".to_string(), display_name);
        }
    }

    for values in values_list.iter_mut() {
        let value = values
            .get(field_name)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?}")))?
            .clone();
        if value == Value::Bool(false) {
            // Python: `if values[field_name] is False: continue`
            continue;
        }
        // Python: `vals = many2one_data[values[field_name]]`
        let vals = many2one_data
            .get(&id_key(&value))
            .and_then(Value::as_object)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {}", id_key(&value))))?;
        // Python: `values[field_name] = vals['id'] and vals`
        let has_id = vals.get("id").map(Value::is_truthy).unwrap_or(false);
        values.insert(
            field_name.to_string(),
            if has_id { Value::Object(vals.clone()) } else { Value::Bool(false) },
        );
    }
    Ok(())
}

/// The one2many / many2many branch of `web_read` (models.py:482-520).
async fn web_read_x2many(
    recs: &Records,
    values_list: &mut [Object],
    field_name: &str,
    field_spec: &Object,
    field: &FieldDef,
) -> OdooResult<()> {
    let _ = field;
    if field_spec.is_empty() {
        // Python: `if not field_spec: continue`
        return Ok(());
    }

    // Python: `co_records = self[field_name]`
    let mut co_records = recs.recs(field_name).await?;

    if let Some(order) = field_spec.get("order").filter(|order| order.is_truthy()) {
        let order = order
            .as_str()
            .ok_or_else(|| OdooError::internal(format!("the order of {field_name:?} must be a string")))?;
        // Python: `co_records.with_context(active_test=False).search(
        //     [('id', 'in', co_records.ids)], order=field_spec['order'],
        // ).with_context(co_records.env.context)` — the searched recordset is
        // put back in the environment the field was read with
        let env_before = co_records.env().clone();
        let ids = Value::from_vec(co_records.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let domain = v!([v!(["id", "in", ids])]);
        let searched = co_records
            .with_context(vals! {"active_test": false})
            .search(&domain, 0, None, Some(order))
            .await?;
        co_records = searched.with_env(env_before);
        // Python: `order_key = {co_record.id: index for index, co_record in enumerate(co_records)}`
        let mut order_key = Object::new();
        for (index, co_record) in co_records.iter().enumerate() {
            order_key.insert(id_key(&co_record.id()?.to_value()), Value::Int(index as i64));
        }
        for values in values_list.iter_mut() {
            let ids: Vec<Value> = values
                .get(field_name)
                .and_then(Value::as_array)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?}")))?
                .clone();
            // Python: filter out the inaccessible corecords ("cache pollution"),
            // then sort by the searched order (a stable sort)
            let mut kept: Vec<(Value, i64)> = ids
                .into_iter()
                .filter_map(|id_| {
                    order_key
                        .get(&id_key(&id_))
                        .and_then(Value::as_i64)
                        .map(|index| (id_, index))
                })
                .collect();
            kept.sort_by_key(|(_, index)| *index);
            values.insert(
                field_name.to_string(),
                Value::from_vec(kept.into_iter().map(|(id_, _)| id_)),
            );
        }
    }

    if let Some(context) = field_spec.get("context") {
        let context = context
            .as_object()
            .ok_or_else(|| OdooError::internal(format!("the context of {field_name:?} must be a dict")))?;
        co_records = co_records.with_context(context.clone());
    }

    let Some(spec_fields) = field_spec.get("fields").and_then(Value::as_object) else {
        return Ok(());
    };

    if let Some(limit) = field_spec.get("limit").filter(|limit| !limit.is_null()) {
        // Python: `ids_to_read = OrderedSet(id_ for values in values_list
        //     for id_ in values[field_name][:limit])`
        let limit = limit.to_i64().ok_or_else(|| {
            OdooError::internal(format!("the limit of {field_name:?} must be an int"))
        })?;
        let mut ids_to_read = OrderedSet::new(Vec::<Value>::new());
        for values in values_list.iter() {
            let ids = values
                .get(field_name)
                .and_then(Value::as_array)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?}")))?;
            for id_ in ids.iter().take(usize::try_from(limit).unwrap_or(usize::MAX)) {
                ids_to_read.add(id_.clone());
            }
        }
        let ids: Vec<Id> = ids_to_read
            .iter()
            .map(Id::from_value)
            .collect::<OdooResult<Vec<_>>>()?;
        co_records = co_records.browse(ids);
    }

    // Python: `x2many_data = {vals['id']: vals for vals in co_records.web_read(field_spec['fields'])}`
    let mut x2many_data = Object::new();
    for vals in web_read_dispatch(&co_records, spec_fields.clone()).await? {
        let key = vals
            .get("id")
            .map(id_key)
            .ok_or_else(|| OdooError::internal("KeyError: 'id'"))?;
        x2many_data.insert(key, Value::Object(vals));
    }

    for values in values_list.iter_mut() {
        let ids = values
            .get(field_name)
            .and_then(Value::as_array)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?}")))?
            .clone();
        // Python: `values[field_name] = [x2many_data.get(id_) or {'id': id_} for id_ in values[field_name]]`
        let rows = ids
            .into_iter()
            .map(|id_| {
                x2many_data
                    .get(&id_key(&id_))
                    .cloned()
                    .unwrap_or_else(|| Value::Object(vals! {"id": id_}))
            })
            .collect::<Vec<_>>();
        values.insert(field_name.to_string(), Value::from_vec(rows));
    }
    Ok(())
}

/// The reference / many2one_reference branch of `web_read` (models.py:522-575).
async fn web_read_reference(
    recs: &Records,
    values_list: &mut [Object],
    field_name: &str,
    field_spec: &Object,
    field: &FieldDef,
) -> OdooResult<()> {
    if field_spec.is_empty() {
        // Python: `if not field_spec: continue`
        return Ok(());
    }

    // Python: `values_by_id = {vals['id']: vals for vals in values_list}` — the
    // port keys the map by the position of the dict, the mutation is done in
    // place like in Python
    let mut values_by_id = Object::new();
    for (index, values) in values_list.iter().enumerate() {
        let id = values
            .get("id")
            .ok_or_else(|| OdooError::internal("KeyError: 'id'"))?;
        values_by_id.insert(id_key(id), Value::Int(index as i64));
    }

    for record in recs.iter() {
        let value = record.get(field_name).await?;
        if !value.is_truthy() {
            // Python: `if not record[field_name]: continue`
            continue;
        }
        let record_id = record.id()?.to_value();
        let values_index = values_by_id
            .get(&id_key(&record_id))
            .and_then(Value::as_i64)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {}", id_key(&record_id))))?
            as usize;

        let co_record = if field.ty == FieldType::Reference {
            // Python: `co_record = record[field_name]` — a recordset; the port's
            // reference cache value is the "model,id" string
            let Some((res_model, res_id)) = odoo_orm::fields_reference::reference_parse(&value) else {
                return Err(OdooError::internal(format!(
                    "Wrong reference value for {field_name:?}: {}",
                    value.py_repr()
                )));
            };
            recs.env().model(&res_model).browse(vec![Id::Db(res_id)])
        } else {
            // Python: `if not record[field.model_field]: record_values[field_name] = False; continue`
            let model_field = odoo_orm::fields_reference::many2one_reference_model_field(field)?;
            let model_value = record.get(model_field).await?;
            if !model_value.is_truthy() {
                values_list[values_index].insert(field_name.to_string(), Value::Bool(false));
                continue;
            }
            let model = model_value
                .as_str()
                .ok_or_else(|| OdooError::internal(format!("KeyError: {model_field:?}")))?
                .to_string();
            let id = value
                .to_i64()
                .ok_or_else(|| OdooError::internal(format!("the value of {field_name:?} must be an int")))?;
            recs.env().model(&model).browse(vec![Id::Db(id)])
        };

        let co_record = match field_spec.get("context") {
            Some(context) => {
                let context = context
                    .as_object()
                    .ok_or_else(|| OdooError::internal(format!("the context of {field_name:?} must be a dict")))?;
                co_record.with_context(context.clone())
            }
            None => co_record,
        };

        let co_record_exists;
        let mut reference_read: Option<Vec<Object>> = None;
        if let Some(spec_fields) = field_spec.get("fields") {
            let spec_fields = spec_fields
                .as_object()
                .ok_or_else(|| OdooError::internal(format!("the fields of {field_name:?} must be a dict")))?;
            // Python: `try: reference_read = co_record.web_read(field_spec['fields'])
            //     except AccessError: reference_read = [{'id': ..., 'display_name': ...}]`
            let read = match web_read_dispatch(&co_record, spec_fields.clone()).await {
                Ok(read) => read,
                Err(OdooError::AccessError(_)) => vec![vals! {
                    "id": co_record.id()?.to_value(),
                    "display_name": "You don't have access to this record",
                }],
                Err(err) => return Err(err),
            };
            // Python: `if any(fname != 'id' for fname in field_spec['fields']):
            //     co_record_exists = bool(reference_read)` else the record must exist
            if spec_fields.keys().any(|fname| fname != "id") {
                co_record_exists = !read.is_empty();
            } else {
                co_record_exists = !co_record.exists().await?.is_empty();
            }
            reference_read = Some(read);
        } else {
            // If there are no fields to read, reading ids does not tell whether
            // the records exist, so it is checked here.
            co_record_exists = !co_record.exists().await?.is_empty();
        }

        if !co_record_exists {
            // Python: `record_values[field_name] = False` (+ the model field of a
            // many2one_reference)
            values_list[values_index].insert(field_name.to_string(), Value::Bool(false));
            if field.ty == FieldType::Many2oneReference {
                let model_field = odoo_orm::fields_reference::many2one_reference_model_field(field)?;
                values_list[values_index].insert(model_field.to_string(), Value::Bool(false));
            }
            continue;
        }

        if let Some(read) = reference_read {
            // Python: `record_values[field_name] = reference_read[0]`
            let Some(first) = read.into_iter().next() else {
                return Err(OdooError::internal("web_read() returned no row"));
            };
            values_list[values_index].insert(field_name.to_string(), Value::Object(first));
            if field.ty == FieldType::Reference {
                // Python: `record_values[field_name]['id'] = {'id': co_record.id, 'model': co_record._name}`
                let id_value = Value::Object(vals! {
                    "id": co_record.id()?.to_value(),
                    "model": co_record.model_name(),
                });
                let record_values = &mut values_list[values_index];
                let row = record_values
                    .get_mut(field_name)
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| OdooError::internal(format!("{field_name:?} is not a dict")))?;
                row.insert("id".to_string(), id_value);
            }
        }
    }
    Ok(())
}

/// The properties branch of `web_read` (models.py:577-599).
async fn web_read_properties(
    recs: &Records,
    values_list: &mut [Object],
    field_name: &str,
    field_spec: &Object,
) -> OdooResult<()> {
    let Some(spec_fields) = field_spec.get("fields").and_then(Value::as_object) else {
        // Python: `if not field_spec or 'fields' not in field_spec: continue`
        return Ok(());
    };
    // Python: `self.env[...].with_context(field_spec.get('context'))` — a None
    // context is a TypeError in Python's with_context
    let field_context: Option<Object> = match field_spec.get("context") {
        Some(context) => Some(
            context
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("with_context() takes either a single dictionary or keyword arguments"))?,
        ),
        None => {
            return Err(OdooError::internal(
                "with_context() takes either a single dictionary or keyword arguments",
            ))
        }
    };

    for values in values_list.iter_mut() {
        // Python: `old_values = values[field_name]`
        let old_values = values
            .get(field_name)
            .and_then(Value::as_array)
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?}")))?;
        let mut next_values: Vec<Value> = Vec::new();
        for (property_name, spec) in spec_fields {
            // Python: `property_ = next((p for p in old_values if p.get('name') == property_name), None)`
            let Some(mut property_) = old_values
                .iter()
                .find(|p| p.get("name").and_then(Value::as_str) == Some(property_name.as_str()))
                .cloned()
            else {
                continue;
            };
            let property_object = property_
                .as_object_mut()
                .ok_or_else(|| OdooError::internal("a property value must be a dict"))?;
            let property_type = property_object
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_string);
            let comodel = property_object
                .get("comodel")
                .and_then(Value::as_str)
                .map(str::to_string);
            let property_value = property_object.get("value").cloned().unwrap_or(Value::Bool(false));
            if property_type.as_deref() == Some("many2one") && comodel.is_some() && property_value.is_truthy() {
                // Python: `record = self.env[property_['comodel']].with_context(
                //     field_spec.get('context')).browse(property_['value'][0])`
                let id = property_value
                    .idx(0)
                    .and_then(Value::to_i64)
                    .ok_or_else(|| OdooError::internal("the value of a many2one property must be a pair"))?;
                let mut record = recs.env().model(comodel.as_deref().unwrap_or_default());
                if let Some(context) = &field_context {
                    record = record.with_context(context.clone());
                }
                let record = record.browse(vec![Id::Db(id)]);
                // Python: `property_['value'] = record.web_read(spec['fields']) if 'fields' in spec
                //     else property_['value']`
                if let Some(spec_fields) = spec.get("fields") {
                    let spec_fields = spec_fields
                        .as_object()
                        .ok_or_else(|| OdooError::internal("the fields of a property spec must be a dict"))?;
                    let read = web_read_dispatch(&record, spec_fields.clone()).await?;
                    property_object.insert("value".to_string(), rows_value(read));
                }
            }
            if property_type.as_deref() == Some("many2many") && comodel.is_some() && property_value.is_truthy() {
                // Python: `records = self.env[property_['comodel']].with_context(
                //     field_spec.get('context')).browse([r[0] for r in property_['value']])`
                let ids = property_value
                    .as_array()
                    .ok_or_else(|| OdooError::internal("the value of a many2many property must be a list"))?
                    .iter()
                    .filter_map(|pair| pair.idx(0).and_then(Value::to_i64))
                    .collect::<Vec<_>>();
                let mut records = recs.env().model(comodel.as_deref().unwrap_or_default());
                if let Some(context) = &field_context {
                    records = records.with_context(context.clone());
                }
                let records = records.browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>());
                if let Some(spec_fields) = spec.get("fields") {
                    let spec_fields = spec_fields
                        .as_object()
                        .ok_or_else(|| OdooError::internal("the fields of a property spec must be a dict"))?;
                    let read = web_read_dispatch(&records, spec_fields.clone()).await?;
                    property_object.insert("value".to_string(), rows_value(read));
                }
            }
            next_values.push(property_);
        }
        values.insert(field_name.to_string(), Value::from_vec(next_values));
    }
    Ok(())
}

/// `cleanup(vals)` (models.py:442): fixup vals['id'] of a new record
/// (`vals['id'] = vals['id'].origin or False`).
fn cleanup_vals_id(vals: &mut Object) {
    let new_id = vals.get("id").and_then(odoo_orm::identifiers::NewId::from_value);
    match new_id.map(|new_id| new_id.origin()) {
        Some(Some(origin)) => {
            vals.insert("id".to_string(), Value::Int(origin));
        }
        Some(None) => {
            // a new id without origin: `None or False`
            vals.insert("id".to_string(), Value::Bool(false));
        }
        None => {}
    }
}

//
// web_resequence (models.py:603)
//

odoo_orm::method! {
    /// `web_resequence(specification, field_name='sequence', offset=0)`
    /// (models.py:603): re-sequence the records in ``self`` (starting at
    /// ``offset``, incremented by one per record), then read them according to
    /// ``specification``.
    pub async fn web_resequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let specification: Object = p.get("specification", Object::new())?;
        let field_name: String = p.get("field_name", "sequence".to_string())?;
        let offset: i64 = p.get("offset", 0)?;
        p.done()?;

        if recs.class().field(&field_name).is_none() {
            // Python: `if field_name not in self._fields: return []`
            return Ok(Ret::Value(v!([])));
        }
        // Python: `for i, record in enumerate(self, start=offset): record.write({field_name: i})`
        for (i, record) in recs.iter().enumerate() {
            let mut write_vals = Object::new();
            write_vals.insert(field_name.clone(), Value::Int(offset + i as i64));
            record.write(write_vals).await?;
        }
        // Python: `return self.web_read(specification)`
        let values_list = web_read_dispatch(recs, specification).await?;
        Ok(Ret::Value(rows_value(values_list)))
    }
}

/// `[{...}, ...]` from a list of dicts — the row shape of the `web_*` answers.
pub(crate) fn rows_value(rows: Vec<Object>) -> Value {
    Value::from_vec(rows.into_iter().map(Value::Object).collect::<Vec<_>>())
}

/// `[{...}, ...]` from a list of values already in the row shape.
pub(crate) fn object_list_value(rows: Vec<Value>) -> Value {
    Value::from_vec(rows)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use odoo_orm::addon::ModelDef;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::{Id, NewId};
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    use super::*;

    /// Set the field up on its model, like the registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with a `test.model` carrying this unit's methods (most-derived
    /// last, like the registry composition: the base chains first, then the
    /// extension's overrides), plus an `ir.attachment` stub for `web_save`.
    fn fixture() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("web_base_1_test", Vec::new());
        let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), defined("test.model", FieldDef::char("name")));
        class.fields.insert(
            "sequence".into(),
            defined("test.model", FieldDef::integer("sequence")),
        );
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in super::super::Base.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("test.model", Arc::new(class.clone()));
        // a bare ir.attachment model (never touched on the non-DB paths), with
        // the base chains the field machinery dispatches to
        let mut attachment = ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"));
        attachment.fields.insert("id".into(), FieldDef::id());
        attachment.fields.insert("res_id".into(), defined("ir.attachment", FieldDef::integer("res_id")));
        let mut attachment_chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            attachment_chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in attachment_chains {
            attachment.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("ir.attachment", Arc::new(attachment));
        (Environment::detached(Arc::new(registry)), Arc::new(class))
    }

    fn rows(ret: Ret) -> Vec<Object> {
        let Ret::Value(value) = ret else { panic!("expected a value") };
        value
            .as_array()
            .expect("a list")
            .iter()
            .map(|row| row.as_object().cloned().expect("a dict"))
            .collect()
    }

    /// `web_read({'id': {}})` and `web_read({})` take the id-only shortcut and
    /// build the answer from `self._ids` without touching the comodels.
    #[tokio::test]
    async fn test_web_read_id_only_spec() {
        let (env, class) = fixture();
        let recs = Records::new(env.clone(), class.clone(), vec![Id::Db(1), Id::Db(2)]);

        let ret = recs.call("web_read", &[v!({"id": v!({})})], &Object::new()).await.unwrap();
        let result = rows(ret);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].get("id").and_then(Value::as_i64), Some(1));
        assert_eq!(result[1].get("id").and_then(Value::as_i64), Some(2));

        // an empty specification reads `['id']` too (Python: `list(spec) or ['id']`)
        let ret = recs.call("web_read", &[v!({})], &Object::new()).await.unwrap();
        let result = rows(ret);
        assert_eq!(result.len(), 2);
        assert_eq!(result[1].get("id").and_then(Value::as_i64), Some(2));

        // an empty recordset reads to an empty list
        let empty = Records::new(env, class, ());
        let ret = empty.call("web_read", &[v!({"id": v!({})})], &Object::new()).await.unwrap();
        assert!(rows(ret).is_empty());
    }

    /// `web_read` on a recordset with a new id keeps the new id in the
    /// id-only answer (the Python cleanup only applies to the co-record rows).
    #[tokio::test]
    async fn test_web_read_new_ids() {
        let (env, class) = fixture();
        let new_id = NewId::with_origin(5);
        let recs = Records::new(env, class, vec![Id::New(new_id)]);
        let ret = recs.call("web_read", &[v!({"id": v!({})})], &Object::new()).await.unwrap();
        let result = rows(ret);
        assert_eq!(result.len(), 1);
        assert!(odoo_orm::identifiers::NewId::from_value(result[0].get("id").unwrap()).is_some());
    }

    /// `cleanup(vals)` (models.py:442): the id of a new record becomes its
    /// origin, or `False` when it has none.
    #[test]
    fn test_cleanup_vals_id() {
        let mut vals = vals! {"id": NewId::with_origin(5).to_value()};
        cleanup_vals_id(&mut vals);
        assert_eq!(vals.get("id").and_then(Value::as_i64), Some(5));

        let mut vals = vals! {"id": NewId::with_ref("line1").to_value()};
        cleanup_vals_id(&mut vals);
        assert_eq!(vals.get("id"), Some(&Value::Bool(false)));
    }

    /// `id_key`: the canonical keys of the id values, mirroring Python's dict
    /// keying (`NewId(5) == NewId(5)`, but `NewId(5) != 5`).
    #[test]
    fn test_id_key() {
        assert_eq!(id_key(&Value::Int(5)), id_key(&Value::Int(5)));
        assert_ne!(id_key(&Value::Int(5)), id_key(&Value::Bool(false)));
        let a = NewId::with_origin(5).to_value();
        let b = NewId::with_origin(5).to_value();
        assert_eq!(id_key(&a), id_key(&b), "two NewIds with the same origin are equal");
        let c = NewId::with_ref("x").to_value();
        assert_ne!(id_key(&a), id_key(&c));
        // a bare new id is its own identity (Python: object identity)
        let d = NewId::new().to_value();
        let e = NewId::new().to_value();
        assert_ne!(id_key(&d), id_key(&e));
    }

    /// `web_save_multi` refuses a recordset and a vals list of different
    /// lengths before writing anything.
    #[tokio::test]
    async fn test_web_save_multi_length_error() {
        let (env, class) = fixture();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let err = recs
            .call(
                "web_save_multi",
                &[v!([v!({"name": "a"}), v!({"name": "b"})]), v!({})],
                &Object::new(),
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("Each record must have a corresponding vals entry."),
            "{err}"
        );
    }

    /// `_format_web_search_read_results` (models.py:167): the length is
    /// `len(records) + offset` unless a limit/search_count is needed.
    #[tokio::test]
    async fn test_format_web_search_read_results() {
        let (env, class) = fixture();
        let recs = Records::new(env, class, ());

        // no records at all
        let ret = recs
            .call("_format_web_search_read_results", &[v!([]), v!([])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("length").and_then(Value::as_i64), Some(0));
        assert_eq!(value.get("records").and_then(Value::as_array).map(Vec::len), Some(0));

        // records with an offset: the length is len(records) + offset (no limit)
        let ret = recs
            .call(
                "_format_web_search_read_results",
                &[v!([]), v!([v!({"id": 7}), v!({"id": 8})]), v!(2)],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("length").and_then(Value::as_i64), Some(4));

        // a limit not reached still gives the current length
        let ret = recs
            .call(
                "_format_web_search_read_results",
                &[v!([]), v!([v!({"id": 7})]), v!(0), v!(10)],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("length").and_then(Value::as_i64), Some(1));
    }

    /// `web_resequence` on a field the model does not have answers `[]`
    /// before writing anything.
    #[tokio::test]
    async fn test_web_resequence_missing_field() {
        let (env, class) = fixture();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let ret = recs
            .call(
                "web_resequence",
                &[v!({"id": v!({})}), v!("nope"), v!(3)],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.as_array().map(Vec::len), Some(0));
    }

    /// `is_blocking_violation`: the two foreign-key error classes of
    /// `web_unlink` (`psycopg2.errors.RestrictViolation` is SQLSTATE 23001).
    #[test]
    fn test_is_blocking_violation() {
        let fk = OdooError::Sql(odoo::exceptions::SqlError {
            message: "fk".into(),
            code: "23503".into(),
            kind: odoo::exceptions::SqlErrorKind::ForeignKeyViolation,
            constraint_name: None,
            table_name: None,
            column_name: None,
            detail: None,
            hint: None,
        });
        let restrict = OdooError::Sql(odoo::exceptions::SqlError {
            message: "restrict".into(),
            code: "23001".into(),
            kind: odoo::exceptions::SqlErrorKind::Other,
            constraint_name: None,
            table_name: None,
            column_name: None,
            detail: None,
            hint: None,
        });
        let user = OdooError::user("nope");
        assert!(is_blocking_violation(&fk));
        assert!(is_blocking_violation(&restrict));
        assert!(!is_blocking_violation(&user));
    }

    /// The message of `UnlinkBlockedError` (models.py:363-365).
    #[test]
    fn test_unlink_blocked_error_message() {
        assert_eq!(
            unlink_blocked_error_message("Partner Category"),
            "The operation cannot be completed: this record is used by Partner Category"
        );
    }

    /// The predicates of the pending-attachment filter of `web_save`. The
    /// `not a.res_id` predicate runs on new records (the value is written to
    /// and read from the cache only); the `a.id in ids` predicate reads no
    /// field at all.
    #[tokio::test]
    async fn test_web_save_pending_attachment_filter() {
        let (env, class) = fixture();
        let recs = Records::new(env, class, ());

        // `not a.res_id`
        let new1 = Id::New(NewId::with_origin(1));
        let new2 = Id::New(NewId::with_ref("pending2"));
        let attachments = recs.env().model("ir.attachment").browse(vec![new1.clone(), new2.clone()]);
        attachments.browse(vec![new1.clone()]).set("res_id", 7).await.unwrap();
        attachments.browse(vec![new2.clone()]).set("res_id", 0).await.unwrap();
        let kept = attachments
            .filtered(|a| Box::pin(async move { Ok(!a.get("res_id").await?.is_truthy()) }))
            .await
            .unwrap();
        assert_eq!(kept.ids(), &[new2], "the linked attachment is filtered out");

        // `a.id in ids` — the ids of real records, no field read
        let pending_ids = recs.env().model("ir.attachment").browse(vec![Id::Db(1), Id::Db(2)]);
        let ids: HashSet<i64> = [2i64].into_iter().collect();
        let kept = pending_ids
            .filtered(move |a| {
                let ids = ids.clone();
                Box::pin(async move {
                    Ok(match a.id() {
                        Ok(Id::Db(id)) => ids.contains(&id),
                        _ => false,
                    })
                })
            })
            .await
            .unwrap();
        assert_eq!(kept.ids(), &[Id::Db(2)]);
    }
}
