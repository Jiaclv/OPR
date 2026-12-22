//! Port of `odoo/orm/models.py` lines 1317-1412 and 1625-1674 — the default
//! values of `BaseModel`: `default_get`, `_rec_name_fallback` and
//! `_add_missing_default_values` (unit: orm-read).
//!
//! The defaults of `ir.default` are read dynamically (`ir.default`, unit
//! base-ir-default); the access checks of the relational command defaults go
//! through the chain to `check_access` (unit orm-access).

use std::collections::HashSet;
use std::sync::Arc;

use indexmap::IndexMap;
use odoo::prelude::*;

use crate::fields::{FieldDef, FieldType, MethodSpec};
use crate::identifiers::{Id, NewId};
use crate::method::{Method, Params, Ret};
use crate::records::Records;
use crate::registry::Registry;

impl Records {
    /// `default_get(fields)` (models.py:1317): return default values for the
    /// fields in ``fields``. Default values are determined by the context,
    /// user defaults, user fallbacks and the model itself. Unrequested
    /// defaults won't be considered.
    pub async fn default_get(&self, fields: &[&str]) -> OdooResult<Object> {
        let mut defaults = Object::new();
        let mut parent_fields: IndexMap<String, Vec<String>> = IndexMap::new();
        // Python: `self = self.browse()`
        let this = self.browse(());
        // Python: `ir_defaults = self.env['ir.default']._get_model_defaults(self._name)`
        // — dynamic call (`ir.default`, unit base-ir-default)
        let ir_defaults = match self
            .env()
            .model("ir.default")
            .call("_get_model_defaults", &[Value::from(self.model_name())], &Object::new())
            .await?
        {
            Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
            _ => return Err(OdooError::internal("ir.default._get_model_defaults() did not return a value")),
        };

        for name in fields {
            // 1. look up context
            let key = format!("default_{name}");
            if let Some(value) = self.env().context().get(&key) {
                defaults.insert(name.to_string(), value.clone());
                continue;
            }

            let Some(field) = self.class().field(name) else { continue };

            // 2. look up default for non-company_dependent fields
            if !field.company_dependent {
                if let Some(value) = ir_defaults.get(*name) {
                    defaults.insert(name.to_string(), value.clone());
                    continue;
                }
            }

            // 3. look up field.default
            if let Some(default) = &field.default {
                let value = evaluate_default(default, &this).await?;
                defaults.insert(name.to_string(), value);
                continue;
            }

            // 4. look up fallback for company_dependent fields
            if field.company_dependent {
                if let Some(value) = ir_defaults.get(*name) {
                    defaults.insert(name.to_string(), value.clone());
                    continue;
                }
            }

            // 5. delegate to parent model
            if field.inherited && this.has_field_access(field, "write").await? {
                // Python: `field = field.related_field;
                // parent_fields[field.model_name].append(field.name)`
                let base = related_base_field(field, self.env().registry())?;
                parent_fields.entry(base.model_name.clone()).or_default().push(base.name.clone());
            }
        }

        // convert default values to the right format.
        //
        // we explicitly avoid using _convert_to_write() for x2many fields,
        // because the latter leaves values like [(Command.LINK, 2),
        // (Command.LINK, 3)], which are not supported by the web client as
        // default values; stepping through the cache allows to normalize
        // such a list to [(Command.SET, 0, [2, 3])], which is properly
        // supported by the web client
        let names: Vec<String> = defaults.keys().cloned().collect();
        for fname in names {
            let Some(field) = self.class().field(&fname) else { continue };
            let value = defaults.get(&fname).cloned().unwrap_or(Value::Null);
            if field.ty.is_relational() && !self.env().su() && crate::utils::is_collection(&value) {
                // since the value will be converted into a SET, we still need
                // to check permissions for these actions (models.py:1383-1399)
                for cmd in value.as_slice().unwrap_or_default() {
                    let parts = cmd.as_slice();
                    // Python: `command_code = cmd[0] if isinstance(cmd, (tuple,
                    // list)) and len(cmd) >= 2 else None`
                    let command_code = match parts {
                        Some(items) if items.len() >= 2 => items[0].as_i64(),
                        _ => None,
                    };
                    let updated_fields: Option<Value> = if command_code == Some(Command::Update.code()) {
                        Some(parts.unwrap().get(2).cloned().unwrap_or(Value::Null))
                    } else if field.ty == FieldType::One2many
                        && matches!(command_code, Some(code) if code == Command::Link.code() || code == Command::Unlink.code())
                    {
                        Some(Value::from_vec(vec![Value::from(
                            crate::fields_relational::one2many_inverse_name(field).unwrap_or_default(),
                        )]))
                    } else {
                        None
                    };
                    let comodel_name = field.comodel().unwrap_or_default().to_string();
                    let record_id = parts.and_then(|items| items.get(1)).and_then(Value::as_i64).unwrap_or_default();
                    let corecord = self.env().model(&comodel_name).browse(vec![Id::Db(record_id)]);
                    if let Some(updated_fields) = updated_fields {
                        // Python: `corecord.check_access('write')` then
                        // `corecord.check_field_access(corecord._fields[fname],
                        // 'write')` for each field of `updated_fields` (the
                        // values of an UPDATE command, or the inverse field of
                        // a one2many LINK/UNLINK)
                        corecord.check_access("write").await?;
                        let updated: Vec<String> = if let Some(name) = updated_fields.as_str() {
                            vec![name.to_string()]
                        } else {
                            match &updated_fields {
                                // Command.UPDATE: `cmd[2]` is a values object
                                Value::Object(object) => object.keys().cloned().collect(),
                                // one2many LINK/UNLINK: `(field.inverse_name,)`
                                items => items
                                    .as_slice()
                                    .unwrap_or_default()
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect(),
                            }
                        };
                        for fname in &updated {
                            let updated_field = corecord.class().get_field(fname)?;
                            corecord.check_field_access(updated_field, "write").await?;
                        }
                    } else if command_code == Some(Command::Delete.code()) {
                        // Python: `corecord.check_access('unlink')`
                        corecord.check_access("unlink").await?;
                    }
                }
            }
            // Python: `value = field.convert_to_cache(value, self)`
            let value = field.convert_to_cache(&value, self, true).await?;
            defaults.insert(fname, field.convert_to_write(&value, self).await?);
        }

        // add default values for inherited fields
        for (model, names) in parent_fields {
            // Python: `defaults.update(self.env[model].default_get(names))`
            let names_value = Value::from_vec(names.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>());
            let parent_defaults = match self.env().model(&model).call("default_get", &[names_value], &Object::new()).await? {
                Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
                _ => return Err(OdooError::internal("default_get() did not return a value")),
            };
            for (name, value) in parent_defaults {
                defaults.insert(name, value);
            }
        }

        Ok(defaults)
    }

