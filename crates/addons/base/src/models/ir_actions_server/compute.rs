//! Port of `odoo/addons/base/models/ir_actions.py` -- the `IrActionsServer`
//! compute/default/warning/name methods (the `def`s at lines 573-845 and
//! 1280-1309 of the Python file, unit base-ir-actions-server).

use odoo::prelude::*;
use odoo_orm::fields::{FieldArgs, GroupsSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::call_value;
use super::py_type_name;
use super::relations::get_relation_chain;

/// Whether a field's `groups` parameter is truthy (Python: `if field.groups`).
fn groups_truthy(groups: &Option<GroupsSpec>) -> bool {
    match groups {
        Some(GroupsSpec::XmlIds(xmlids)) => !xmlids.is_empty(),
        Some(GroupsSpec::Method(_)) => true,
        None => false,
    }
}

/// `', '.join(names)` -- the names are dynamic values (Python joins strings).
pub(super) fn join_names(names: &[Value]) -> String {
    names
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

method! {
    /// `_default_update_path()` -- `@api.model`: the sensible default for
    /// `update_path` when the action is created for a model (ir_actions.py:573).
    pub(super) async fn _default_update_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let context = recs.env().context();
        if !context.get("default_model_id").map(Value::is_truthy).unwrap_or(false) {
            return Ok(Ret::Value(v!("")));
        }
        let model_id = context.get("default_model_id").cloned().unwrap_or(null);
        let ir_model = recs.model("ir.model").browse(vec![Id::from_value(&model_id)?]);
        let model_name = ir_model.get("model").await?.to_string();
        let model = recs.model(&model_name);
        let sensible_default_fields = ["partner_id", "user_id", "user_ids", "stage_id", "state", "active"];
        for field_name in sensible_default_fields {
            if let Some(field) = model.class().field(field_name) {
                if !matches!(field.readonly, Some(true)) {
                    return Ok(Ret::Value(Value::from(field_name)));
                }
            }
        }
        Ok(Ret::Value(v!("")))
    }
}

method! {
    /// `_warning_depends()` -- `@api.model`: the dependencies of `warning`
    /// (ir_actions.py:730). Python's `@api.depends(lambda self:
    /// self._warning_depends())` is registered with the static expansion of
    /// this list (see the status file).
    pub(super) async fn _warning_depends(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(warning_depends()))
    }
}

/// The list `_warning_depends()` returns (shared by the method and the
/// registration of `_compute_warning`).
pub(super) fn warning_depends() -> Value {
    Value::from_vec(vec![
        "state",
        "model_id",
        "group_ids",
        "parent_id",
        "child_ids.warning",
        "child_ids.model_id",
        "child_ids.group_ids",
        "update_path",
        "update_field_type",
        "evaluation_type",
        "webhook_field_ids",
    ])
}

