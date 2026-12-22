//! Port of `odoo/addons/base/models/ir_actions.py` -- the `IrActionsServer`
//! CRUD, bindings, checkers and onchange `_set_*` methods (the `def`s at
//! lines 696-717, 963-1013, 1311-1340 and 1382-1398 of the Python file, unit
//! base-ir-actions-server).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::call_value;
use super::compute::join_names;

/// The model part of a `Reference` value (`"model,id"`): Python reads
/// `self.resource_ref._name`.
fn reference_model_name(reference: &Value) -> String {
    reference
        .as_str()
        .and_then(|reference| reference.split_once(','))
        .map(|(model, _id)| model.to_string())
        .unwrap_or_default()
}

/// Merge the base readable fields (Python `super()._get_readable_fields()`, a
/// `set`) with the extras of this class; the base order is kept, the extras
/// appended (the same shape the sibling units keep for their readable-field
/// lists).
fn union_readable_fields(base: Value, extra: &[&'static str]) -> Value {
    let mut fields = match base {
        Value::Array(items) => items,
        _ => Vec::new(),
    };
    for name in extra {
        if !fields.iter().any(|field| field.as_str() == Some(*name)) {
            fields.push(Value::from(*name));
        }
    }
    Value::Array(fields)
}

method! {
    /// `create(vals_list)` -- `@api.model_create_multi`: inherit the model and
    /// groups of the parent action, and create the first history entries
    /// (ir_actions.py:696).
    pub(super) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        // for vals in vals_list: if parent_id := vals.get('parent_id'): ...
        let mut vals_objects: Vec<Object> = Vec::with_capacity(vals_list.len());
        for vals in &vals_list {
            let mut vals = vals.as_object().cloned().unwrap_or_default();
            if let Some(parent_id) = vals.get("parent_id").filter(|value| value.is_truthy()) {
                let parent = recs.browse(vec![Id::from_value(parent_id)?]);
                vals.insert("model_id".to_string(), parent.get("model_id").await?);
                let group_ids = parent.recs("group_ids").await?;
                let ids: Vec<Value> = group_ids.ids().iter().map(Id::to_value).collect();
                vals.insert("group_ids".to_string(), Value::from_vec(ids));
            }
            vals_objects.push(vals);
        }
        let vals_values: Vec<Value> = vals_objects.iter().cloned().map(Value::Object).collect();
        let super_args = [Value::from_vec(vals_values)];
        let actions = match cx.call_super(recs, &super_args, kwargs).await? {
            Ret::Records(actions) => actions,
            _ => return Err(OdooError::internal("super().create() did not return a recordset")),
        };

        // create first history entries
        let mut history_vals: Vec<Value> = Vec::new();
        for (action, vals) in actions.iter().zip(vals_objects.iter()) {
            if vals.contains_key("code") {
                history_vals.push(v!({
                    "action_id": action.id()?.to_value(),
                    "code": vals.get("code").cloned().unwrap_or(null),
                }));
            }
        }
        if !history_vals.is_empty() {
            recs
                .model("ir.actions.server.history")
                .call("create", &[Value::from_vec(history_vals)], &Object::new())
                .await?;
        }

        Ok(Ret::Records(actions))
    }
}

