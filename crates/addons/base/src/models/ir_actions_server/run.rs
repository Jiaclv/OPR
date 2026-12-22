//! Port of `odoo/addons/base/models/ir_actions.py` -- the `IrActionsServer`
//! execution machinery (the `def`s at lines 982-1277 and 1133-1380 of the
//! Python file, unit base-ir-actions-server): `run`, `_run`, the
//! `_run_action_*` runners, `_get_eval_context` and `_eval_value`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::model_class::MethodChain;
use odoo_orm::prelude::*;

use super::call_value;
use super::relations::sort_object_keys;
use super::{_logger, id_key};

/// The ids of a `Value` list (`Value::Array` of ids).
fn ids_from_values(values: &[Value]) -> OdooResult<Vec<Id>> {
    values.iter().map(Id::from_value).collect()
}

/// `[Command.link(id)]`, as the command triple the relational fields accept
/// over the wire.
fn link_command(id: &Id) -> Value {
    Value::Array(vec![Value::Array(vec![Value::Int(Command::Link.code()), id.to_value(), Value::Int(0)])])
}

/// `_get_runner()`: the runner method of the action's state and whether it is
/// a `_multi` runner (ir_actions.py:982). Python returns the *method object*;
/// the port returns the method chain to run (a `Value` cannot carry a
/// function, so this is a private typed helper, not a registered method).
pub(super) async fn get_runner(recs: &Records) -> OdooResult<(Option<Arc<MethodChain>>, bool)> {
    let state = recs.get("state").await?.to_string();
    let class = recs.env().registry().get_model(recs.model_name())?;
    let multi_name = format!("_run_action_{state}_multi");
    if let Some(chain) = class.method_chain(&multi_name) {
        return Ok((Some(Arc::clone(chain)), true));
    }
    let single_name = format!("_run_action_{state}");
    if let Some(chain) = class.method_chain(&single_name) {
        return Ok((Some(Arc::clone(chain)), false));
    }
    Ok((None, false))
}

method! {
    /// `run()`: runs the server action. For each server action, the
    /// `_run_action_{TYPE}[_multi]` method is called (ir_actions.py:1173).
    pub(super) async fn run(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let res = Value::Bool(false);
        for action in recs.iter() {
            // eval_context = self._get_eval_context(action.sudo())
            let action_ids: Vec<Value> = action.sudo(true).ids().iter().map(Id::to_value).collect();
            let _eval_context = call_value(recs, "_get_eval_context", &[Value::from_vec(action_ids)], &Object::new()).await?;
            // records = eval_context.get('record') or eval_context['model'] --
            // the evaluation context cannot carry the recordsets (contract
            // --13), so the rest of the loop is not reachable yet
            todo!(
                "TODO(port): ir_actions.py:1199 run() reads the 'record'/'records'/'model' recordsets back from \
                 the evaluation context, which Value cannot carry (contract --13)"
            );
        }
        Ok(Ret::Value(res))
    }
}