    /// `_rec_name_fallback()` (models.py:1410): the field to use for labeling
    /// records when the model declares none — `id`.
    pub fn _rec_name_fallback(&self) -> &str {
        // if self._rec_name is set, it belongs to self._fields
        self.class().rec_name().unwrap_or("id")
    }

    /// `_add_missing_default_values(values)` (models.py:1625): complete
    /// ``values`` with the defaults of the fields it does not mention, never
    /// overriding the provided values.
    pub async fn _add_missing_default_values(&self, values: Object) -> OdooResult<Object> {
        // avoid overriding inherited values when parent is set
        let mut avoid_models: HashSet<String> = HashSet::new();
        let mut avoid_models_stack = vec![self.clone()];
        while let Some(model) = avoid_models_stack.pop() {
            for (parent_mname, parent_fname) in model.class().inherits() {
                if values.contains_key(parent_fname) {
                    avoid_models.insert(parent_mname.clone());
                } else {
                    // manage the case where an ancestor parent field is set
                    avoid_models_stack.push(self.env().model(parent_mname));
                }
            }
        }

        // check whether the field is inherited from one of avoid_models
        let avoid = |field: &FieldDef| -> OdooResult<bool> {
            if !avoid_models.is_empty() {
                let mut field = field.clone();
                while field.inherited {
                    field = related_base_field(&field, self.env().registry())?;
                    if avoid_models.contains(&field.model_name) {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        };

        // compute missing fields
        let mut missing_defaults = Vec::new();
        for (name, field) in &self.class().fields {
            if !values.contains_key(name) && !avoid(field)? {
                missing_defaults.push(name.clone());
            }
        }

        let mut defaults = if !missing_defaults.is_empty() {
            // override defaults with the provided values, never allow the
            // other way around
            let names: Vec<&str> = missing_defaults.iter().map(String::as_str).collect();
            let mut defaults = self.default_get(&names).await?;
            for (name, value) in defaults.clone() {
                let Some(field) = self.class().field(&name) else { continue };
                let items = value.as_slice().unwrap_or_default();
                if field.ty == FieldType::Many2many
                    && value.is_truthy()
                    && items.first().and_then(Value::as_i64).is_some()
                {
                    // convert a list of ids into a list of commands
                    let ids = items.iter().filter_map(Value::as_i64).collect::<Vec<_>>();
                    defaults.insert(name, Value::from_vec(vec![command_tuple(Command::Set, 0, Value::from_vec(ids))]));
                } else if field.ty == FieldType::One2many
                    && value.is_truthy()
                    // Python: `isinstance(value[0], dict)` — a values object,
                    // not a new id (the port carries new ids as objects, and
                    // the record-to-write conversion of new records belongs
                    // to another unit, see the status file)
                    && items.first().is_some_and(|item| {
                        item.as_object().is_some_and(|_| NewId::from_value(item).is_none())
                    })
                {
                    // convert a list of dicts into a list of commands
                    let commands = items
                        .iter()
                        .map(|item| command_tuple(Command::Create, 0, item.clone()))
                        .collect::<Vec<_>>();
                    defaults.insert(name, Value::from_vec(commands));
                }
            }
            for (name, value) in values {
                defaults.insert(name, value);
            }
            defaults
        } else {
            values
        };

        // delegate the default properties to the properties field
        for (_, field) in &self.class().fields {
            if field.ty == FieldType::Properties && !avoid(field)? {
                // Python: `defaults[field.name] =
                // field._add_default_values(self.env, defaults)`
                let values = crate::fields_properties::add_default_values(field, self.env(), &defaults).await?;
                defaults.insert(field.name.clone(), Value::from_vec(values));
            }
        }

        Ok(defaults)
    }
}

/// A command triple as a `Value` (`(code, id, values)`).
fn command_tuple(code: Command, middle: i64, value: Value) -> Value {
    Value::Tuple(vec![Value::Int(code.code()), Value::Int(middle), value])
}

/// Evaluate a field `default` (Python: `field.default(self)` — the setup
/// wrapped constants into callables, which the port keeps as data).
async fn evaluate_default(default: &MethodSpec, recs: &Records) -> OdooResult<Value> {
    match default {
        MethodSpec::Static(value) => Ok(value.clone()),
        MethodSpec::Name(name) => match recs.call(name, &[], &Object::new()).await? {
            Ret::Value(value) => Ok(value),
            _ => Err(OdooError::internal(format!("default method {name:?} did not return a value"))),
        },
        MethodSpec::Default(func) => func(recs).await,
        MethodSpec::Closure(func) => {
            // Python: `determine(field.default, self)` (fields.py:67): the
            // callable takes the recordset; the closure has the full calling
            // convention
            let chain = Arc::new(crate::model_class::MethodChain::from_methods(Vec::new()));
            let mut cx = crate::method::MethodCtx::new(chain, 0);
            match func(recs, &[], &Object::new(), &mut cx).await? {
                Ret::Value(value) => Ok(value),
                _ => Err(OdooError::internal("default closure did not return a value")),
            }
        }
    }
}

/// The base field of a `related` chain (Python: `field.related_field`, set by
/// `setup_related`): the last field along the path. Also used by
/// `models_translations.rs` (`_get_stored_translations`).
pub(crate) fn related_base_field(field: &FieldDef, registry: &Registry) -> OdooResult<FieldDef> {
    let Some(related) = &field.related else {
        return Err(OdooError::internal(format!("{} has no related field", field.display_name())));
    };
    let mut model_name = field.model_name.clone();
    let mut base = field.clone();
    for field_name in related.split('.') {
        let class = registry.get_model(&model_name)?;
        let step = class.field(field_name).ok_or_else(|| {
            OdooError::internal(format!(
                "Field {field_name} referenced in related field definition {} does not exist.",
                field.display_name(),
            ))
        })?;
        base = step.clone();
        match step.comodel() {
            Some(comodel) => model_name = comodel.to_string(),
            None => break,
        }
    }
    Ok(base)
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `default_get(fields)` (models.py:1317).
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        let names = fields.iter().map(String::as_str).collect::<Vec<_>>();
        let defaults = recs.default_get(&names).await?;
        Ok(Ret::Value(Value::Object(defaults)))
    }

    /// `_rec_name_fallback()` (models.py:1410).
    #[allow(non_snake_case)]
    pub async fn _rec_name_fallback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from(recs._rec_name_fallback())))
    }

    /// `_add_missing_default_values(values)` (models.py:1625).
    #[allow(non_snake_case)]
    pub async fn _add_missing_default_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let defaults = recs._add_missing_default_values(values).await?;
        Ok(Ret::Value(Value::Object(defaults)))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("default_get", default_get).model(),
        Method::new("_rec_name_fallback", _rec_name_fallback).model(),
        Method::new("_add_missing_default_values", _add_missing_default_values).model(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the base method chains on a class, plus the given extras —
    /// most-derived first, like the registry composition (the extras stand
    /// for the overrides this fixture provides).
    fn install_base_methods_with(mut class: ModelClass, extras: &[(&'static str, crate::method::MethodFn)]) -> ModelClass {
        let mut chains: IndexMap<String, Vec<Method>> = IndexMap::new();
        for (name, func) in extras {
            chains.entry(name.to_string()).or_default().push(Method::new(name, *func));
        }
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    /// A registry with `res.partner(name, active, priority, company_id,
    /// color, tag_ids, line_ids)`, `res.users(_inherits partner)`,
    /// `res.company` and the `ir.default` stand-in of the base addon.
    fn test_env(su: bool) -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("test_db_defaults", Vec::new());

        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name")));
        class.fields.insert(
            "active".into(),
            defined("res.partner", FieldDef::boolean("active").default(Value::Bool(true))),
        );
        class.fields.insert(
            "priority".into(),
            defined("res.partner", FieldDef::char("priority").default("_default_priority")),
        );
        class.fields.insert(
            "color".into(),
            defined("res.partner", FieldDef::integer("color")),
        );
        class.fields.insert(
            "company_id".into(),
            defined("res.partner", FieldDef::many2one("company_id", "res.company").company_dependent()),
        );
        class.fields.insert(
            "tag_ids".into(),
            defined(
                "res.partner",
                FieldDef::many2many("tag_ids", "res.partner.tag", "partner_tag_rel", "partner_id", "tag_id").store(true),
            ),
        );
        class.fields.insert(
            "line_ids".into(),
            defined("res.partner", FieldDef::one2many("line_ids", "res.partner.line", "partner_id")),
        );
        let class = Arc::new(install_base_methods_with(class, &[("_default_priority", default_priority)]));
        registry.set_model("res.partner", Arc::clone(&class));

        // res.company: the comodel of company_id
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), defined("res.company", FieldDef::id()));
        company.fields.insert("name".into(), defined("res.company", FieldDef::char("name")));
        registry.set_model("res.company", Arc::new(install_base_methods_with(company, &[])));

        // comodels of the x2many fields
        let mut tag = ModelClass::new("res.partner.tag", ModelMeta::new("res.partner.tag"));
        tag.fields.insert("id".into(), defined("res.partner.tag", FieldDef::id()));
        registry.set_model("res.partner.tag", Arc::new(install_base_methods_with(tag, &[])));
        let mut line = ModelClass::new("res.partner.line", ModelMeta::new("res.partner.line"));
        line.fields.insert("id".into(), defined("res.partner.line", FieldDef::id()));
        line.fields.insert("name".into(), defined("res.partner.line", FieldDef::char("name")));
        registry.set_model("res.partner.line", Arc::new(install_base_methods_with(line, &[])));

        // res.users delegating to res.partner, with an inherited field
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users").inherits(&[("res.partner", "partner_id")]));
        users.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        users.fields.insert("partner_id".into(), defined("res.users", FieldDef::many2one("partner_id", "res.partner")));
        let mut login = defined("res.users", FieldDef::char("login"));
        login.inherited = true;
        login.related = Some("partner_id.name".to_string());
        users.fields.insert("login".into(), login);
        users.fields.insert("signature".into(), defined("res.users", FieldDef::char("signature").default(v!("admin"))));
        registry.set_model("res.users", Arc::new(install_base_methods_with(users, &[])));

        // ir.default: the model defaults of the base addon
        let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        ir_default.fields.insert("id".into(), defined("ir.default", FieldDef::id()));
        registry.set_model("ir.default", Arc::new(install_base_methods_with(ir_default, &[
            ("_get_model_defaults", get_model_defaults),
        ])));

        let env = Environment::detached_as(Arc::new(registry), 2, su);
        (env, class)
    }

    crate::method! {
        /// The `default` method of the `priority` field.
        async fn default_priority(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!("2")))
        }

        /// `ir.default._get_model_defaults(model_name)`: the company_id
        /// default of res.partner and the color default, as data.
        async fn get_model_defaults(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let model_name = args.first().and_then(Value::as_str).unwrap_or_default();
            let mut defaults = Object::new();
            if model_name == "res.partner" {
                defaults.insert("company_id".to_string(), Value::Int(5));
                defaults.insert("color".to_string(), Value::Int(3));
                defaults.insert("tag_ids".to_string(), v!([1, 2]));
            }
            Ok(Ret::Value(Value::Object(defaults)))
        }
    }

    #[tokio::test]
    async fn test_default_get_context_first() {
        let (env, class) = test_env(true);
        let recs = Records::new(env, Arc::clone(&class), Vec::<Id>::new());
        // 1. the context wins over everything
        let recs_ctx = recs.with_context(vals! {"default_name": "From Context", "default_active": false});
        let defaults = recs_ctx.default_get(&["name", "active", "priority"]).await.unwrap();
        assert_eq!(defaults.get("name").and_then(Value::as_str), Some("From Context"));
        assert_eq!(defaults.get("active").map(Value::is_truthy), Some(false));
        // 3. the field default applies when the context has none
        assert_eq!(defaults.get("priority").and_then(Value::as_str), Some("2"));
    }

    #[tokio::test]
    async fn test_default_get_priority_order() {
        let (env, class) = test_env(true);
        let recs = Records::new(env, Arc::clone(&class), Vec::<Id>::new());
        let defaults = recs.default_get(&["active", "color", "company_id", "name"]).await.unwrap();
        // 2. the ir.default for a non-company-dependent field
        assert_eq!(defaults.get("color").and_then(Value::as_i64), Some(3));
        // 3. the field default
        assert_eq!(defaults.get("active").map(Value::is_truthy), Some(true));
        // 4. the ir.default fallback of a company-dependent field
        assert_eq!(defaults.get("company_id").and_then(Value::as_i64), Some(5));
        // no default anywhere: not in the result
        assert!(!defaults.contains_key("name"), "{defaults:?}");
        // unrequested defaults are not considered
        let defaults = recs.default_get(&["name"]).await.unwrap();
        assert!(defaults.is_empty(), "{defaults:?}");
    }

    #[tokio::test]
    async fn test_default_get_conversion_and_registered_form() {
        let (env, class) = test_env(true);
        let recs = Records::new(env, Arc::clone(&class), Vec::<Id>::new());
        // the defaults are converted through the cache/write format: the
        // integer of ir.default comes back an integer, the boolean an
        // integer 1/0 per the column format of booleans... here both stay
        // within their type
        let defaults = recs.default_get(&["color", "active"]).await.unwrap();
        assert_eq!(defaults.get("color").and_then(Value::as_i64), Some(3));
        // the registered form
        let ret = recs.call("default_get", &[v!(["priority"])], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("priority").and_then(Value::as_str), Some("2"));
    }

    #[tokio::test]
    async fn test_default_get_delegates_to_parent() {
        // a non-superuser environment, so that the write access of the
        // inherited field is checked (the test user is in no group and the
        // field has none: allowed)
        let (env, class) = test_env(false);
        let users = env.registry().get_model("res.users").unwrap();
        let recs = Records::new(env, users, Vec::<Id>::new());
        // the inherited `login` field delegates to res.partner.name; the
        // parent gets `default_get(['name'])`, which finds the context
        // default
        let recs_ctx = recs.with_context(vals! {"default_name": "Parent Default"});
        let defaults = recs_ctx.default_get(&["login"]).await.unwrap();
        assert_eq!(defaults.get("name").and_then(Value::as_str), Some("Parent Default"));
        // `default_get` of res.users itself is silent about the parent's
        // other fields
        let defaults = recs.default_get(&["login"]).await.unwrap();
        assert!(!defaults.contains_key("login"), "{defaults:?}");
        assert!(!defaults.contains_key("name"), "{defaults:?}");
        let _ = class;
    }

    #[tokio::test]
    async fn test_rec_name_fallback() {
        let (env, class) = test_env(true);
        let recs = Records::new(env.clone(), Arc::clone(&class), Vec::<Id>::new());
        // the partner has a `name` field: it is the rec name
        assert_eq!(recs._rec_name_fallback(), "name");
        // a model without any name field: `id`
        let tag = env.registry().get_model("res.partner.tag").unwrap();
        let tag_recs = Records::new(env, tag, Vec::<Id>::new());
        assert_eq!(tag_recs._rec_name_fallback(), "id");
        // the registered form
        let ret = recs.call("_rec_name_fallback", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(ref value) if value.as_str() == Some("name")));
    }

    #[tokio::test]
    async fn test_add_missing_default_values() {
        let (env, class) = test_env(true);
        let recs = Records::new(env, Arc::clone(&class), Vec::<Id>::new());
        // the provided values are never overridden
        let mut values = Object::new();
        values.insert("name".to_string(), v!("Provided"));
        let defaults = recs._add_missing_default_values(values).await.unwrap();
        assert_eq!(defaults.get("name").and_then(Value::as_str), Some("Provided"));
        // the missing fields get their defaults
        assert_eq!(defaults.get("active").map(Value::is_truthy), Some(true));
        assert_eq!(defaults.get("priority").and_then(Value::as_str), Some("2"));
        assert_eq!(defaults.get("color").and_then(Value::as_i64), Some(3));
        // a many2many default list of ids becomes a SET command
        let tag_ids = defaults.get("tag_ids").unwrap().as_slice().unwrap();
        assert_eq!(tag_ids.len(), 1);
        let command = tag_ids[0].as_slice().unwrap();
        assert_eq!(command[0].as_i64(), Some(Command::Set.code()));
        assert_eq!(command[1].as_i64(), Some(0));
        let ids = command[2].as_slice().unwrap();
        assert_eq!(ids, &[Value::Int(1), Value::Int(2)]);
        // the registered form
        let mut values = Object::new();
        values.insert("name".to_string(), v!("Other"));
        let ret = recs
            .call("_add_missing_default_values", &[Value::Object(values)], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("name").and_then(Value::as_str), Some("Other"));
        assert_eq!(value.get("priority").and_then(Value::as_str), Some("2"));
    }

    /// A one2many default list of dicts becomes a list of CREATE commands in
    /// Python; in the port the `default_get` conversion of new records hands
    /// out new ids, whose record-to-write conversion belongs to another unit
    /// (fields_relational.py:742, unit orm-records/orm-crud) — ignored until
    /// it lands.
    #[tokio::test]
    #[ignore = "needs Field::convert_to_write of new records (fields_relational.py:742, unit orm-records/orm-crud)"]
    async fn test_add_missing_default_values_one2many_dicts() {
        let (env, class) = test_env(true);
        let recs = Records::new(env, Arc::clone(&class), Vec::<Id>::new());
        // a one2many default list of dicts becomes a list of CREATE commands
        let recs_ctx = recs.with_context(vals! {"default_line_ids": v!([v!({"name": "Line 1"})])});
        let defaults = recs_ctx._add_missing_default_values(Object::new()).await.unwrap();
        let line_ids = defaults.get("line_ids").unwrap().as_slice().unwrap();
        assert_eq!(line_ids.len(), 1);
        let command = line_ids[0].as_slice().unwrap();
        assert_eq!(command[0].as_i64(), Some(Command::Create.code()));
        assert_eq!(command[1].as_i64(), Some(0));
        assert_eq!(command[2].get("name").and_then(Value::as_str), Some("Line 1"));
    }

    #[tokio::test]
    async fn test_add_missing_default_values_all_provided() {
        let (env, class) = test_env(true);
        let recs = Records::new(env, Arc::clone(&class), Vec::<Id>::new());
        // when every field is provided, no default is merged (Python:
        // `defaults = values`)
        let mut values = Object::new();
        for name in ["name", "active", "priority", "color", "company_id", "tag_ids", "line_ids"] {
            values.insert(name.to_string(), v!("x"));
        }
        let defaults = recs._add_missing_default_values(values).await.unwrap();
        assert_eq!(defaults.len(), 7); // exactly the provided fields
        assert_eq!(defaults.get("name").and_then(Value::as_str), Some("x"));
        // no SET conversion happened on the provided tag_ids
        assert_eq!(defaults.get("tag_ids").and_then(Value::as_str), Some("x"));
    }

    #[tokio::test]
    async fn test_add_missing_default_values_avoids_inherited_parents() {
        let (env, _) = test_env(true);
        let users = env.registry().get_model("res.users").unwrap();
        let recs = Records::new(env, users, Vec::<Id>::new());
        // the parent field `partner_id` is provided: the inherited defaults
        // of res.partner are not mixed in (`avoid`)
        let mut values = Object::new();
        values.insert("partner_id".to_string(), Value::Int(1));
        let defaults = recs._add_missing_default_values(values).await.unwrap();
        assert_eq!(defaults.get("partner_id").and_then(Value::as_i64), Some(1));
        // the inherited field gets no default, while the own defaults of
        // res.users still apply
        assert!(!defaults.contains_key("login"), "{defaults:?}");
        assert_eq!(defaults.get("signature").and_then(Value::as_str), Some("admin"));
        // without the parent field, the inherited chain is walked normally —
        // the login has no default of its own and its parent none either
        let defaults = recs._add_missing_default_values(Object::new()).await.unwrap();
        assert_eq!(defaults.get("signature").and_then(Value::as_str), Some("admin"));
        assert!(!defaults.contains_key("login"), "{defaults:?}");
        // the registered form
        let ret = recs
            .call("_add_missing_default_values", &[Value::Object(vals! {"partner_id": 1})], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("partner_id").and_then(Value::as_i64), Some(1));
    }
}