method! {
    /// `_get_warning_messages()`: the warnings to show on the server action
    /// form (ir_actions.py:745).
    pub(super) async fn _get_warning_messages(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let mut warnings: Vec<Value> = Vec::new();

        let model_id = recs.recs("model_id").await?;
        let child_ids = recs.recs("child_ids").await?;
        let state = recs.get("state").await?;

        if !model_id.is_empty() {
            let model = model_id.clone();
            let children_with_different_model = child_ids
                .filtered(|a| {
                    let model = model.clone();
                    Box::pin(async move {
                        let a_model = a.recs("model_id").await?;
                        Ok(a_model != model)
                    })
                })
                .await?;
            if !children_with_different_model.is_empty() {
                let model_name = model_id.get("name").await?.to_string();
                let children = join_names(children_with_different_model.mapped("name").await?.as_slice());
                warnings.push(v!(format!(
                    "Following child actions should have the same model ({model_name}): {children}"
                )));
            }
        }

        let group_ids = recs.recs("group_ids").await?;
        if !group_ids.is_empty() {
            let groups_of_self = group_ids.clone();
            let children_with_different_groups = child_ids
                .filtered(|a| {
                    let groups_of_self = groups_of_self.clone();
                    Box::pin(async move {
                        let a_groups = a.recs("group_ids").await?;
                        Ok(a_groups != groups_of_self)
                    })
                })
                .await?;
            if !children_with_different_groups.is_empty() {
                let groups = join_names(group_ids.mapped("name").await?.as_slice());
                let children = join_names(children_with_different_groups.mapped("name").await?.as_slice());
                warnings.push(v!(format!(
                    "Following child actions should have the same groups ({groups}): {children}"
                )));
            }
        }

        let children_with_warnings = child_ids.filtered_field("warning").await?;
        if !children_with_warnings.is_empty() {
            let children = join_names(children_with_warnings.mapped("name").await?.as_slice());
            warnings.push(v!(format!("Following child actions have warnings: {children}")));
        }

        let (chain, _strings, _property_def) = get_relation_chain(recs, "update_path").await?;
        if let Some(last_field) = chain.last() {
            if py_type_name(&last_field.ty) == "json" {
                let string = last_field.string.clone().unwrap_or_default();
                warnings.push(v!(format!(
                    "I'm sorry to say that JSON fields (such as '{string}') are currently not supported."
                )));
            }
        }

        let evaluation_type = recs.get("evaluation_type").await?;
        let update_field_type = recs.get("update_field_type").await?;
        if state.py_eq(&v!("object_write"))
            && evaluation_type.py_eq(&v!("sequence"))
            && update_field_type.is_truthy()
            && !update_field_type.py_eq(&v!("char"))
            && !update_field_type.py_eq(&v!("text"))
        {
            warnings.push(v!("A sequence must only be used with character fields."));
        }

        if state.py_eq(&v!("webhook")) && !model_id.is_empty() {
            let model_name = model_id.get("model").await?.to_string();
            let model = recs.model(&model_name);
            let mut restricted_fields: Vec<String> = Vec::new();
            for model_field in recs.recs("webhook_field_ids").await?.iter() {
                // you might think that the ir.model.fields record holds
                // references to the groups, but that's not the case - we need
                // the field object itself
                let field_name = model_field.get("name").await?.to_string();
                let field = model.class().get_field(&field_name)?;
                if groups_truthy(&field.groups) {
                    let description = model_field.get("field_description").await?.to_string();
                    restricted_fields.push(format!("- {description}"));
                }
            }
            if !restricted_fields.is_empty() {
                warnings.push(v!(format!(
                    "Group-restricted fields cannot be included in webhook payloads, as it could allow any user \
                     to accidentally leak sensitive information. You will have to remove the following fields \
                     from the webhook payload:\n{}",
                    restricted_fields.join("\n")
                )));
            }
        }

        Ok(Ret::Value(Value::from_vec(warnings)))
    }
}

