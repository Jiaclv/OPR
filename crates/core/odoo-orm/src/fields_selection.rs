//! Port of `odoo/orm/fields_selection.py` (unit: orm-fields-1).
//!
//! The class `Selection`. There is no subclassing in the port: each Python
//! class method becomes a free function taking the [`FieldDef`] as first
//! argument (`self`). Python keeps the resolved selection in the `_selection`
//! dict, computed by `_setup_attrs__` from the `selection` parameter and the
//! `selection_add` extensions; in the port, the `SelectionSpec::Static` list
//! of [`FieldArgs::Selection`] holds the merged selection (the registry
//! composition applies `selection_add` through
//! [`selection_apply_selection_add`], unit orm-registry), and a method
//! selection is resolved on demand (Python: `_selection is None` for those,
//! which disables the conversion validation).
//!
//! Value conventions: the cache format holds `Value::Null` where Python
//! holds `None`; the record/read formats hold `Value::Bool(false)` where
//! Python holds `False`.

use odoo::prelude::*;

use crate::fields::{FieldArgs, FieldDef, SelectionSpec};
use crate::method::Ret;
use crate::records::Records;

/// Whether the field has a static selection (Python: `self._selection is not
/// None`, i.e. the selection was given as a list of pairs).
fn selection_static_pairs(field: &FieldDef) -> Option<&Vec<(String, String)>> {
    match &field.args {
        FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => Some(pairs),
        _ => None,
    }
}

/// `Selection.setup_nonrelated(model)` assertion (fields_selection.py:76):
/// the selection attribute is mandatory except for related or extended
/// fields. The port's field setup is `FieldDef::setup_attrs` plus the
/// registry composition (unit orm-registry), which may call this.
pub fn selection_assert_selection(field: &FieldDef) -> OdooResult<()> {
    let has_selection = matches!(&field.args, FieldArgs::Selection { selection: Some(_), .. });
    if has_selection || field.related.is_some() {
        return Ok(());
    }
    Err(OdooError::internal(format!("Field {} without selection", field.display_name())))
}

