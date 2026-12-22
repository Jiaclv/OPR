//! Port of `odoo/addons/base/models/ir_actions.py` -- the `IrActionsServer`
//! path-traversal and crud-relation methods (the `def`s at lines 797-803,
//! 842-960 of the Python file, unit base-ir-actions-server).

use odoo::prelude::*;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::call_value;
use super::py_type_name;
// the WEBHOOK_SAMPLE_VALUES table (ir_actions.py:521), from the sibling unit
// file of the same Python source (base-ir-actions)
use crate::models::ir_actions::{webhook_sample_value, webhook_sample_values};

/// `_get_relation_chain(searched_field_name)`: the chain of fields a dotted
/// path crosses, its `' > '`-joined description strings, and the property
/// definition the path ends on, if any (ir_actions.py:895).
///
/// The Python method returns `Field` objects in the chain; a `Value` cannot
/// carry them, so this is the private typed helper of the module (not a
/// registered method -- see the status file).
pub(super) async fn get_relation_chain(
    recs: &Records,
    searched_field_name: &str,
) -> OdooResult<(Vec<FieldDef>, String, Value)> {
    recs.ensure_one()?;
    if searched_field_name.is_empty()
        || recs.class().field(searched_field_name).is_none()
        || !recs.get(searched_field_name).await?.is_truthy()
        || recs.recs("model_id").await?.is_empty()
    {
        return Ok((Vec::new(), String::new(), null));
    }
    let path: Vec<String> = recs
        .get(searched_field_name)
        .await?
        .to_string()
        .split('.')
        .map(String::from)
        .collect();
    if path.is_empty() {
        return Ok((Vec::new(), String::new(), null));
    }

    // def get_field_data(model, field_name, properties): ...
    let mut model_name = recs.recs("model_id").await?.get("model").await?.to_string();
    let mut properties: Option<String> = None;
    let mut chain: Vec<FieldDef> = Vec::new();
    let mut strings: Vec<String> = Vec::new();
    let mut property_def = null;
    for field_name in &path {
        let is_last_field = *field_name == path[path.len() - 1];
        let (field, this_property_def) = match &properties {
            Some(properties_name) => {
                let model = recs.model(&model_name);
                let field = model.class().get_field(properties_name)?.clone();
                let virtual_record = model.new_record(Object::new(), None, None).await?;
                let expression = format!("{properties_name}.{field_name}");
                let definition =
                    call_value(&virtual_record, "get_property_definition", &[Value::from(expression)], &Object::new())
                        .await?;
                (field, definition)
            }
            None => {
                let model = recs.model(&model_name);
                let field = model.class().get_field(field_name)?.clone();
                (field, null)
            }
        };
        if !is_last_field && py_type_name(&field.ty) != "properties" && !field.ty.is_relational() {
            // sanity check: this should be the last field in the path
            let current_field = field_description_string(recs, &model_name, &field).await?;
            let searched_field =
                field_description_string(recs, recs.model_name(), recs.class().get_field(searched_field_name)?).await?;
            return Err(OdooError::validation(format!(
                "The path contained by the field '{searched_field}' contains a non-relational field \
                 ({current_field}) that is not the last field in the path. You can't traverse non-relational \
                 fields (even in the quantum realm). Make sure only the last field in the path is non-relational."
            )));
        }

        if this_property_def.is_truthy() {
            strings.push(
                this_property_def
                    .as_object()
                    .and_then(|definition| definition.get("string"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            );
        } else {
            if field.ty.is_relational() {
                model_name = field.comodel().unwrap_or_default().to_string();
            }
            properties = if py_type_name(&field.ty) == "properties" { Some(field_name.clone()) } else { None };
            strings.push(field_description_string(recs, &model_name, &field).await?);
            chain.push(field);
        }
        property_def = this_property_def;
    }

    Ok((chain, strings.join(" > "), property_def))
}

/// `field.get_description(self.env)["string"]` -- the (translated) label of a
/// field, through the model's `fields_get`.
async fn field_description_string(recs: &Records, model_name: &str, field: &FieldDef) -> OdooResult<String> {
    let descriptions = recs
        .model(model_name)
        .fields_get(Some(std::slice::from_ref(&field.name)), None)
        .await?;
    let description = descriptions
        .get(&field.name)
        .or_else(|| descriptions.values().next())
        .ok_or_else(|| OdooError::internal(format!("fields_get() returned nothing for {:?}", field.name)))?;
    Ok(description.get("string").and_then(Value::as_str).unwrap_or_default().to_string())
}

method! {
    /// `_traverse_path()`: traverse the update_path to find the target model
    /// and field (ir_actions.py:883). The Python return value is
    /// `(model record, field record, property definition or False)`; the port
    /// returns the ids (a `Value` cannot carry recordsets, contract --13).
    pub(super) async fn _traverse_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let (field_chain, _strings, property) = get_relation_chain(recs, "update_path").await?;
        let last_field = field_chain
            .last()
            .ok_or_else(|| OdooError::internal("list index out of range"))?;
        let model_id = call_value(&recs.model("ir.model"), "_get", &[Value::from(last_field.model_name.clone())], &Object::new())
            .await?;
        let field_id = call_value(
            &recs.model("ir.model.fields"),
            "_get",
            &[Value::from(last_field.model_name.clone()), Value::from(last_field.name.clone())],
            &Object::new(),
        )
        .await?;
        Ok(Ret::Value(Value::from_vec(vec![model_id, field_id, property])))
    }
}

method! {
    /// `_compute_available_model_ids()`: the models the current user can read
    /// (ir_actions.py:842).
    pub(super) async fn _compute_available_model_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // [model._name for model in self.env.values() if model.has_access('read')]
        let mut model_names: Vec<Value> = Vec::new();
        for name in recs.env().registry().iter() {
            if recs.model(name).has_access("read").await? {
                model_names.push(Value::from(name.clone()));
            }
        }
        let models = recs
            .model("ir.model")
            .sudo(true)
            .search(&v!([v!(["model", "in", model_names])]), 0, None, None)
            .await?;
        let ids: Vec<Value> = models.ids().iter().map(Id::to_value).collect();
        recs.set("available_model_ids", Value::from_vec(ids)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_crud_relations()`: compute the crud_model_id and
    /// update_field_id fields (ir_actions.py:848).
    pub(super) async fn _compute_crud_relations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let model_id = action.recs("model_id").await?;
            let state = action.get("state").await?;
            let crud_states = state.py_eq(&v!("object_write")) || state.py_eq(&v!("object_create")) || state.py_eq(&v!("object_copy"));
            if !model_id.is_empty() && crud_states {
                if state.py_eq(&v!("object_create")) || state.py_eq(&v!("object_copy")) {
                    action.set("crud_model_id", model_id.id()?.to_value()).await?;
                    action.set("update_field_id", null).await?;
                    action.set("update_path", null).await?;
                } else if state.py_eq(&v!("object_write")) {
                    let update_path = action.get("update_path").await?;
                    if update_path.is_truthy() {
                        // we need to traverse relations to find the target
                        // model and field
                        let traversed = call_value(&action, "_traverse_path", &[], &Object::new()).await?;
                        let traversed = traversed.as_slice().unwrap_or(&[]).to_vec();
                        let model = traversed.first().cloned().unwrap_or(null);
                        let field = traversed.get(1).cloned().unwrap_or(null);
                        let property = traversed.get(2).cloned().unwrap_or(null);
                        action.set("crud_model_id", model).await?;
                        action.set("update_field_id", field.clone()).await?;
                        let update_property = if property.is_truthy() {
                            property.as_object().and_then(|definition| definition.get("name")).cloned().unwrap_or(null)
                        } else {
                            property.clone()
                        };
                        action.set("update_property", update_property.clone()).await?;
                        let comodel = if property.is_truthy() {
                            property.as_object().and_then(|definition| definition.get("comodel")).cloned().unwrap_or(null)
                        } else {
                            null
                        };
                        let update_field = action.recs("update_field_id").await?;
                        let relation = update_field.get("relation").await?;
                        let need_update_model = action.get("evaluation_type").await?.py_eq(&v!("value"))
                            && action.get("update_field_id").await?.is_truthy()
                            && (relation.is_truthy() || comodel.is_truthy());
                        if need_update_model {
                            let target = if relation.is_truthy() { relation } else { comodel };
                            action
                                .set(
                                    "update_related_model_id",
                                    call_value(&recs.model("ir.model"), "_get_id", &[target], &Object::new()).await?,
                                )
                                .await?;
                        } else {
                            action.set("update_related_model_id", null).await?;
                        }
                    } else {
                        action.set("crud_model_id", model_id.id()?.to_value()).await?;
                        action.set("update_field_id", null).await?;
                    }
                }
            } else {
                action.set("crud_model_id", null).await?;
                action.set("update_field_id", null).await?;
                action.set("update_path", null).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_webhook_sample_payload()`: the sample JSON payload of a
    /// webhook action (ir_actions.py:941).
    pub(super) async fn _compute_webhook_sample_payload(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            if !action.get("state").await?.py_eq(&v!("webhook")) {
                action.set("webhook_sample_payload", null).await?;
                continue;
            }
            let mut payload = vals! {"_id": 1};
            payload.insert("_model".to_string(), action.recs("model_id").await?.get("model").await?);
            let action_name = action.get("name").await?.to_string();
            payload.insert(
                "_action".to_string(),
                v!(format!("{action_name}(#{})", action.id()?.to_value().to_string())),
            );
            let model_id = action.recs("model_id").await?;
            if !model_id.is_empty() {
                let model_name = model_id.get("model").await?.to_string();
                let sample_record = recs
                    .model(&model_name)
                    .with_context(vals! {"active_test": false})
                    .search(&v!([]), 0, Some(1), None)
                    .await?;
                for field in action.recs("webhook_field_ids").await?.iter() {
                    if !sample_record.is_empty() {
                        payload.insert("_id".to_string(), sample_record.id()?.to_value());
                        let field_names = action.recs("webhook_field_ids").await?.mapped("name").await?;
                        let field_names: Vec<String> = field_names.iter().map(Value::to_string).collect();
                        let field_names: Vec<&str> = field_names.iter().map(String::as_str).collect();
                        let rows = sample_record.read(Some(&field_names), "").await?;
                        if let Some(row) = rows.into_iter().next() {
                            for (key, value) in row {
                                payload.insert(key, value);
                            }
                        }
                    } else {
                        // payload[field.name] = WEBHOOK_SAMPLE_VALUES[field.ttype]
                        //   if field.ttype in WEBHOOK_SAMPLE_VALUES
                        //   else WEBHOOK_SAMPLE_VALUES[None]
                        // -- the sample table lives in ir_actions.py:521
                        // (crate::models::ir_actions::webhook_sample_value).
                        let field_name = field.get("name").await?.to_string();
                        let ttype = field.get("ttype").await?;
                        let ttype = ttype.as_str();
                        let known = ttype
                            .map(|t| webhook_sample_values().iter().any(|(key, _)| *key == Some(t)))
                            .unwrap_or(false);
                        let sample = if known {
                            webhook_sample_value(ttype)
                        } else {
                            webhook_sample_value(None)
                        };
                        payload.insert(field_name, sample);
                    }
                }
            }
            // payload = stringify_keys(payload): the keys are already strings
            let payload = odoo_tools::json::stringify_keys(Value::Object(payload));
            // json.dumps(payload, indent=4, sort_keys=True, default=str): the
            // keys are sorted here (the port's json formatter has no indent --
            // see the status file)
            let payload = sort_object_keys(payload);
            action
                .set("webhook_sample_payload", odoo_tools::json::scriptsafe.dumps(&payload).to_string())
                .await?;
        }
        Ok(Ret::None)
    }
}

/// `sort_keys=True` of `json.dumps`: rebuild the object with its keys sorted
/// (Python sorts at serialization time; the port's object is an ordered map).
pub(super) fn sort_object_keys(value: Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            let mut sorted = Object::new();
            for key in keys {
                sorted.insert(key.clone(), object.get(key).cloned().unwrap_or(null));
            }
            Value::Object(sorted)
        }
        other => other,
    }
}
