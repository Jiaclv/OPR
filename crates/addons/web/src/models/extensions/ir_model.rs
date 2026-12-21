//! Port of `odoo/addons/web/models/ir_model.py` (unit web-extensions).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldArgs;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `ir.model` extension (`models.Model`, `_inherit = "ir.model"`).
pub struct IrModel;

impl ModelDef for IrModel {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.model"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("display_name_for", display_name_for).model(),
            Method::new("_display_name_for", _display_name_for).model(),
            Method::new("_is_valid_for_model_selector", _is_valid_for_model_selector).model(),
            Method::new("get_available_models", get_available_models).model(),
            Method::new("_get_definitions", _get_definitions),
        ]
    }
}

odoo_orm::method! {
    /// `display_name_for(self, models)` (ir_model.py:11): returns the display
    /// names from provided models which the current user can access. The
    /// result is the same whether someone tries to access an inexistent model
    /// or a model they cannot access.
    ///
    /// :models list(str): list of technical model names to lookup (e.g.
    ///   `["res.partner"]`)
    /// :return: list of dicts of the form `{ "model", "display_name" }`
    ///   (e.g. `{ "model": "res_partner", "display_name": "Contact"}`)
    async fn display_name_for(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let models: Vec<String> = p.get("models", Vec::new())?;
        p.done()?;

        // Store accessible models in a temporary list in order to execute only
        // one SQL query
        let mut accessible_models: Vec<String> = Vec::new();
        let mut not_accessible_models: Vec<Value> = Vec::new();
        for model in &models {
            if is_valid_for_model_selector(recs, model).await? {
                accessible_models.push(model.clone());
            } else {
                not_accessible_models.push(v!({"display_name": model, "model": model}));
            }
        }
        let mut result = display_name_for_models(recs, &accessible_models).await?;
        result.extend(not_accessible_models);
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

odoo_orm::method! {
    /// `_display_name_for(self, models)` (ir_model.py:29).
    async fn _display_name_for(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let models: Vec<String> = p.get("models", Vec::new())?;
        p.done()?;
        let result = display_name_for_models(recs, &models).await?;
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

/// The body of `_display_name_for`: the `name`/`model` of the given models,
/// through one `search_read` as superuser.
async fn display_name_for_models(recs: &Records, models: &[String]) -> OdooResult<Vec<Value>> {
    // records = self.sudo().search_read([("model", "in", models)], ["name", "model"])
    let domain = v!([v!(["model", "in", Value::from_vec(models.to_vec())])]);
    let records = recs
        .sudo(true)
        .search_read(
            Some(&domain),
            Some(vec!["name".to_string(), "model".to_string()]),
            0,
            None,
            None,
            Object::new(),
        )
        .await?;
    // [{"display_name": model["name"], "model": model["model"]} for model in records]
    let result = records
        .as_slice()
        .unwrap_or(&[])
        .iter()
        .map(|model| {
            v!({
                "display_name": model.get("name").cloned().unwrap_or(null),
                "model": model.get("model").cloned().unwrap_or(null),
            })
        })
        .collect::<Vec<_>>();
    Ok(result)
}

odoo_orm::method! {
    /// `_is_valid_for_model_selector(self, model)` (ir_model.py:37).
    async fn _is_valid_for_model_selector(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(is_valid_for_model_selector(recs, &model).await?)))
    }
}

/// The body of `_is_valid_for_model_selector`.
async fn is_valid_for_model_selector(recs: &Records, model_name: &str) -> OdooResult<bool> {
    // model = self.env.get(model) — None when the model does not exist
    let model = recs.env().try_model(model_name).ok();
    // self.env.user._is_internal() and model is not None and model.has_access("read")
    // and not model._transient and not model._abstract
    let user_is_internal = match recs.env().user().call("_is_internal", &[], &Object::new()).await? {
        Ret::Value(value) => value.is_truthy(),
        _ => return Err(OdooError::internal("_is_internal() did not return a value")),
    };
    if !user_is_internal {
        return Ok(false);
    }
    let Some(model) = model else {
        return Ok(false);
    };
    if !model.has_access("read").await? {
        return Ok(false);
    }
    Ok(!model.class().is_transient() && !model.class().is_abstract())
}

odoo_orm::method! {
    /// `get_available_models(self)` (ir_model.py:48): return the list of
    /// models the current user has access to, with their corresponding
    /// display name.
    async fn get_available_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // accessible_models = [model for model in self.pool if self._is_valid_for_model_selector(model)]
        let mut accessible_models = Vec::new();
        for class in recs.env().registry().models() {
            if is_valid_for_model_selector(recs, &class.name).await? {
                accessible_models.push(class.name.clone());
            }
        }
        let result = display_name_for_models(recs, &accessible_models).await?;
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

odoo_orm::method! {
    /// `_get_definitions(self, model_names)` (ir_model.py:56): the model
    /// definitions (fields, inherit tree, order...) the model selector of the
    /// webclient builds its expressions from.
    async fn _get_definitions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_names: Vec<String> = p.get("model_names", Vec::new())?;
        p.done()?;

        let mut model_definitions = Object::new();
        for model_name in &model_names {
            // model = self.env[model_name]
            let model = recs.env().try_model(model_name)?;
            // get fields; relational fields are kept only if the related
            // model is in model_names
            let attributes: Vec<String> = [
                "definition_record_field", "definition_record", "aggregator", "name", "readonly",
                "related", "relation", "required", "searchable", "selection", "sortable", "store",
                "string", "tracking", "type",
            ]
            .iter()
            .map(|name| name.to_string())
            .collect();
            let fields_data = model.fields_get(None, Some(&attributes)).await?;

            // model.pool.field_inverses and model._inherit_module: read from
            // the registry structures (sync, before the awaits below)
            let registry = recs.env().registry();
            let inverses = registry.field_inverses()?;
            let inherit_module_keys: Vec<String> = {
                let metas = registry.models_meta();
                metas.get(model_name)
                    .map(|composition| composition.inherit_module.keys().cloned().collect())
                    .unwrap_or_default()
            };

            // {
            //     fname: field_data
            //     for fname, field_data in model.fields_get(attributes={...}).items()
            //     if field_data.get('selectable', True)
            //     and (not field_data.get('relation') or field_data['relation'] in model_names)
            // }
            let mut fields_data_by_fname: Vec<(String, Object)> = Vec::new();
            for (fname, field_data) in &fields_data {
                let selectable = field_data.get("selectable").map_or(true, Value::is_truthy);
                if !selectable {
                    continue;
                }
                match field_data.get("relation") {
                    Some(relation) if relation.is_truthy() => {
                        let relation = relation.as_str().unwrap_or_default().to_string();
                        if !model_names.iter().any(|name| *name == relation) {
                            continue;
                        }
                    }
                    _ => {}
                }
                fields_data_by_fname.push((fname.clone(), field_data.as_object().cloned().unwrap_or_default()));
            }
            // {
            //     fname: field_data
            //     for fname, field_data in fields_data_by_fname.items()
            //     if not field_data.get('related') or field_data['related'].split('.')[0] in fields_data_by_fname
            // }
            let roots: Vec<String> = fields_data_by_fname.iter().map(|(name, _)| name.clone()).collect();
            fields_data_by_fname.retain(|(_fname, field_data)| match field_data.get("related") {
                Some(related) if related.is_truthy() => {
                    let root = related.as_str().unwrap_or_default().split('.').next().unwrap_or_default();
                    roots.iter().any(|name| name == root)
                }
                _ => true,
            });

            let mut fields_result = Object::new();
            for (fname, mut field_data) in fields_data_by_fname {
                // if fname in model._fields
                if let Some(field) = model.class().field(&fname) {
                    // inverse_fields = [field for field in model.pool.field_inverses[model._fields[fname]]
                    //     if field.model_name in model_names
                    //     and model.env[field.model_name].has_field_access(field, 'read')]
                    let field_key = odoo_orm::fields::field_key(model_name, &fname);
                    let mut inverse_fname_by_model_name = Object::new();
                    for inverse_key in inverses.get(&field_key) {
                        let (inverse_model_name, inverse_fname) = inverse_key;
                        if !model_names.iter().any(|name| name == inverse_model_name) {
                            continue;
                        }
                        let Ok(inverse_model) = recs.env().try_model(inverse_model_name) else {
                            continue;
                        };
                        let Some(inverse_field) = inverse_model.class().field(inverse_fname) else {
                            continue;
                        };
                        if inverse_model.has_field_access(inverse_field, "read").await? {
                            inverse_fname_by_model_name
                                .insert(inverse_model_name.clone(), Value::from(inverse_fname.as_str()));
                        }
                    }
                    if !inverse_fname_by_model_name.is_empty() {
                        field_data.insert(
                            "inverse_fname_by_model_name".to_string(),
                            Value::Object(inverse_fname_by_model_name),
                        );
                    }
                    if field_data.get("type").and_then(Value::as_str) == Some("many2one_reference") {
                        // field_data['model_name_ref_fname'] = model._fields[fname].model_field
                        if let FieldArgs::Many2oneReference { model_field } = &field.args {
                            field_data.insert(
                                "model_name_ref_fname".to_string(),
                                model_field.clone().map(Value::from).unwrap_or(null),
                            );
                        }
                    }
                }
                fields_result.insert(fname, Value::Object(field_data));
            }

            // model_definitions[model_name] = {
            //     'description': model._description,
            //     'fields': fields_data_by_fname,
            //     'inherit': [model_name for model_name in model._inherit_module if model_name in model_names],
            //     'order': model._order,
            //     'parent_name': model._parent_name,
            //     'rec_name': model._rec_name,
            // }
            let inherit: Vec<Value> = inherit_module_keys
                .iter()
                .filter(|parent| model_names.contains(parent))
                .map(|parent| Value::from(parent.as_str()))
                .collect();
            let class = model.class();
            let definition = v!({
                "description": class.description(),
                "fields": Value::Object(fields_result),
                "inherit": Value::from_vec(inherit),
                "order": class.order(),
                "parent_name": class.parent_name(),
                "rec_name": class.rec_name().map(Value::from).unwrap_or(null),
            });
            model_definitions.insert(model_name.clone(), definition);
        }
        Ok(Ret::Value(Value::Object(model_definitions)))
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrModel)]
}