/// The `selection_add` extension of `Selection._setup_attrs__`
/// (fields_selection.py:123-174): insert the new values in an order
/// consistent with the current selection and the extension, and merge the
/// `ondelete` policies. Python walks the base fields in `_setup_attrs__`;
/// the port's registry composition calls this once per override, in override
/// order, on the field being composed.
///
/// `selection_add`: the extension pairs (`(value, label)` or `(value,)`,
/// where a missing label keeps the current one); `ondelete`: the
/// `{value: policy}` of the overriding definition.
pub fn selection_apply_selection_add(
    field: &mut FieldDef,
    selection_add: &[(String, Option<String>)],
    ondelete: &[(String, String)],
) -> OdooResult<()> {
    let pairs = match &field.args {
        FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => pairs.clone(),
        _ => {
            return Err(OdooError::internal(format!(
                "{}: selection_add must extend a static selection",
                field.display_name()
            )))
        }
    };
    let values: Vec<String> = pairs.iter().map(|(value, _label)| value.clone()).collect();

    // values_add = {kv[0]: (kv[1] if len(kv) > 1 else values[kv[0]]) for kv in selection_add}
    let mut values_add: Vec<(String, String)> = Vec::new();
    for (value, label) in selection_add {
        let label = match label {
            Some(label) => label.clone(),
            None => pairs
                .iter()
                .find(|(existing, _)| existing == value)
                .map(|(_existing, label)| label.clone())
                .ok_or_else(|| {
                    OdooError::internal(format!(
                        "{}: selection_add value {value:?} must appear in the overridden selection",
                        field.display_name()
                    ))
                })?,
        };
        values_add.push((value.clone(), label));
    }

    let mut ondelete: Vec<(String, String)> = ondelete.to_vec();
    let new_values: Vec<String> =
        values_add.iter().map(|(value, _)| value.clone()).filter(|value| !values.contains(value)).collect();
    for key in &new_values {
        if !ondelete.iter().any(|(existing, _)| existing == key) {
            ondelete.push((key.clone(), "set null".to_string()));
        }
    }
    if field.required == Some(true) && !new_values.is_empty() && ondelete.iter().any(|(_k, policy)| policy == "set null") {
        return Err(OdooError::internal(format!(
            "{}: required selection fields must define an ondelete policy that implements the proper cleanup of the \
             corresponding records upon module uninstallation. Please use one or more of the following policies: \
             'set default' (if the field has a default defined), 'cascade', or a single-argument callable where the \
             argument is the recordset containing the specified option.",
            field.display_name()
        )));
    }

    // check ondelete values
    for (key, val) in &ondelete {
        if val == "set null" || val == "cascade" {
            continue;
        }
        if val == "set default" {
            if field.default.is_none() {
                return Err(OdooError::internal(format!(
                    "{}: ondelete policy of type 'set default' is invalid for this field as it does not define a \
                     default! Either define one in the base field, or change the chosen ondelete policy",
                    field.display_name()
                )));
            }
        } else if let Some(value) = val.strip_prefix("set ") {
            if !values.iter().any(|existing| existing == value) {
                return Err(OdooError::internal(format!(
                    "{}: ondelete policy of type 'set %' must be either 'set null', 'set default', or 'set value' \
                     where value is a valid selection value.",
                    field.display_name()
                )));
            }
        } else {
            return Err(OdooError::internal(format!(
                "{}: ondelete policy {val:?} for selection value {key:?} is not a valid ondelete policy, please \
                 choose one of 'set null', 'set default', 'set [value]', 'cascade' or a callable",
                field.display_name()
            )));
        }
    }

    // values = {key: values_add[key] if key in values_add else values[key]
    //           for key in merge_sequences(values, values_add)}
    let add_keys: Vec<String> = values_add.iter().map(|(value, _)| value.clone()).collect();
    let merged_keys = odoo_tools::misc::merge_sequences(&[values, add_keys]);
    let mut merged: Vec<(String, String)> = Vec::with_capacity(merged_keys.len());
    for key in merged_keys {
        let label = values_add
            .iter()
            .find(|(value, _)| *value == key)
            .or_else(|| pairs.iter().find(|(value, _)| *value == key))
            .map(|(_value, label)| label.clone())
            .ok_or_else(|| OdooError::internal(format!("{}: selection value {key:?} is not defined", field.display_name())))?;
        merged.push((key, label));
    }

    // store the merged selection and ondelete back into the field args
    if let FieldArgs::Selection { selection, ondelete: ondelete_slot, .. } = &mut field.args {
        *selection = Some(SelectionSpec::Static(merged));
        let mut merged_ondelete: Vec<(String, String)> = ondelete_slot.clone().unwrap_or_default();
        for (key, policy) in ondelete {
            if let Some(existing) = merged_ondelete.iter_mut().find(|(existing, _)| existing.as_str() == key.as_str()) {
                existing.1 = policy.clone();
            } else {
                merged_ondelete.push((key.clone(), policy.clone()));
            }
        }
        *ondelete_slot = Some(merged_ondelete);
    }
    Ok(())
}

/// `Selection._description_selection(env)`: return the selection list (pairs
/// `(value, label)`); labels are translated according to the context
/// language.
pub async fn selection_description_selection(field: &FieldDef, recs: &Records) -> OdooResult<Vec<(String, String)>> {
    match &field.args {
        FieldArgs::Selection { selection: Some(SelectionSpec::Method(name)), .. } => {
            let selection = determine_selection(field, recs, name).await?;
            Ok(selection
                .into_iter()
                .map(|(key, label)| (python_str(&key), python_str(&label)))
                .collect())
        }
        FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => {
            // Python fetches the translations from
            // `env['ir.model.fields'].get_field_selection(model, field)`
            let translations = recs
                .env()
                .model("ir.model.fields")
                .call(
                    "get_field_selection",
                    &[Value::Str(field.model_name.clone()), Value::Str(field.name.clone())],
                    &Object::new(),
                )
                .await?;
            let translations = match translations {
                Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
                _ => Object::new(),
            };
            Ok(pairs
                .iter()
                .map(|(key, label)| {
                    let label = translations.get(key).and_then(Value::as_str).unwrap_or(label);
                    (key.clone(), label.to_string())
                })
                .collect())
        }
        _ => Err(OdooError::internal(format!("Field {} without selection", field.display_name()))),
    }
}

/// Python `str(value)` on a dynamic value.
fn python_str(value: &Value) -> String {
    value.to_string()
}