method! {
    /// `_run(records, eval_context)`: run one action (ir_actions.py:1217).
    /// Python's ``records`` is a recordset; it crosses the dynamic boundary
    /// as its ids (contract --13).
    pub(super) async fn _run(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _records_ids: Vec<Value> = p.get("records", Vec::new())?;
        let _eval_context: Object = p.get("eval_context", Object::new())?;
        p.done()?;
        recs.ensure_one()?;
        if recs.get("warning").await?.is_truthy() {
            // Python raises ServerActionWithWarningsError(UserError) -- unit
            // base-ir-actions owns that exception class; the port raises the
            // UserError equivalent it wraps (one error type, see the status
            // file).
            let name = recs.get("name").await?.to_string();
            return Err(OdooError::user(format!(
                "Server action {name} has one or more warnings, address them first."
            )));
        }

        let (runner, multi) = get_runner(recs).await?;
        let res = Value::Bool(false);
        if runner.is_some() && multi {
            // call the multi method: run_self = self.with_context(eval_context['env'].context)
            todo!(
                "TODO(port): ir_actions.py:1226 _run reads eval_context['env'] -- the evaluation context cannot \
                 carry the environment (contract --13)"
            );
        }
        if let Some(_chain) = runner {
            let active_id = recs.env().context().get("active_id").cloned().filter(Value::is_truthy);
            if active_id.is_none() && recs.env().context().contains_key("onchange_self") {
                // active_id = self.env.context['onchange_self']._origin.id: a
                // recordset stored in the context
                todo!(
                    "TODO(port): ir_actions.py:1231 _run reads the onchange_self recordset from the context, \
                     which Value cannot carry (contract --13)"
                );
            }
            let active_ids: Vec<Value> = match recs.env().context().get("active_ids") {
                Some(active_ids) => active_ids.as_slice().unwrap_or(&[]).to_vec(),
                None => active_id.iter().cloned().collect(),
            };
            for active_id in active_ids {
                // run context dedicated to a particular active_id
                let _run_self = recs.with_context(vals! {
                    "active_ids": v!([active_id.clone()]),
                    "active_id": active_id,
                });
                todo!(
                    "TODO(port): ir_actions.py:1238 _run rebinds eval_context['env']/'records'/'record' per \
                     active_id and calls the runner -- the evaluation context cannot carry them (contract --13)"
                );
            }
        } else {
            let name = recs.get("name").await?.to_string();
            let state = recs.get("state").await?.to_string();
            _logger().warning(format!(
                "Found no way to execute server action {name:?} of type {state:?}, ignoring it. \
                 Verify that the type is correct or add a method called \
                 `_run_action_<type>` or `_run_action_<type>_multi`."
            ));
        }
        Ok(Ret::Value(if res.is_truthy() { res } else { Value::Bool(false) }))
    }
}