method! {
    /// `write(vals)`: create a history entry when the code changes
    /// (ir_actions.py:714).
    pub(super) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if let Some(new_code) = vals.get("code").cloned().filter(Value::is_truthy) {
            if !new_code.py_eq(&recs.get("code").await?) {
                recs
                    .model("ir.actions.server.history")
                    .call(
                        "create",
                        &[v!({
                            "action_id": recs.id()?.to_value(),
                            "code": new_code,
                        })],
                        &Object::new(),
                    )
                    .await?;
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_check_python_code()` -- `@api.constrains('code')`: the code must
    /// compile (ir_actions.py:963).
    pub(super) async fn _check_python_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.sudo(true).filtered_field("code").await?.iter() {
            let code = action.get("code").await?.to_string();
            if let Some(msg) = odoo_tools::safe_eval::test_python_expr(code.trim(), "exec") {
                return Err(OdooError::validation(msg));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_children()` -- `@api.constrains('parent_id', 'child_ids')`: no
    /// recursion and no child with warnings (ir_actions.py:970).
    pub(super) async fn _check_children(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if call_value(recs, "_has_cycle", &[], &Object::new()).await?.is_truthy() {
            return Err(OdooError::validation("Recursion found in child server actions"));
        }
        let children_with_warnings = recs.recs("child_ids").await?.filtered_field("warning").await?;
        if !children_with_warnings.is_empty() {
            let children = join_names(&children_with_warnings.mapped("name").await?);
            return Err(OdooError::validation(format!(
                "Following child actions have warnings: {children}"
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_readable_fields()`: the fields `read` may return to any user
    /// (ir_actions.py:977).
    pub(super) async fn _get_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let base = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(base) => base,
            _ => return Err(OdooError::internal("_get_readable_fields() did not return a value")),
        };
        Ok(Ret::Value(union_readable_fields(base, &["group_ids", "model_name"])))
    }
}

method! {
    /// `create_action()`: create a contextual action for each server action
    /// (ir_actions.py:991).
    pub(super) async fn create_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let model_id = action.recs("model_id").await?.id()?.to_value();
            action.write(vals! {
                "binding_model_id": model_id,
                "binding_type": "action",
            }).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `unlink_action()`: remove the contextual actions created for the
    /// server actions (ir_actions.py:998).
    pub(super) async fn unlink_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.check_access("write").await?;
        recs
            .filtered_field("binding_model_id")
            .await?
            .write(vals! {"binding_model_id": null})
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `history_wizard_action()`: open the code history wizard
    /// (ir_actions.py:1004).
    pub(super) async fn history_wizard_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Code History",
            "target": "new",
            "views": v!([v!([false, "form"])]),
            "res_model": "server.action.history.wizard",
            "context": v!({"default_action_id": recs.id()?.to_value()}),
        })))
    }
}

method! {
    /// `_selection_target_model()` -- `@api.model`: the models of the
    /// `resource_ref` reference field (ir_actions.py:1312).
    pub(super) async fn _selection_target_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let models = recs.model("ir.model").sudo(true).search(&v!([]), 0, None, None).await?;
        let mut pairs: Vec<Value> = Vec::new();
        for model in models.iter() {
            pairs.push(Value::from_vec(vec![model.get("model").await?, model.get("name").await?]));
        }
        Ok(Ret::Value(Value::from_vec(pairs)))
    }
}

method! {
    /// `_set_crud_model_id()` -- `@api.onchange('crud_model_id')`: reset the
    /// reference and the link field that do not match the target model
    /// (ir_actions.py:1316).
    pub(super) async fn _set_crud_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let invalid = recs
            .filtered(|a| {
                Box::pin(async move {
                    Ok(a.get("state").await?.py_eq(&v!("object_copy"))
                        && a.get("resource_ref").await?.is_truthy()
                        && reference_model_name(&a.get("resource_ref").await?)
                            != a.recs("crud_model_id").await?.get("model").await?.to_string())
                })
            })
            .await?;
        invalid.set("resource_ref", null).await?;
        let invalid = recs
            .filtered(|a| {
                Box::pin(async move {
                    let link_field = a.recs("link_field_id").await?;
                    if link_field.is_empty() {
                        return Ok(false);
                    }
                    let link_model = link_field.get("model").await?;
                    let link_relation = link_field.get("relation").await?;
                    let crud_model = a.recs("crud_model_id").await?.get("model").await?;
                    let action_model = a.recs("model_id").await?.get("model").await?;
                    Ok(!(link_model.py_eq(&action_model) && link_relation.py_eq(&crud_model)))
                })
            })
            .await?;
        invalid.set("link_field_id", null).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_set_resource_ref()` -- `@api.onchange('resource_ref')`: the value is
    /// the id of the referenced record (ir_actions.py:1325).
    pub(super) async fn _set_resource_ref(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let actions = recs
            .filtered(|action| {
                Box::pin(async move {
                    let show = action.get("value_field_to_show").await?;
                    Ok(show.py_eq(&v!("resource_ref")) || show.py_eq(&v!("x2many")))
                })
            })
            .await?;
        for action in actions.iter() {
            let resource_ref = action.get("resource_ref").await?;
            if resource_ref.is_truthy() {
                let id = resource_ref
                    .as_str()
                    .and_then(|reference| reference.split_once(','))
                    .map(|(_model, id)| id.to_string())
                    .unwrap_or_default();
                action.set("value", Value::from(id)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_selection_value()` -- `@api.onchange('selection_value')`: the
    /// value is the selected option (ir_actions.py:1331).
    pub(super) async fn _set_selection_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let actions = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("value_field_to_show").await?.py_eq(&v!("selection_value"))) })
            })
            .await?;
        for action in actions.iter() {
            let selection_value = action.recs("selection_value").await?;
            if !selection_value.is_empty() {
                action.set("value", selection_value.get("value").await?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_property_selection()` -- `@api.onchange('property_selection')`:
    /// the value is the selected property option (ir_actions.py:1337).
    pub(super) async fn _set_property_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let actions = recs
            .filtered(|action| {
                Box::pin(async move { Ok(action.get("value_field_to_show").await?.py_eq(&v!("property_selection"))) })
            })
            .await?;
        for action in actions.iter() {
            let property_selection = action.get("property_selection").await?;
            if property_selection.is_truthy() {
                action.set("value", property_selection).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_open_parent_action()`: open the parent action
    /// (ir_actions.py:1382).
    pub(super) async fn action_open_parent_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // self.parent_id.id: None when there is no parent
        let parent_id = recs
            .recs("parent_id")
            .await?
            .ids()
            .first()
            .map(Id::to_value)
            .unwrap_or(null);
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "target": "current",
            "views": v!([v!([false, "form"])]),
            "res_model": recs.model_name(),
            "res_id": parent_id,
        })))
    }
}

method! {
    /// `action_open_scheduled_action()`: open the cron of the action
    /// (ir_actions.py:1391).
    pub(super) async fn action_open_scheduled_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let first = recs
            .recs("ir_cron_ids")
            .await?
            .ids()
            .first()
            .cloned()
            .ok_or_else(|| OdooError::internal("list index out of range"))?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "target": "current",
            "views": v!([v!([false, "form"])]),
            "res_model": "ir.cron",
            "res_id": first.to_value(),
        })))
    }
}
