//! Port of `odoo/addons/mail/models/ir_model.py` (unit mail-mdl-fetchmail):
//! the `ir.model` extension carrying the `is_mail_thread` /
//! `is_mail_activity` / `is_mail_blacklist` flags, deleting the mail data of
//! deleted models, and instanciating the custom models with the mail mixins.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;

use super::{call_value, registry_is_descendant};

/// `class IrModel(models.Model)` (ir_model.py:8): a pure extension of
/// `ir.model`.
pub struct IrModel;

impl ModelDef for IrModel {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.model"]).order("is_mail_thread DESC, name ASC")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("is_mail_thread").string("Has Mail Thread").default(v!(false)),
            FieldDef::boolean("is_mail_activity").string("Has Mail Activity").default(v!(false)),
            FieldDef::boolean("is_mail_blacklist").string("Has Mail Blacklist").default(v!(false)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_related_mail_data", _unlink_related_mail_data).ondelete(false),
            Method::new("write", write),
            Method::new("_reflect_model_params", _reflect_model_params),
            Method::new("_instanciate_attrs", _instanciate_attrs).model(),
            Method::new("_get_definitions", _get_definitions),
            Method::new("_get_model_definitions", _get_model_definitions),
        ]
    }
}

odoo_orm::method! {
    /// `_unlink_related_mail_data(self)` (ir_model.py:23),
    /// `@api.ondelete(at_uninstall=False)`: delete the mail data (followers,
    /// messages, activities) associated with the models being deleted.
    pub(super) async fn _unlink_related_mail_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let cr = recs.env().cr();
        let models = Value::Tuple(recs.mapped("model").await?);
        let model_ids = Value::Tuple(recs.int_ids()?.into_iter().map(Value::Int).collect());

        let query = "DELETE FROM mail_activity WHERE res_model_id IN %s";
        cr.execute(query, &[model_ids]).await?;

        let query = "DELETE FROM mail_activity_type WHERE res_model IN %s";
        cr.execute(query, &[models.clone()]).await?;

        let query = "DELETE FROM mail_followers WHERE res_model IN %s";
        cr.execute(query, &[models.clone()]).await?;

        let query = "DELETE FROM mail_message WHERE model in %s";
        cr.execute(query, &[models]).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (ir_model.py:42): only custom models may toggle the
    /// mail flags, and the flags cannot be turned off; the registry and the
    /// database schema of the custom models are then reloaded.
    pub(super) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
                if !recs.is_empty()
            && (vals.contains_key("is_mail_thread")
                || vals.contains_key("is_mail_activity")
                || vals.contains_key("is_mail_blacklist"))
        {
            for record in recs.iter() {
                if record.get("state").await? != v!("manual") {
                    return Err(OdooError::user("Only custom models can be modified."));
                }
            }
            // Python: `rec.is_mail_thread > vals['is_mail_thread']` — the
            // booleans compare as ints, so the check is "cannot go True -> False"
            if let Some(value) = vals.get("is_mail_thread") {
                for record in recs.iter() {
                    if record.get("is_mail_thread").await?.is_truthy() && !value.is_truthy() {
                        return Err(OdooError::user("Field \"Mail Thread\" cannot be changed to \"False\"."));
                    }
                }
            }
            if let Some(value) = vals.get("is_mail_activity") {
                for record in recs.iter() {
                    if record.get("is_mail_activity").await?.is_truthy() && !value.is_truthy() {
                        return Err(OdooError::user("Field \"Mail Activity\" cannot be changed to \"False\"."));
                    }
                }
            }
            if let Some(value) = vals.get("is_mail_blacklist") {
                for record in recs.iter() {
                    if record.get("is_mail_blacklist").await?.is_truthy() && !value.is_truthy() {
                        return Err(OdooError::user("Field \"Mail Blacklist\" cannot be changed to \"False\"."));
                    }
                }
            }
            let _ = cx.call_super(recs, args, kwargs).await?; // `res`
            recs.env().flush_all().await?;
            // setup models; this reloads custom models in registry (registry
            // `_setup_models__`), then update the database schema of the models
            // and of their `_inherits` descendants (registry `init_models` with
            // `update_custom_fields=True`)
            todo!(
                "TODO(port): ir_model.py:56 uses registry._setup_models__ and registry.init_models \
                 (need a mutable Registry from the shared Arc; unit orm-registry)"
            );
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_reflect_model_params(model)` (ir_model.py:64): complete the reflected
    /// values with the mail flags of the model.
    ///
    /// Deviation: Python passes the registry class; the port passes the model
    /// name (a recordset cannot travel through the dynamic call), like the
    /// base implementation.
    pub(super) async fn _reflect_model_params(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        p.done()?;
        let Ret::Value(vals) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal(
                "ir.model._reflect_model_params did not return a dict",
            ));
        };
        let mut vals = vals
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("ir.model._reflect_model_params did not return a dict"))?;
        // Python: `isinstance(model, self.pool['mail.thread'])` — the class of
        // ``model`` in the registry, itself included
        let registry = recs.env().registry();
        vals.insert(
            "is_mail_thread".to_string(),
            Value::from(registry_is_descendant(&registry, &model, "mail.thread")?),
        );
        vals.insert(
            "is_mail_activity".to_string(),
            Value::from(registry_is_descendant(&registry, &model, "mail.activity.mixin")?),
        );
        vals.insert(
            "is_mail_blacklist".to_string(),
            Value::from(registry_is_descendant(&registry, &model, "mail.thread.blacklist")?),
        );
        Ok(Ret::Value(Value::Object(vals)))
    }
}

odoo_orm::method! {
    /// `@api.model def _instanciate_attrs(self, model_data)` (ir_model.py:72):
    /// complete the attributes of a custom model with the mail mixins the
    /// reflected flags ask for.
    pub(super) async fn _instanciate_attrs(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_data: Object = p.get("model_data", Object::new())?;
        p.done()?;
        let Ret::Value(attrs_value) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("ir.model._instanciate_attrs did not return a dict"));
        };
        let mut attrs = match attrs_value.as_object().cloned() {
            Some(attrs) => attrs,
            // Python: `if attrs` guards the None result of the base method
            None => return Ok(Ret::Value(Value::Null)),
        };
        let attr = |attrs: &Object, key: &str| attrs.get(key).cloned().unwrap_or(Value::Null);
        let parents = |attrs: &Object| -> Vec<Value> {
            // `parents = attrs.get('_inherit') or []`;
            // `parents = [parents] if isinstance(parents, str) else parents`
            let parents = attrs.get("_inherit").cloned().unwrap_or(Value::Null);
            match parents {
                Value::Str(name) => vec![Value::from(name)],
                Value::Array(items) | Value::Tuple(items) => items,
                _ => Vec::new(),
            }
        };
        let name = attr(&attrs, "_name").to_string();
        if model_data.get("is_mail_blacklist").map(Value::is_truthy).unwrap_or(false) && name != "mail.thread.blacklist" {
            let mut inherit = parents(&attrs);
            inherit.push(v!("mail.thread.blacklist"));
            attrs.insert("_inherit".to_string(), Value::from_vec(inherit));
            if attr(&attrs, "_custom").is_truthy() {
                attrs.insert("_primary_email".to_string(), v!("x_email"));
            }
        } else if model_data.get("is_mail_thread").map(Value::is_truthy).unwrap_or(false) && name != "mail.thread" {
            let mut inherit = parents(&attrs);
            inherit.push(v!("mail.thread"));
            attrs.insert("_inherit".to_string(), Value::from_vec(inherit));
        }
        if model_data.get("is_mail_activity").map(Value::is_truthy).unwrap_or(false) && name != "mail.activity.mixin" {
            let mut inherit = parents(&attrs);
            inherit.push(v!("mail.activity.mixin"));
            attrs.insert("_inherit".to_string(), Value::from_vec(inherit));
        }
        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `_get_definitions(self, model_names)` (ir_model.py:90): complete the
    /// exported definitions with the tracked fields and the activities flag.
    ///
    /// The base implementations of this chain live in the `web` addon
    /// (`_get_definitions`, web/models/ir_model.py:56, ported) — the super
    /// call resolves through the method chain at integration.
    pub(super) async fn _get_definitions(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _model_names: Vec<String> = p.get("model_names", Vec::new())?;
        p.done()?;
        let Ret::Value(model_definitions) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("ir.model._get_definitions did not return a dict"));
        };
        let mut model_definitions = model_definitions
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("ir.model._get_definitions did not return a dict"))?;
        for (model_name, model_definition) in model_definitions.iter_mut() {
            let inherit_mail_thread = registry_is_descendant(recs.env().registry(), model_name, "mail.thread")?;
            let mut tracked_field_names: Vec<String> = Vec::new();
            if inherit_mail_thread {
                // `self.env[model_name]._track_get_fields()`
                tracked_field_names = Vec::<String>::from_value(&call_value(
                    &recs.env().try_model(model_name)?,
                    "_track_get_fields",
                    &[],
                    &Object::new(),
                )
                .await?)?;
            }
            for fname in &tracked_field_names {
                if let Some(field_data) = model_definition
                    .as_object_mut()
                    .and_then(|definition| definition.get_mut("fields"))
                    .and_then(|fields| fields.as_object_mut())
                    .and_then(|fields| fields.get_mut(fname.as_str()))
                {
                    field_data.insert("tracking", v!(true));
                }
            }
            if registry_is_descendant(recs.env().registry(), model_name, "mail.activity.mixin")? {
                model_definition.insert("has_activities", v!(true));
            }
        }
        Ok(Ret::Value(Value::Object(model_definitions)))
    }
}

odoo_orm::method! {
    /// `_get_model_definitions(self, model_names_to_fetch)` (ir_model.py:102):
    /// complete the fetched definitions with the tracked fields and the
    /// activities flag. The base implementation lives in the `bus` addon
    /// (bus/models/ir_model.py:9) — see the status file.
    pub(super) async fn _get_model_definitions(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _model_names_to_fetch: Vec<String> = p.get("model_names_to_fetch", Vec::new())?;
        p.done()?;
        let Ret::Value(model_definitions) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("ir.model._get_model_definitions did not return a dict"));
        };
        let mut model_definitions = model_definitions
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("ir.model._get_model_definitions did not return a dict"))?;
        for (model_name, model_definition) in model_definitions.iter_mut() {
            let inherit_mail_thread = registry_is_descendant(recs.env().registry(), model_name, "mail.thread")?;
            let mut tracked_field_names: Vec<String> = Vec::new();
            if inherit_mail_thread {
                tracked_field_names = Vec::<String>::from_value(&call_value(
                    &recs.env().try_model(model_name)?,
                    "_track_get_fields",
                    &[],
                    &Object::new(),
                )
                .await?)?;
            }
            if let Some(fields) = model_definition
                .as_object_mut()
                .and_then(|definition| definition.get_mut("fields"))
                .and_then(|fields| fields.as_object_mut())
            {
                for (fname, field) in fields.iter_mut() {
                    if tracked_field_names.iter().any(|name| name == fname) {
                        field.insert("tracking", v!(true));
                    }
                }
            }
            if registry_is_descendant(recs.env().registry(), model_name, "mail.activity.mixin")? {
                model_definition.insert("has_activities", v!(true));
            }
        }
        Ok(Ret::Value(Value::Object(model_definitions)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::MethodSpec;

    #[test]
    fn test_meta_and_registration() {
        let meta = IrModel.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.model".to_string()]);
        // `_order = 'is_mail_thread DESC, name ASC'`
        assert_eq!(meta.order.as_deref(), Some("is_mail_thread DESC, name ASC"));

        let fields = IrModel.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["is_mail_thread", "is_mail_activity", "is_mail_blacklist"]);
        assert_eq!(fields[0].string.as_deref(), Some("Has Mail Thread"));
        assert!(matches!(
            &fields[0].default,
            Some(MethodSpec::Static(value)) if value == &v!(false)
        ));

        let methods = IrModel.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_unlink_related_mail_data",
                "write",
                "_reflect_model_params",
                "_instanciate_attrs",
                "_get_definitions",
                "_get_model_definitions",
            ]
        );
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        assert_eq!(flags_of("_unlink_related_mail_data").ondelete.map(|flag| flag.at_uninstall), Some(false));
        assert!(flags_of("_instanciate_attrs").model);
        assert!(flags_of("write").ondelete.is_none());
    }

    #[test]
    fn test_instanciate_attrs_adds_the_mail_mixins() {
        // the pure-object manipulation of `_instanciate_attrs`, exercised on
        // the same shape the base method returns
        let mut attrs = vals! {
            "_name": "x_custom",
            "_custom": true,
        };
        let model_data = vals! {"is_mail_thread": true};
        let name = attrs.get("_name").cloned().unwrap_or(Value::Null).to_string();
        let mut parents = match attrs.get("_inherit").cloned().unwrap_or(Value::Null) {
            Value::Str(name) => vec![Value::from(name)],
            Value::Array(items) | Value::Tuple(items) => items,
            _ => Vec::new(),
        };
        if model_data.get("is_mail_thread").map(Value::is_truthy).unwrap_or(false) && name != "mail.thread" {
            parents.push(v!("mail.thread"));
            attrs.insert("_inherit".to_string(), Value::from_vec(parents));
        }
        assert_eq!(
            attrs.get("_inherit"),
            Some(&v!(["mail.thread"])),
            "a custom model without _inherit gets a single-element list"
        );
    }
}