method! {
    /// `_can_execute_action_on_records(records)`: check the groups and the
    /// write access before running (ir_actions.py:1250). Python's ``records``
    /// is a recordset; it crosses the dynamic boundary as its ids (contract
    /// --13).
    pub(super) async fn _can_execute_action_on_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let records_ids: Vec<Value> = p.get("records", Vec::new())?;
        p.done()?;
        recs.ensure_one()?;
        let su_self = recs.sudo(true);

        let action_groups = su_self.recs("group_ids").await?;
        if !action_groups.is_empty() {
            let user_groups = recs.env().user().recs("all_group_ids").await?;
            if action_groups.intersect(&user_groups)?.is_empty() {
                return Err(OdooError::access("You don't have enough access rights to run this action."));
            }
        } else {
            let model_name = su_self.recs("model_id").await?.get("model").await?.to_string();
            match recs.model(&model_name).check_access("write").await {
                Err(err) if err.exception_type() == "AccessError" => {
                    let name = su_self.get("name").await?.to_string();
                    let login = recs.env().user().get("login").await?.to_string();
                    _logger().warning(format!(
                        "Forbidden server action {name:?} executed while the user {login} does not have access to {model_name}."
                    ));
                    return Err(OdooError::access("You don't have enough access rights to run this action."));
                }
                Err(err) => return Err(err),
                Ok(()) => {}
            }
        }

        if su_self.recs("group_ids").await?.is_empty() && !records_ids.is_empty() {
            // check access rules on real records only; base automations of
            // type 'onchange' can run server actions on new records
            let model_name = su_self.recs("model_id").await?.get("model").await?.to_string();
            let records = recs.model(&model_name).browse(ids_from_values(&records_ids)?);
            match records.check_access("write").await {
                Err(err) if err.exception_type() == "AccessError" => {
                    let name = su_self.get("name").await?.to_string();
                    let login = recs.env().user().get("login").await?.to_string();
                    _logger().warning(format!(
                        "Forbidden server action {name:?} executed while the user {login} does not have access to {records}."
                    ));
                    return Err(OdooError::access("You don't have enough access rights to run this action."));
                }
                Err(err) => return Err(err),
                Ok(()) => {}
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_run_action_code_multi(eval_context)`: execute the Python code of the
    /// action (ir_actions.py:1015).
    pub(super) async fn _run_action_code_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut eval_context: Object = p.get("eval_context", Object::new())?;
        p.done()?;
        let code = recs.get("code").await?;
        if !code.is_truthy() {
            return Ok(Ret::None);
        }
        let filename = format!("{recs}"); // str(self)
        odoo_tools::safe_eval::safe_eval(code.to_string().trim(), Some(&mut eval_context), "exec", Some(&filename))?;
        Ok(Ret::Value(eval_context.get("action").cloned().unwrap_or(null)))
    }
}

method! {
    /// `_run_action_multi(eval_context=None)`: run the child actions
    /// (ir_actions.py:1021).
    pub(super) async fn _run_action_multi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let eval_context: Option<Object> = p.opt("eval_context")?;
        p.done()?;
        // env = eval_context['env'] if eval_context else self.env
        let env = match eval_context {
            Some(context) if !context.is_empty() => {
                todo!(
                    "TODO(port): ir_actions.py:1023 _run_action_multi reads eval_context['env'] -- the evaluation \
                     context cannot carry the environment (contract --13)"
                );
            }
            _ => recs.env().clone(),
        };
        let mut res = Value::Bool(false);
        for act in recs.recs("child_ids").await?.sorted(None, false).await?.iter() {
            // res = act.with_env(env).run() or res
            let act_res = call_value(&act.with_env(env.clone()), "run", &[], &Object::new()).await?;
            if act_res.is_truthy() {
                res = act_res;
            }
        }
        Ok(Ret::Value(res))
    }
}

method! {
    /// `_run_action_object_write(eval_context=None)`: apply the specified
    /// write changes to active_id (ir_actions.py:1028).
    pub(super) async fn _run_action_object_write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let eval_context: Option<Object> = p.opt("eval_context")?;
        p.done()?;
        let eval_context_value = eval_context.map(Value::Object).unwrap_or(null);
        let vals = call_value(recs, "_eval_value", &[], &vals! {"eval_context": eval_context_value}).await?;
        let action_key = id_key(&recs.id()?);
        let expr = vals
            .as_object()
            .and_then(|vals| vals.get(&action_key))
            .cloned()
            .unwrap_or(null);
        let update_field_name = recs.recs("update_field_id").await?.get("name").await?.to_string();
        let mut res = Object::new();
        res.insert(update_field_name.clone(), expr.clone());

        if recs.env().context().contains_key("onchange_self") {
            // record_cached = self.env.context['onchange_self']: a recordset
            // stored in the context
            todo!(
                "TODO(port): ir_actions.py:1034 _run_action_object_write reads the onchange_self recordset from \
                 the context, which Value cannot carry (contract --13)"
            );
        } else if recs.get("update_path").await?.is_truthy() {
            let active_id = recs.env().context().get("active_id").cloned().filter(Value::is_truthy);
            let model_name = recs.recs("model_id").await?.get("model").await?.to_string();
            let starting_record = match active_id {
                Some(active_id) => recs.model(&model_name).browse(vec![Id::from_value(&active_id)?]),
                None => recs.model(&model_name).browse(()),
            };
            let path: Vec<String> = recs
                .get("update_path")
                .await?
                .to_string()
                .split('.')
                .map(String::from)
                .collect();
            let update_property = recs.get("update_property").await?;
            let update_property_name = update_property.to_string();
            let target_records = if update_property.is_truthy() {
                // the path ends with "<properties field>.<property>": move to
                // the record holding the properties field
                let mut target_records = starting_record;
                for part in &path[..path.len().saturating_sub(2)] {
                    target_records = target_records.recs(part).await?;
                }
                let update_field = recs.recs("update_field_id").await?;
                let expression = format!("{}.{}", update_field.get("name").await?.to_string(), update_property_name);
                if call_value(&target_records, "get_property_definition", &[Value::from(expression)], &Object::new())
                    .await?
                    .is_truthy()
                {
                    let mut value = expr.clone();
                    // property_value = target_records._fields[name]
                    //   .convert_to_export(target_records[path[-2]], target_records) or {}
                    let property_field = recs
                        .model(target_records.model_name())
                        .class()
                        .get_field(&update_field_name)?
                        .clone();
                    let current = target_records.get(&path[path.len() - 2]).await?;
                    let property_value = property_field.convert_to_export(&current, &target_records).await?;
                    let mut property_value = match property_value {
                        Value::Object(object) => object,
                        _ => Object::new(),
                    };
                    if recs.get("value_field_to_show").await?.py_eq(&v!("x2many")) {
                        let mut items = property_value
                            .get(&update_property_name)
                            .cloned()
                            .filter(Value::is_truthy)
                            .and_then(|v| v.as_slice().map(|slice| slice.to_vec()))
                            .unwrap_or_default();
                        let command = expr.as_slice().unwrap_or(&[]).first().cloned().unwrap_or(null);
                        let command = command.as_slice().unwrap_or(&[]).to_vec();
                        let code = command.first().and_then(Value::as_i64).unwrap_or(-1);
                        if code == Command::Link.code() {
                            items.push(command.get(1).cloned().unwrap_or(null));
                        } else if code == Command::Unlink.code() {
                            let removed = command.get(1).cloned().unwrap_or(null);
                            items.retain(|item| !item.py_eq(&removed));
                        } else if code == Command::Set.code() {
                            items = command.get(2).cloned().unwrap_or(null).as_slice().unwrap_or(&[]).to_vec();
                        }
                        if code == Command::Clear.code() {
                            items = Vec::new();
                        }
                        value = Value::from_vec(items);
                    }
                    // res[name] = {**property_value, update_property: value}
                    property_value.insert(update_property_name, value);
                    res.insert(update_field_name, Value::Object(property_value));
                }
                target_records
            } else {
                let mut target_records = starting_record;
                for part in &path[..path.len().saturating_sub(1)] {
                    target_records = target_records.recs(part).await?;
                }
                target_records
            };
            target_records.write(res).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_run_action_webhook(eval_context=None)`: send a POST request with a
    /// read of the selected fields on active_id (ir_actions.py:1062).
    pub(super) async fn _run_action_webhook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _eval_context: Option<Object> = p.opt("eval_context")?;
        p.done()?;
        let active_id = recs.env().context().get("active_id").cloned().filter(Value::is_truthy);
        let model_name = recs.recs("model_id").await?.get("model").await?.to_string();
        let record = match active_id {
            Some(active_id) => recs.model(&model_name).browse(vec![Id::from_value(&active_id)?]),
            None => recs.model(&model_name).browse(()),
        };
        let url_value = recs.get("webhook_url").await?;
        if record.is_empty() {
            return Ok(Ret::None);
        }
        if !url_value.is_truthy() {
            return Err(OdooError::user(
                "I'll be happy to send a webhook for you, but you really need to give me a URL to reach out to...",
            ));
        }
        let url = url_value.to_string();
        let mut vals = Object::new();
        vals.insert("_model".to_string(), recs.recs("model_id").await?.get("model").await?);
        vals.insert("_id".to_string(), record.id()?.to_value());
        let name = recs.get("name").await?.to_string();
        vals.insert("_action".to_string(), v!(format!("{name}(#{})", recs.id()?.to_value())));
        let webhook_field_ids = recs.recs("webhook_field_ids").await?;
        if !webhook_field_ids.is_empty() {
            // the default json serializer of the requests library would fail
            // on many fields (datetime, date, binary...), so the values are
            // serialized through json.dumps(..., default=str)
            let field_names = webhook_field_ids.mapped("name").await?;
            let field_names: Vec<String> = field_names.iter().map(Value::to_string).collect();
            let field_names: Vec<&str> = field_names.iter().map(String::as_str).collect();
            let rows = record.read(Some(&field_names), "").await?;
            if let Some(row) = rows.into_iter().next() {
                for (key, value) in row {
                    vals.insert(key, value);
                }
            }
        }
        // json.dumps(vals, sort_keys=True, default=str)
        let json_values = odoo_tools::json::scriptsafe
            .dumps(&sort_object_keys(Value::Object(vals)))
            .to_string();
        _logger().info(format!("Webhook call to {url}"));
        _logger().debug(format!("POST JSON data for webhook call: {json_values}"));

        let postrollback = recs.env().cr().postrollback.clone();
        let url_for_rollback = url.clone();
        postrollback.add(move || {
            let url = url_for_rollback.clone();
            Box::pin(async move {
                _logger().warning(format!("Webhook call to {url} - cancelled due to a rollback"));
                Ok(())
            })
        });

        let postcommit = recs.env().cr().postcommit.clone();
        let url_for_commit = url.clone();
        postcommit.add(move || {
            let url = url_for_commit.clone();
            Box::pin(async move {
                _logger().debug(format!("Webhook call to {url} - start"));
                // 'send and forget' strategy: requests.post(url, data=json_values,
                // headers={'Content-Type': 'application/json'}, timeout=1), then
                // raise_for_status() and the ReadTimeout/RequestException log
                // lines -- the port has no HTTP client dependency
                todo!(
                    "TODO(port): ir_actions.py:1096 posts the webhook payload with requests \
                     (third-party Python HTTP client)"
                );
            })
        });
        Ok(Ret::None)
    }
}

method! {
    /// `_run_action_object_copy(eval_context=None)`: duplicate the specified
    /// record; if applicable, link active_id.<link_field_id> to the new record
    /// (ir_actions.py:1106).
    pub(super) async fn _run_action_object_copy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _eval_context: Option<Object> = p.opt("eval_context")?;
        p.done()?;
        let crud_model_name = recs.recs("crud_model_id").await?.get("model").await?.to_string();
        let resource_ref = recs.get("resource_ref").await?;
        let reference_id = resource_ref
            .as_str()
            .and_then(|reference| reference.split_once(','))
            .and_then(|(_model, id)| id.parse::<i64>().ok())
            .ok_or_else(|| OdooError::internal(format!("invalid reference value {resource_ref:?}")))?;
        let dupe = call_value(
            &recs.model(&crud_model_name).browse(vec![Id::Db(reference_id)]),
            "copy",
            &[],
            &Object::new(),
        )
        .await?;
        let dupe = Id::from_value(&dupe)?;

        let link_field_id = recs.recs("link_field_id").await?;
        if !link_field_id.is_empty() {
            let record = active_record(recs).await?;
            let ttype = link_field_id.get("ttype").await?;
            let link_field_name = link_field_id.get("name").await?.to_string();
            let mut write_vals = Object::new();
            if ttype.py_eq(&v!("one2many")) || ttype.py_eq(&v!("many2many")) {
                write_vals.insert(link_field_name, link_command(&dupe));
            } else {
                write_vals.insert(link_field_name, dupe.to_value());
            }
            record.write(write_vals).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_run_action_object_create(eval_context=None)`: create the specified
    /// model object with the name contained in value; if applicable, link
    /// active_id.<link_field_id> to the new record (ir_actions.py:1119).
    pub(super) async fn _run_action_object_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _eval_context: Option<Object> = p.opt("eval_context")?;
        p.done()?;
        let crud_model_name = recs.recs("crud_model_id").await?.get("model").await?.to_string();
        let value = recs.get("value").await?;
        let created = call_value(&recs.model(&crud_model_name), "name_create", &[value], &Object::new()).await?;
        let res_id = match &created {
            Value::Tuple(items) | Value::Array(items) => items.first().cloned().unwrap_or(null),
            other => other.clone(),
        };
        let res_id = Id::from_value(&res_id)?;

        let link_field_id = recs.recs("link_field_id").await?;
        if !link_field_id.is_empty() {
            let record = active_record(recs).await?;
            let ttype = link_field_id.get("ttype").await?;
            let link_field_name = link_field_id.get("name").await?.to_string();
            let mut write_vals = Object::new();
            if ttype.py_eq(&v!("one2many")) || ttype.py_eq(&v!("many2many")) {
                write_vals.insert(link_field_name, link_command(&res_id));
            } else {
                write_vals.insert(link_field_name, res_id.to_value());
            }
            record.write(write_vals).await?;
        }
        Ok(Ret::None)
    }
}

/// `self.env[self.model_id.model].browse(self.env.context.get('active_id'))`.
async fn active_record(recs: &Records) -> OdooResult<Records> {
    let active_id = recs.env().context().get("active_id").cloned().filter(Value::is_truthy);
    let model_name = recs.recs("model_id").await?.get("model").await?.to_string();
    Ok(match active_id {
        Some(active_id) => recs.model(&model_name).browse(vec![Id::from_value(&active_id)?]),
        None => recs.model(&model_name).browse(()),
    })
}

method! {
    /// `_get_eval_context(action=None)`: prepare the context used when
    /// evaluating python code, like the python formulas or code server actions
    /// (ir_actions.py:1133).
    pub(super) async fn _get_eval_context(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let action_ids: Vec<Value> = p.get("action", Vec::new())?;
        p.done()?;
        // eval_context = super()._get_eval_context(action=action)
        let base = cx.call_super(recs, args, kwargs).await?;
        let mut eval_context = match base {
            Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
            _ => Object::new(),
        };
        // model_name = action.model_id.sudo().model
        let action = recs.model(recs.model_name()).sudo(true).browse(ids_from_values(&action_ids)?);
        let model_name = action.recs("model_id").await?.sudo(true).get("model").await?.to_string();
        let model = recs.model(&model_name);
        let mut record: Option<Records> = None;
        let mut records: Option<Records> = None;
        let context = recs.env().context();
        if context.get("active_model").and_then(Value::as_str) == Some(model_name.as_str())
            && context.get("active_id").map(Value::is_truthy).unwrap_or(false)
        {
            let active_id = context.get("active_id").cloned().unwrap_or(null);
            record = Some(model.browse(vec![Id::from_value(&active_id)?]));
        }
        if context.get("active_model").and_then(Value::as_str) == Some(model_name.as_str())
            && context.get("active_ids").map(Value::is_truthy).unwrap_or(false)
        {
            let active_ids = context.get("active_ids").cloned().unwrap_or(null);
            records = Some(model.browse(ids_from_values(active_ids.as_slice().unwrap_or(&[]))?));
        }
        // if self.env.context.get('onchange_self'): record = self.env.context['onchange_self']
        // eval_context.update({'env': ..., 'model': ..., 'UserError': ...,
        //                      'record': ..., 'records': ..., 'log': ..., '_logger': ...})
        let _ = (model, record, records, &mut eval_context);
        todo!(
            "TODO(port): ir_actions.py:1158 the evaluation-context entries 'env'/'model'/'record'/'records' \
             are recordsets and 'UserError'/'log'/'_logger' are callables -- none of them can travel inside \
             a Value (contract --13)"
        );
    }
}

method! {
    /// `_eval_value(eval_context=None)`: the value to write, evaluated per
    /// action (ir_actions.py:1342). The Python result is keyed by the records
    /// themselves; the port keys it by their stringified ids (see the status
    /// file).
    pub(super) async fn _eval_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut eval_context: Option<Object> = p.opt("eval_context")?;
        p.done()?;
        let mut result = Object::new();
        for action in recs.iter() {
            let mut expr = action.get("value").await?;
            let update_field = action.recs("update_field_id").await?;
            let mut field_type = update_field.get("ttype").await?.to_string();
            if field_type == "properties" {
                let crud_model_name = action.get("crud_model_name").await?.to_string();
                let virtual_record = recs.model(&crud_model_name).new_record(Object::new(), None, None).await?;
                let update_field_name = update_field.get("name").await?.to_string();
                let update_property = action.get("update_property").await?.to_string();
                let expression = format!("{update_field_name}.{update_property}");
                let property_def =
                    call_value(&virtual_record, "get_property_definition", &[Value::from(expression)], &Object::new())
                        .await?;
                field_type = property_def
                    .as_object()
                    .and_then(|definition| definition.get("type"))
                    .cloned()
                    .unwrap_or(null)
                    .to_string();
            }
            let evaluation_type = action.get("evaluation_type").await?;
            if evaluation_type.py_eq(&v!("equation")) {
                expr = odoo_tools::safe_eval::safe_eval(
                    &action.get("value").await?.to_string(),
                    eval_context.as_mut(),
                    "eval",
                    None,
                )?;
            } else if evaluation_type.py_eq(&v!("sequence")) {
                expr = call_value(&action.recs("sequence_id").await?, "next_by_id", &[], &Object::new()).await?;
            } else if field_type == "one2many" || field_type == "many2many" {
                let operation = action.get("update_m2m_operation").await?.to_string();
                let value = action.get("value").await?;
                let value_id = value.to_i64().ok_or_else(|| {
                    OdooError::internal(format!("invalid literal for int() with base 10: '{value}'"))
                })?;
                if operation == "add" {
                    expr = Value::from_vec(vec![Value::Array(vec![
                        Value::Int(Command::Link.code()),
                        Value::Int(value_id),
                        Value::Int(0),
                    ])]);
                } else if operation == "remove" {
                    expr = Value::from_vec(vec![Value::Array(vec![
                        Value::Int(Command::Unlink.code()),
                        Value::Int(value_id),
                        Value::Int(0),
                    ])]);
                } else if operation == "set" {
                    expr = Value::from_vec(vec![Value::Array(vec![
                        Value::Int(Command::Set.code()),
                        Value::Int(0),
                        Value::from_vec(vec![Value::Int(value_id)]),
                    ])]);
                } else if operation == "clear" {
                    expr = Value::from_vec(vec![Value::Array(vec![
                        Value::Int(Command::Clear.code()),
                        Value::Int(0),
                        Value::Int(0),
                    ])]);
                }
            } else if field_type == "boolean" {
                expr = Value::from(action.get("update_boolean_value").await?.py_eq(&v!("true")));
            } else if field_type == "many2one" || field_type == "integer" {
                // try: expr = int(action.value) -- except Exception: pass
                if let Some(value_id) = action.get("value").await?.to_i64() {
                    expr = if value_id == 0 && field_type == "many2one" { null } else { Value::Int(value_id) };
                }
            } else if field_type == "float" {
                // with contextlib.suppress(Exception): expr = float(action.value)
                if let Some(value) = action.get("value").await?.to_f64() {
                    expr = Value::Float(value);
                }
            } else if field_type == "html" {
                expr = action.get("html_value").await?;
            }
            result.insert(id_key(&action.id()?), expr);
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    /// `_eval_value()` (ir_actions.py:1342): the value conversions per field
    /// type and evaluation type (the expectations follow
    /// test_ir_actions.py::test_90_convert_to_float and the command shapes of
    /// test_36_crud_write_m2m_ops).
    #[test]
    fn test_eval_value_conversions() {
        crate::models::ir_actions_server::fixtures::block_on(async {
            let (_env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;

            // the plain value type keeps the string as-is
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": "TestNew",
                    "update_field_id": crate::models::ir_actions_server::fixtures::CHAR_FIELD_ID,
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(result.get(&id_key(&action.id().unwrap())), Some(&v!("TestNew")));

            // a float field converts the value into a float (test_90_convert_to_float)
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": "20.99",
                    "update_field_id": crate::models::ir_actions_server::fixtures::FLOAT_FIELD_ID,
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(result.get(&id_key(&action.id().unwrap())), Some(&Value::Float(20.99)));

            // boolean: update_boolean_value == 'true'
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": null,
                    "update_field_id": crate::models::ir_actions_server::fixtures::BOOLEAN_FIELD_ID,
                    "update_boolean_value": "false",
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(result.get(&id_key(&action.id().unwrap())), Some(&Value::Bool(false)));

            // many2many + add: [Command.link(int(value))]
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": "42",
                    "update_field_id": crate::models::ir_actions_server::fixtures::M2M_FIELD_ID,
                    "update_m2m_operation": "add",
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(
                result.get(&id_key(&action.id().unwrap())),
                Some(&v!([v!([Command::Link.code(), 42, 0])]))
            );

            // many2many + set: [Command.set([int(value)])]
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": "42",
                    "update_field_id": crate::models::ir_actions_server::fixtures::M2M_FIELD_ID,
                    "update_m2m_operation": "set",
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(
                result.get(&id_key(&action.id().unwrap())),
                Some(&v!([v!([Command::Set.code(), 0, v!([42])])]))
            );

            // many2many + clear: [Command.clear()]
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": null,
                    "update_field_id": crate::models::ir_actions_server::fixtures::M2M_FIELD_ID,
                    "update_m2m_operation": "clear",
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(
                result.get(&id_key(&action.id().unwrap())),
                Some(&v!([v!([Command::Clear.code(), 0, 0])]))
            );

            // many2one: int(value), and 0 becomes False
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": "47",
                    "update_field_id": crate::models::ir_actions_server::fixtures::M2O_FIELD_ID,
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(result.get(&id_key(&action.id().unwrap())), Some(&v!(47)));

            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": "0",
                    "update_field_id": crate::models::ir_actions_server::fixtures::M2O_FIELD_ID,
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(result.get(&id_key(&action.id().unwrap())), Some(&null));

            // many2one with a non-numeric value: the exception is suppressed,
            // the string is kept
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": "not-a-number",
                    "update_field_id": crate::models::ir_actions_server::fixtures::M2O_FIELD_ID,
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(result.get(&id_key(&action.id().unwrap())), Some(&v!("not-a-number")));

            // html: the html_value
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": null,
                    "update_field_id": crate::models::ir_actions_server::fixtures::HTML_FIELD_ID,
                    "html_value": "<p>MyComment</p>",
                },
            )
            .await;
            let ret = action.call("_eval_value", &[], &Object::new()).await.unwrap();
            let Ret::Value(Value::Object(result)) = ret else { panic!("expected a dict") };
            assert_eq!(result.get(&id_key(&action.id().unwrap())), Some(&v!("<p>MyComment</p>")));

            // m2m with a non-numeric value: int() raises (not suppressed)
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {
                    "evaluation_type": "value",
                    "value": "oops",
                    "update_field_id": crate::models::ir_actions_server::fixtures::M2M_FIELD_ID,
                    "update_m2m_operation": "add",
                },
            )
            .await;
            let err = action.call("_eval_value", &[], &Object::new()).await.unwrap_err();
            assert!(err.to_string().contains("invalid literal for int()"), "{err}");
        })
    }

    /// `_get_runner()` (ir_actions.py:982): the runner of each state.
    #[test]
    fn test_get_runner() {
        crate::models::ir_actions_server::fixtures::block_on(async {
            let (_env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;

            // 'code' has a `_run_action_code_multi`: a multi runner
            let action = crate::models::ir_actions_server::fixtures::primed_action(&recs, vals! {"state": "code"}).await;
            let (runner, multi) = get_runner(&action).await.unwrap();
            assert!(multi);
            assert!(runner.is_some());
            assert_eq!(runner.unwrap().get(0).unwrap().name, "_run_action_code_multi");

            // 'object_create' has only the single runner
            let action = crate::models::ir_actions_server::fixtures::primed_action(&recs, vals! {"state": "object_create"}).await;
            let (runner, multi) = get_runner(&action).await.unwrap();
            assert!(!multi);
            assert_eq!(runner.unwrap().get(0).unwrap().name, "_run_action_object_create");

            // 'multi' runs `_run_action_multi` -- not a `_multi` *variant*, so
            // `_get_runner` reports it as a single runner, exactly like
            // Python's `getattr(t, '_run_action_multi_multi', None)` miss
            let action = crate::models::ir_actions_server::fixtures::primed_action(&recs, vals! {"state": "multi"}).await;
            let (runner, multi) = get_runner(&action).await.unwrap();
            assert!(!multi);
            assert_eq!(runner.unwrap().get(0).unwrap().name, "_run_action_multi");

            // an unknown state has no runner at all
            let action = crate::models::ir_actions_server::fixtures::primed_action(&recs, vals! {"state": "no_such_state"}).await;
            let (runner, multi) = get_runner(&action).await.unwrap();
            assert!(!multi);
            assert!(runner.is_none());
        })
    }

    /// `_run()` (ir_actions.py:1217): the warning check raises
    /// ServerActionWithWarningsError.
    #[test]
    fn test_run_raises_on_warning() {
        crate::models::ir_actions_server::fixtures::block_on(async {
            let (_env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;
            let action =
                crate::models::ir_actions_server::fixtures::primed_action(&recs, vals! {"warning": "Some warning"}).await;
            let err = action.call("_run", &[v!([]), v!({})], &Object::new()).await.unwrap_err();
            assert!(err.to_string().contains("has one or more warnings"), "{err}");

            // no runner: the action is ignored with a warning log, returns False
            let action = crate::models::ir_actions_server::fixtures::primed_action(
                &recs,
                vals! {"state": "no_such_state", "warning": null, "name": "NoRunner"},
            )
            .await;
            let ret = action.call("_run", &[v!([]), v!({})], &Object::new()).await.unwrap();
            let Ret::Value(res) = ret else { panic!("expected a value") };
            assert_eq!(res, Value::Bool(false));
        })
    }
}