/// Python `determine(selection, env[self.model_name])`: call the selection
/// method on the model and parse its `(value, label)` pairs.
async fn determine_selection(field: &FieldDef, recs: &Records, name: &str) -> OdooResult<Vec<(Value, Value)>> {
    let result = recs.call(name, &[], &Object::new()).await?;
    let value = match result {
        Ret::Value(value) => value,
        Ret::Records(_) | Ret::None => {
            return Err(OdooError::internal(format!(
                "selection method {name:?} of field {} did not return a selection list",
                field.display_name()
            )))
        }
    };
    let items = value.as_slice().ok_or_else(|| {
        OdooError::internal(format!("selection method {name:?} of field {} did not return a list", field.display_name()))
    })?;
    items
        .iter()
        .map(|item| {
            let pair = item.as_slice().ok_or_else(|| {
                OdooError::internal(format!(
                    "selection method {name:?} returned {}, expected (value, label)",
                    item.py_repr()
                ))
            })?;
            let value = pair.first().cloned().unwrap_or(Value::Null);
            let label = pair.get(1).cloned().unwrap_or(Value::Null);
            Ok((value, label))
        })
        .collect()
}

/// `Selection._default_group_expand(records, groups, domain)`: return a group
/// per selection option, in definition order.
pub async fn selection_default_group_expand(field: &FieldDef, recs: &Records) -> OdooResult<Vec<String>> {
    selection_get_values(field, recs).await
}

/// `Selection.get_values(env)`: return a list of the possible values.
pub async fn selection_get_values(field: &FieldDef, recs: &Records) -> OdooResult<Vec<String>> {
    match &field.args {
        FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => {
            Ok(pairs.iter().map(|(value, _label)| value.clone()).collect())
        }
        FieldArgs::Selection { selection: Some(SelectionSpec::Method(name)), .. } => {
            // Python: `determine(selection, env[self.model_name].with_context(lang=None))`
            let mut context = Object::new();
            context.insert("lang".into(), Value::Null);
            let untrans_recs = recs.with_context(context);
            let selection = determine_selection(field, &untrans_recs, name).await?;
            Ok(selection.into_iter().map(|(value, _label)| python_str(&value)).collect())
        }
        _ => Err(OdooError::internal(format!("Field {} without selection", field.display_name()))),
    }
}

/// `Selection.convert_to_column(value, record, values=None, validate=True)`.
pub async fn selection_convert_to_column(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    selection_convert_to_cache(field, value, recs, validate).await
}

/// `Selection.convert_to_cache(value, records, validate=True)`.
pub async fn selection_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    let _ = recs;
    if value.is_null() || matches!(value, Value::Bool(false)) {
        return Ok(Value::Null);
    }
    // Python: `if self.validate and validate and self._selection is not None
    // and str(value) not in self._selection` — a method selection has no
    // `_selection` dict and is not validated here.
    let field_validate = field.validate.unwrap_or(true);
    if field_validate && validate {
        if let Some(pairs) = selection_static_pairs(field) {
            let string_value = python_str(value);
            if !pairs.iter().any(|(candidate, _label)| candidate == &string_value) {
                return Err(OdooError::internal(format!(
                    "Wrong value for {}: {}",
                    field.display_name(),
                    value.py_repr()
                )));
            }
        }
    }
    Ok(Value::Str(python_str(value)))
}