method! {
    /// `_compute_allowed_states()`: the possible values of the `state`
    /// selection (ir_actions.py:785).
    pub(super) async fn _compute_allowed_states(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let state_field = recs.class().get_field("state")?;
        let pairs = match &state_field.args {
            FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => pairs,
            _ => {
                return Err(OdooError::internal(format!(
                    "{}: the state field has no static selection",
                    recs.model_name(),
                )))
            }
        };
        let values: Vec<Value> = pairs.iter().map(|(value, _label)| Value::from(value.clone())).collect();
        recs.set("allowed_states", Value::from_vec(values)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_warning()`: the joined warning messages, `False` when there
    /// is none (ir_actions.py:789).
    pub(super) async fn _compute_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let warnings = call_value(&action, "_get_warning_messages", &[], &Object::new()).await?;
            if warnings.is_truthy() {
                let lines: Vec<String> = warnings.as_slice().unwrap_or(&[]).iter().map(Value::to_string).collect();
                action.set("warning", lines.join("\n\n")).await?;
            } else {
                action.set("warning", null).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_children_domain()` -- `@api.model`: the domain of the `child_ids`
    /// one2many (ir_actions.py:797). Python builds a `Domain` whose values
    /// are `unquote()`d names (their repr keeps the bare name); the port
    /// builds the same conditions with plain strings, which differ only by
    /// the quotes of their repr (see the status file).
    pub(super) async fn _get_children_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = odoo_orm::domains::Domain::and_all(vec![
            odoo_orm::domains::Domain::condition("model_id", "=", v!("model_id")),
            odoo_orm::domains::Domain::condition("parent_id", "=", Value::Bool(false)),
            odoo_orm::domains::Domain::condition("id", "!=", v!("id")),
        ]);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_generate_action_name()`: the automated name of the action, from its
    /// state (ir_actions.py:805).
    pub(super) async fn _generate_action_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let state = recs.get("state").await?;
        if state.py_eq(&v!("object_create")) {
            let model_name = recs.recs("crud_model_id").await?.get("name").await?;
            return Ok(Ret::Value(v!(format!("Create {}", super::py_field_str(&model_name)))));
        }
        if state.py_eq(&v!("object_write")) {
            let model_name = recs.recs("crud_model_id").await?.get("name").await?;
            return Ok(Ret::Value(v!(format!("Update {}", super::py_field_str(&model_name)))));
        }
        if state.py_eq(&v!("object_copy")) {
            let crud_model_id = recs.recs("crud_model_id").await?;
            let resource_ref = recs.get("resource_ref").await?;
            if crud_model_id.is_empty() || !resource_ref.is_truthy() {
                return Ok(Ret::Value(v!("Duplicate ...")));
            }
            let model_name = crud_model_id.get("model").await?.to_string();
            let reference_id = resource_ref
                .as_str()
                .and_then(|s| s.split_once(','))
                .and_then(|(_model, id)| id.parse::<i64>().ok())
                .ok_or_else(|| OdooError::internal(format!("invalid reference value {resource_ref:?}")))?;
            let record = recs.model(&model_name).browse(vec![Id::Db(reference_id)]);
            let display_name = record.get("display_name").await?;
            return Ok(Ret::Value(v!(format!("Duplicate {}", super::py_field_str(&display_name)))));
        }
        // dict(self._fields["state"]._description_selection(self.env)).get(self.state, "")
        let state_field = recs.class().get_field("state")?;
        let selection = odoo_orm::fields_selection::selection_description_selection(state_field, recs).await?;
        let label = selection
            .iter()
            .find(|(value, _label)| Value::from(value.clone()).py_eq(&state))
            .map(|(_value, label)| label.clone())
            .unwrap_or_default();
        Ok(Ret::Value(Value::from(label)))
    }
}

method! {
    /// `_name_depends()`: the dependencies of the automated name
    /// (ir_actions.py:820).
    pub(super) async fn _name_depends(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from_vec(vec![
            "state",
            "crud_model_id",
            "resource_ref",
        ])))
    }
}

method! {
    /// `_compute_name()`: the automated name, and `name` when it was still
    /// the automated one (ir_actions.py:828).
    pub(super) async fn _compute_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let name = action.get("name").await?;
            let automated_name = action.get("automated_name").await?;
            let was_automated = name.py_eq(&automated_name);
            let generated = call_value(&action, "_generate_action_name", &[], &Object::new()).await?;
            action.set("automated_name", generated.clone()).await?;
            if was_automated {
                action.set("name", generated).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_name()`: reset the name to the automated one when emptied
    /// (ir_actions.py:836).
    pub(super) async fn _onchange_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if !recs.get("name").await?.is_truthy() {
            let generated = call_value(recs, "_generate_action_name", &[], &Object::new()).await?;
            recs.set("automated_name", generated.clone()).await?;
            recs.set("name", generated).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_code_history()`: whether the action has code history
    /// entries that differ from its current code (ir_actions.py:720).
    pub(super) async fn _compute_show_code_history(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.set("show_code_history", Value::Bool(false)).await?;
        let history = recs.model("ir.actions.server.history");
        let actions = recs
            .filtered(|a| Box::pin(async move { Ok(a.get("state").await?.py_eq(&v!("code"))) }))
            .await?;
        for action in actions.iter() {
            let code = action.get("code").await?;
            let count = history
                .search_count(
                    &v!([
                        v!(["action_id", "=", action.id()?.to_value()]),
                        v!(["code", "!=", code]),
                    ]),
                    None,
                )
                .await?;
            action.set("show_code_history", Value::Bool(count > 0)).await?;
        }
        Ok(Ret::None)
    }
}

/// `_get_value_field_to_show(field_type)`: the value field matching a field
/// type (ir_actions.py:1281, the inner function of
/// `_compute_value_field_to_show`).
pub(super) fn get_value_field_to_show(field_type: &str) -> &'static str {
    match field_type {
        "one2many" | "many2many" => "x2many",
        "many2one" => "resource_ref",
        "selection" => "selection_value",
        "boolean" => "update_boolean_value",
        "html" => "html_value",
        _ => "value",
    }
}

method! {
    /// `_compute_value_field_to_show()`: which value field the form should
    /// show for the update (ir_actions.py:1280).
    pub(super) async fn _compute_value_field_to_show(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let evaluation_type = action.get("evaluation_type").await?;
            if evaluation_type.py_eq(&v!("sequence")) {
                action.set("value_field_to_show", v!("sequence_id")).await?;
                continue;
            }
            let update_field = action.recs("update_field_id").await?;
            let field_type = update_field.get("ttype").await?.to_string();
            if field_type == "properties" {
                let update_property = action.get("update_property").await?;
                if !update_property.is_truthy() {
                    action.set("value_field_to_show", null).await?;
                    // Python: `return` -- stops computing the remaining actions
                    return Ok(Ret::None);
                }
                let crud_model_name = action.get("crud_model_name").await?.to_string();
                let virtual_record = recs.model(&crud_model_name).new_record(Object::new(), None, None).await?;
                let update_field_name = update_field.get("name").await?.to_string();
                let expression = format!("{update_field_name}.{}", update_property.to_string());
                let property_def =
                    call_value(&virtual_record, "get_property_definition", &[Value::from(expression)], &Object::new()).await?;
                let property_type = property_def
                    .as_object()
                    .and_then(|definition| definition.get("type"))
                    .cloned()
                    .unwrap_or(null);
                if property_type.py_eq(&v!("selection")) {
                    action.set("value_field_to_show", v!("property_selection")).await?;
                } else {
                    action
                        .set("value_field_to_show", get_value_field_to_show(&property_type.to_string()))
                        .await?;
                }
            } else {
                action.set("value_field_to_show", get_value_field_to_show(&field_type)).await?;
            }
        }
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `_get_value_field_to_show` (ir_actions.py:1281): the mapping of the
    /// field types.
    #[test]
    fn test_get_value_field_to_show() {
        assert_eq!(get_value_field_to_show("one2many"), "x2many");
        assert_eq!(get_value_field_to_show("many2many"), "x2many");
        assert_eq!(get_value_field_to_show("many2one"), "resource_ref");
        assert_eq!(get_value_field_to_show("selection"), "selection_value");
        assert_eq!(get_value_field_to_show("boolean"), "update_boolean_value");
        assert_eq!(get_value_field_to_show("html"), "html_value");
        // everything else shows the plain value field
        assert_eq!(get_value_field_to_show("char"), "value");
        assert_eq!(get_value_field_to_show("integer"), "value");
    }

    /// `_warning_depends()` (ir_actions.py:730): the dependency list.
    #[test]
    fn test_warning_depends() {
        crate::models::ir_actions_server::fixtures::block_on(async {
        let (env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;
        let ret = recs.call("_warning_depends", &[], &Object::new()).await.unwrap();
        let Ret::Value(depends) = ret else { panic!("expected a value") };
        let expected = vec![
            v!("state"),
            v!("model_id"),
            v!("group_ids"),
            v!("parent_id"),
            v!("child_ids.warning"),
            v!("child_ids.model_id"),
            v!("child_ids.group_ids"),
            v!("update_path"),
            v!("update_field_type"),
            v!("evaluation_type"),
            v!("webhook_field_ids"),
        ];
        assert_eq!(depends.as_slice().unwrap_or(&[]).to_vec(), expected);
        let _ = env;
            })
    }


    /// `_name_depends()` (ir_actions.py:820): the dependency list.
    #[test]
    fn test_name_depends() {
        crate::models::ir_actions_server::fixtures::block_on(async {
        let (_env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;
        let ret = recs.call("_name_depends", &[], &Object::new()).await.unwrap();
        let Ret::Value(depends) = ret else { panic!("expected a value") };
        assert_eq!(depends.as_slice().unwrap_or(&[]).to_vec(), vec![v!("state"), v!("crud_model_id"), v!("resource_ref")]);
            })
    }


    /// `_get_children_domain()` (ir_actions.py:797): the legacy form of the
    /// domain; the `unquote()`d values keep their bare names (the port keeps
    /// them as strings, which only differ by the quotes).
    #[test]
    fn test_get_children_domain() {
        crate::models::ir_actions_server::fixtures::block_on(async {
        let (_env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;
        let ret = recs.call("_get_children_domain", &[], &Object::new()).await.unwrap();
        let Ret::Value(domain) = ret else { panic!("expected a value") };
        assert_eq!(
            domain,
            v!([
                "&",
                "&",
                v!(["model_id", "=", "model_id"]),
                v!(["parent_id", "=", false]),
                v!(["id", "!=", "id"]),
            ])
        );
            })
    }


    /// `_compute_allowed_states()` (ir_actions.py:785): all the values of the
    /// `state` selection, in definition order.
    #[test]
    fn test_compute_allowed_states() {
        crate::models::ir_actions_server::fixtures::block_on(async {
        let (_env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;
        let action = crate::models::ir_actions_server::fixtures::primed_action(&recs, vals! {}).await;
        action.call("_compute_allowed_states", &[], &Object::new()).await.unwrap();
        let allowed_states = action.get("allowed_states").await.unwrap();
        assert_eq!(
            allowed_states,
            v!(["object_write", "object_create", "object_copy", "code", "webhook", "multi"])
        );
            })
    }


    /// `_default_update_path()` (ir_actions.py:573): empty without
    /// `default_model_id` in the context, and the first sensible writable
    /// field of the model otherwise.
    #[test]
    fn test_default_update_path() {
        crate::models::ir_actions_server::fixtures::block_on(async {
        let (env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;
        // no default_model_id: empty string
        let ret = recs.call("_default_update_path", &[], &Object::new()).await.unwrap();
        let Ret::Value(path) = ret else { panic!("expected a value") };
        assert_eq!(path, v!(""));

        // default_model_id set: the first sensible field that is not readonly
        let recs = recs.with_context(vals! {"default_model_id": crate::models::ir_actions_server::fixtures::PARTNER_MODEL_ID});
        let ret = recs.call("_default_update_path", &[], &Object::new()).await.unwrap();
        let Ret::Value(path) = ret else { panic!("expected a value") };
        assert_eq!(path, v!("partner_id"));
        let _ = &env;

        // all the sensible fields readonly: empty string
        let env = crate::models::ir_actions_server::fixtures::primed_env(true).await;
        let class = env.registry().get_model("ir.actions.server").unwrap();
        let recs = Records::new(env.clone(), class, ());
        let recs = recs.with_context(vals! {"default_model_id": crate::models::ir_actions_server::fixtures::PARTNER_MODEL_ID});
        let ret = recs.call("_default_update_path", &[], &Object::new()).await.unwrap();
        let Ret::Value(path) = ret else { panic!("expected a value") };
        assert_eq!(path, v!(""));
            })
    }


    /// `_generate_action_name()` (ir_actions.py:805): the name per state.
    #[test]
    fn test_generate_action_name() {
        crate::models::ir_actions_server::fixtures::block_on(async {
        let (_env, recs) = crate::models::ir_actions_server::fixtures::primed_server_recs().await;

        // object_create: "Create <crud model name>"
        let action = crate::models::ir_actions_server::fixtures::primed_action(
            &recs,
            vals! {
                "state": "object_create",
                "crud_model_id": crate::models::ir_actions_server::fixtures::PARTNER_MODEL_ID,
            },
        )
        .await;
        let ret = action.call("_generate_action_name", &[], &Object::new()).await.unwrap();
        let Ret::Value(name) = ret else { panic!("expected a value") };
        assert_eq!(name, v!("Create Contact"));

        // object_write: "Update <crud model name>"
        let action = crate::models::ir_actions_server::fixtures::primed_action(
            &recs,
            vals! {
                "state": "object_write",
                "crud_model_id": crate::models::ir_actions_server::fixtures::PARTNER_MODEL_ID,
            },
        )
        .await;
        let ret = action.call("_generate_action_name", &[], &Object::new()).await.unwrap();
        let Ret::Value(name) = ret else { panic!("expected a value") };
        assert_eq!(name, v!("Update Contact"));

        // object_copy without a crud model or a resource_ref: "Duplicate ..."
        let action = crate::models::ir_actions_server::fixtures::primed_action(
            &recs,
            vals! {"state": "object_copy", "crud_model_id": null, "resource_ref": null},
        )
        .await;
        let ret = action.call("_generate_action_name", &[], &Object::new()).await.unwrap();
        let Ret::Value(name) = ret else { panic!("expected a value") };
        assert_eq!(name, v!("Duplicate ..."));

        // object_copy with a resource_ref: "Duplicate <display name>"
        let action = crate::models::ir_actions_server::fixtures::primed_action(
            &recs,
            vals! {
                "state": "object_copy",
                "crud_model_id": crate::models::ir_actions_server::fixtures::PARTNER_MODEL_ID,
                "resource_ref": "res.partner,7",
            },
        )
        .await;
        let ret = action.call("_generate_action_name", &[], &Object::new()).await.unwrap();
        let Ret::Value(name) = ret else { panic!("expected a value") };
        assert_eq!(name, v!("Duplicate TestingPartner"));

        // any other state: the selection label of the state
        let action = crate::models::ir_actions_server::fixtures::primed_action(&recs, vals! {"state": "code"}).await;
        let ret = action.call("_generate_action_name", &[], &Object::new()).await.unwrap();
        let Ret::Value(name) = ret else { panic!("expected a value") };
        assert_eq!(name, v!("Execute Code"));
            })
    }

}