/// `Selection.convert_to_export(value, record)`: the label of the value, or
/// the value itself, or `''`.
pub async fn selection_convert_to_export(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    for item in selection_description_selection(field, recs).await? {
        if item.0 == python_str(value) {
            return Ok(Value::Str(item.1));
        }
    }
    if value.is_truthy() {
        Ok(value.clone())
    } else {
        Ok(Value::Str(String::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::Domain;
    use crate::environments::Environment;
    use crate::fields::{determine_group_expand, ExpandedGroups, GroupExpandFn, GroupValues, TrackingSpec};
    use crate::identifiers::Id;
    use crate::method::{Method, Ret};
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    fn test_recs() -> Records {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        let mut state = FieldDef::selection(
            "state",
            SelectionSpec::Static(vec![("draft".into(), "Draft".into()), ("posted".into(), "Posted".into())]),
        );
        state.setup_attrs("res.partner", "state");
        class.fields.insert("state".into(), state);
        registry.set_model("res.partner", Arc::new(class));
        let registry = Arc::new(registry);
        let env = Environment::detached(registry.clone());
        let class = env.registry().get_model("res.partner").expect("model registered");
        Records::new(env, class, vec![1_i64])
    }

    #[tokio::test]
    async fn test_selection_convert_to_cache() {
        let recs = test_recs();
        let field = recs.class().field("state").expect("state field").clone();
        // valid values become strings; falsy values become None
        assert_eq!(selection_convert_to_cache(&field, &v!("draft"), &recs, true).await.unwrap(), Value::Str("draft".into()));
        assert_eq!(selection_convert_to_cache(&field, &null, &recs, true).await.unwrap(), null);
        assert_eq!(selection_convert_to_cache(&field, &v!(false), &recs, true).await.unwrap(), null);
        // wrong values raise, like Python's ValueError
        let err = selection_convert_to_cache(&field, &v!("wrong"), &recs, true).await.unwrap_err();
        assert!(err.to_string().contains("Wrong value for"), "{err}");
        // no validation without `validate`
        assert_eq!(selection_convert_to_cache(&field, &v!("wrong"), &recs, false).await.unwrap(), Value::Str("wrong".into()));
        // a non-string value is stringified like Python's str()
        let err = selection_convert_to_cache(&field, &Value::Int(1), &recs, true).await.unwrap_err();
        assert!(err.to_string().contains("Wrong value for res.partner.state: 1"), "{err}");
        // a field with validate=False passes anything
        let lax = FieldDef::selection("state", SelectionSpec::Static(vec![("1".into(), "One".into())])).validate(false);
        assert_eq!(selection_convert_to_cache(&lax, &Value::Int(1), &recs, true).await.unwrap(), Value::Str("1".into()));
    }

    #[tokio::test]
    async fn test_selection_convert_to_column() {
        let recs = test_recs();
        let field = recs.class().field("state").expect("state field").clone();
        assert_eq!(selection_convert_to_column(&field, &v!("draft"), &recs, true).await.unwrap(), Value::Str("draft".into()));
        assert_eq!(selection_convert_to_column(&field, &null, &recs, true).await.unwrap(), null);
    }

    #[tokio::test]
    async fn test_selection_get_values_and_assert() {
        let recs = test_recs();
        let field = recs.class().field("state").expect("state field").clone();
        assert_eq!(selection_get_values(&field, &recs).await.unwrap(), vec!["draft".to_string(), "posted".to_string()]);
        // the setup assertion: a selection is required on non-related fields
        assert!(selection_assert_selection(&field).is_ok());
        let broken = FieldDef::selection("other", SelectionSpec::Static(vec![]));
        let broken = {
            let mut f = broken;
            f.args = FieldArgs::Selection { selection: None, selection_add: None, order_by_key: None, validate: None, ondelete: None };
            f
        };
        assert!(selection_assert_selection(&broken).is_err());
        // a related field needs no selection
        let mut related = broken;
        related.related = Some("state".to_string());
        assert!(selection_assert_selection(&related).is_ok());
    }

    crate::method! {
        /// `_expand_stages(groups, domain)`: the method form of a
        /// `group_expand`, through the calling convention — `groups` is the
        /// list of the ids found, the result the ids of all the groups.
        async fn expand_stages(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let found = Vec::<Value>::from_value(&args[0])?;
            let mut all = vec![v!(3), v!(1), v!(2)];
            for id in found {
                if !all.contains(&id) {
                    all.push(id);
                }
            }
            Ok(Ret::Value(Value::from_vec(all)))
        }
    }

    /// `res.partner` with a group-expandable selection `state` and a
    /// group-expandable many2one `stage_id` on `x.stage`.
    fn group_expand_recs() -> Records {
        let mut registry = Registry::init("group_expand_db", Vec::new());
        let mut stage = ModelClass::new("x.stage", ModelMeta::new("x.stage"));
        stage.fields.insert("id".into(), FieldDef::id());
        stage.fields.insert("name".into(), FieldDef::char("name"));
        registry.set_model("x.stage", Arc::new(stage));

        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut name = FieldDef::char("name");
        name.setup_attrs("res.partner", "name");
        class.fields.insert("name".into(), name);
        let mut state = FieldDef::selection(
            "state",
            SelectionSpec::Static(vec![("draft".into(), "Draft".into()), ("posted".into(), "Posted".into())]),
        )
        .group_expand(true);
        state.setup_attrs("res.partner", "state");
        class.fields.insert("state".into(), state);
        let mut stage_id = FieldDef::many2one("stage_id", "x.stage").group_expand("_expand_stages");
        stage_id.setup_attrs("res.partner", "stage_id");
        class.fields.insert("stage_id".into(), stage_id);
        class.methods.insert(
            "_expand_stages".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_expand_stages", expand_stages)])),
        );
        registry.set_model("res.partner", Arc::new(class));
        Environment::detached(Arc::new(registry)).model("res.partner")
    }

    fn group_ids(groups: &Records) -> Vec<Option<i64>> {
        groups.ids().iter().map(Id::as_i64).collect()
    }

    #[test]
    fn test_tracking_parameter() {
        // the default: not tracked (mail_track_mixin.py:210)
        assert!(!FieldDef::char("name").has_tracking());
        // `tracking=True` tracks with the default sequence, an integer gives it
        assert!(FieldDef::char("name").tracking(true).has_tracking());
        assert_eq!(FieldDef::char("name").tracking(true).tracking, Some(TrackingSpec::Tracked));
        assert_eq!(FieldDef::char("name").tracking(3).tracking, Some(TrackingSpec::Sequence(3)));
        assert!(FieldDef::char("name").tracking(3).has_tracking());
        // an extension can switch the tracking off
        assert!(!FieldDef::char("name").tracking(false).has_tracking());
        // 'tracking' is a valid field parameter (mail.track.mixin extends
        // `_valid_field_parameter`, mail_track_mixin.py:41)
        assert!(FieldDef::char("name").valid_field_parameter("tracking"));
        // the merge of field overrides carries it
        let merged = crate::model_classes::merge_field_defs(&[
            FieldDef::char("name").tracking(true),
            FieldDef::char("name").string("Name"),
        ]);
        assert!(merged.has_tracking());
        let merged =
            crate::model_classes::merge_field_defs(&[FieldDef::char("name").tracking(true), FieldDef::char("name").tracking(false)]);
        assert!(!merged.has_tracking());
    }

    #[tokio::test]
    async fn test_group_expand_selection_default() {
        let recs = group_expand_recs();
        let state = recs.class().get_field("state").unwrap().clone();
        let name = recs.class().get_field("name").unwrap().clone();
        assert!(state.has_group_expand());
        assert!(!name.has_group_expand());
        assert!(!FieldDef::char("name").group_expand(false).has_group_expand());
        let domain = Domain::new(&v!([])).unwrap();
        // `group_expand=True`: a group per selection option, in definition order
        let expanded =
            determine_group_expand(&state, &recs, GroupValues::Values(vec![v!("draft")]), &domain).await.unwrap();
        let ExpandedGroups::Values(values) = expanded else { panic!("values expected") };
        assert_eq!(values, vec![v!("draft"), v!("posted")]);
        // a field without group_expand raises
        assert!(determine_group_expand(&name, &recs, GroupValues::Values(vec![]), &domain).await.is_err());
    }

    #[tokio::test]
    async fn test_group_expand_method_and_closure() {
        let recs = group_expand_recs();
        let stage_id = recs.class().get_field("stage_id").unwrap().clone();
        assert!(stage_id.has_group_expand());
        let domain = Domain::new(&v!([])).unwrap();
        let stage = recs.model("x.stage");
        // the method form: the ids found travel, the ids of all the groups come back
        let expanded =
            determine_group_expand(&stage_id, &recs, GroupValues::Records(stage.browse(vec![2_i64])), &domain)
                .await
                .unwrap();
        let ExpandedGroups::Records(groups) = expanded else { panic!("records expected") };
        assert_eq!(groups.model_name(), "x.stage");
        assert_eq!(group_ids(&groups), vec![Some(3), Some(1), Some(2)]);
        let expanded =
            determine_group_expand(&stage_id, &recs, GroupValues::Records(stage.browse(vec![7_i64])), &domain)
                .await
                .unwrap();
        let ExpandedGroups::Records(groups) = expanded else { panic!("records expected") };
        assert_eq!(group_ids(&groups), vec![Some(3), Some(1), Some(2), Some(7)]);

        // the closure form receives the groups themselves
        let closure: GroupExpandFn = Arc::new(|_recs, values, _domain| {
            Box::pin(async move {
                let GroupValues::Records(groups) = values else { panic!("records expected") };
                Ok(ExpandedGroups::Records(groups))
            })
        });
        let mut field = stage_id.clone();
        field.group_expand = Some(closure.into());
        let expanded =
            determine_group_expand(&field, &recs, GroupValues::Records(stage.browse(vec![5_i64, 9_i64])), &domain)
                .await
                .unwrap();
        let ExpandedGroups::Records(groups) = expanded else { panic!("records expected") };
        assert_eq!(group_ids(&groups), vec![Some(5), Some(9)]);
    }

    #[tokio::test]
    async fn test_selection_apply_selection_add() {
        // selection = [('a', 'A'), ('b', 'B')]; selection_add = [('c', 'C'), ('b',)]
        // > result = [('a', 'A'), ('c', 'C'), ('b', 'B')]
        let mut field =
            FieldDef::selection("state", SelectionSpec::Static(vec![("a".into(), "A".into()), ("b".into(), "B".into())]));
        field.setup_attrs("res.partner", "state");
        selection_apply_selection_add(&mut field, &[("c".into(), Some("C".into())), ("b".into(), None)], &[])
            .expect("selection_add applied");
        let pairs = match &field.args {
            FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => pairs.clone(),
            _ => panic!("expected a static selection"),
        };
        assert_eq!(pairs, vec![("a".into(), "A".into()), ("c".into(), "C".into()), ("b".into(), "B".into())]);
        // the ondelete of new values defaults to 'set null'
        let ondelete = match &field.args {
            FieldArgs::Selection { ondelete, .. } => ondelete.clone().unwrap_or_default(),
            _ => panic!("expected ondelete"),
        };
        assert_eq!(ondelete, vec![("c".to_string(), "set null".to_string())]);
        // an ondelete policy 'set X' must reference a valid selection value
        let mut field2 = FieldDef::selection("state", SelectionSpec::Static(vec![("a".into(), "A".into())]));
        field2.setup_attrs("res.partner", "state");
        let err = selection_apply_selection_add(&mut field2, &[("b".into(), Some("B".into()))], &[("b".into(), "set nope".into())])
            .unwrap_err();
        assert!(err.to_string().contains("ondelete policy of type 'set %'"), "{err}");
        // an unknown ondelete policy is refused
        let err = selection_apply_selection_add(&mut field2, &[("b".into(), Some("B".into()))], &[("b".into(), "nonsense".into())])
            .unwrap_err();
        assert!(err.to_string().contains("not a valid ondelete policy"), "{err}");
        // 'set default' requires a default on the field
        let err = selection_apply_selection_add(&mut field2, &[("b".into(), Some("B".into()))], &[("b".into(), "set default".into())])
            .unwrap_err();
        assert!(err.to_string().contains("set default"), "{err}");
        let mut field3 = FieldDef::selection("state", SelectionSpec::Static(vec![("a".into(), "A".into())])).default(v!("a"));
        field3.setup_attrs("res.partner", "state");
        selection_apply_selection_add(&mut field3, &[("b".into(), Some("B".into()))], &[("b".into(), "set default".into())])
            .expect("set default is valid with a default");
        // values added by selection_add on a required field cannot use 'set null'
        let mut field4 = FieldDef::selection("state", SelectionSpec::Static(vec![("a".into(), "A".into())])).required(true);
        field4.setup_attrs("res.partner", "state");
        let err = selection_apply_selection_add(&mut field4, &[("b".into(), Some("B".into()))], &[]).unwrap_err();
        assert!(err.to_string().contains("required selection fields"), "{err}");
        // selection_add with a value missing from the base selection
        let mut field5 = FieldDef::selection("state", SelectionSpec::Static(vec![("a".into(), "A".into())]));
        field5.setup_attrs("res.partner", "state");
        let err = selection_apply_selection_add(&mut field5, &[("z".into(), None)], &[]).unwrap_err();
        assert!(err.to_string().contains("must appear in the overridden selection"), "{err}");
    }
}
