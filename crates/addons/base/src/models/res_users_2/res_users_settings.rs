//! Port of `odoo/addons/base/models/res_users_settings.py` (unit
//! base-res-users-2).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

/// The `Ret` of an internal call as a plain `Value` (`None` becomes `null`).
async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!(
            "{}.{} returned a recordset where a value was expected",
            recs.model_name(),
            method,
        ))),
    }
}

/// `class ResUsersSettings(models.Model)` (res_users_settings.py:7).
pub struct ResUsersSettings;

impl ModelDef for ResUsersSettings {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.users.settings") // _name
            .description("User Settings") // _description
            .rec_name("user_id") // _rec_name
            // _unique_user_id = models.Constraint('UNIQUE(user_id)', ...) --
            // the constraint name is the class attribute name (TableObject
            // `__set_name__`)
            .sql_constraint(SqlConstraint::new(
                "_unique_user_id",
                "UNIQUE(user_id)",
                "One user should only have one user settings.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::many2one("user_id", "res.users")
            .string("User")
            .required(true)
            .index(false)
            .ondelete("cascade")
            .domain(DomainSpec::Static(v!([v!(["res_users_settings_id", "=", Value::Bool(false)])])))]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_fields_blacklist", _get_fields_blacklist).model(),
            Method::new("_find_or_create_for_user", _find_or_create_for_user).model(),
            Method::new("_res_users_settings_format", _res_users_settings_format),
            Method::new("_format_settings", _format_settings),
            Method::new("set_res_users_settings", set_res_users_settings),
        ]
    }
}

method! {
    /// `_get_fields_blacklist(self)` (res_users_settings.py:20): get list of
    /// fields that won't be formatted.
    async fn _get_fields_blacklist(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!(["display_name"])))
    }
}

method! {
    /// `_find_or_create_for_user(self, user)` (res_users_settings.py:25):
    /// find or create the settings of the given user.
    ///
    /// Python receives a `res.users` record; a recordset cannot travel
    /// through the calling convention (contract §13), so the port takes the
    /// user's id(s) instead (see the unit status file, Deviations).
    async fn _find_or_create_for_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let user: Value = p.get("user", null)?;
        p.done()?;
        let user = recs.model("res.users").browse(match &user {
            Value::Int(_) => vec![user.to_i64().unwrap_or(0)],
            ids => ids.to_ids().unwrap_or_default(),
        });
        let settings = user.sudo(true).recs("res_users_settings_ids").await?;
        let settings = if settings.is_empty() {
            recs.sudo(true)
                .call("create", &[v!([v!({"user_id": user.id()?.to_value()})])], &Object::new())
                .await?
        } else {
            Ret::Records(settings)
        };
        match settings {
            Ret::Records(settings) => Ok(Ret::Records(settings)),
            _ => Err(OdooError::internal("_find_or_create_for_user: no settings created")),
        }
    }
}

method! {
    /// `_res_users_settings_format(self, fields_to_format=None)`
    /// (res_users_settings.py:31).
    async fn _res_users_settings_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields_to_format: Option<Vec<String>> = p.opt("fields_to_format")?;
        p.done()?;
        recs.ensure_one()?;
        let raw_blacklist = call_value(recs, "_get_fields_blacklist", &[], &Object::new()).await?;
        let blacklist: Vec<String> = raw_blacklist
            .as_slice()
            .map(|items| items.iter().map(Value::to_string).collect::<Vec<String>>())
            .unwrap_or_default();
        let fields_to_format = match fields_to_format {
            Some(fields) if !fields.is_empty() => fields
                .into_iter()
                .filter(|field| !blacklist.contains(field))
                .collect::<Vec<String>>(),
            _ => recs
                .class()
                .fields
                .keys()
                .filter(|name| {
                    *name == "id"
                        || (!odoo_orm::models_write::MAGIC_COLUMNS.contains(&name.as_str())
                            && !blacklist.contains(name))
                })
                .cloned()
                .collect::<Vec<String>>(),
        };
        let formatted = call_value(
            recs,
            "_format_settings",
            &[Value::from_vec(fields_to_format.into_iter().map(Value::from))],
            &Object::new(),
        )
        .await?;
        Ok(Ret::Value(formatted))
    }
}

method! {
    /// `_format_settings(self, fields_to_format)` (res_users_settings.py:41).
    async fn _format_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields_to_format: Vec<String> = p.get("fields_to_format", Vec::new())?;
        p.done()?;
        let fnames: Vec<&str> = fields_to_format
            .iter()
            .map(String::as_str)
            .filter(|fname| *fname != "user_id")
            .collect();
        let mut res = recs
            ._read_format(&fnames, "_classic_read")
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| OdooError::missing("no formatted settings for a singleton recordset"))?;
        if fields_to_format.iter().any(|fname| fname == "user_id") {
            res.insert("user_id".to_string(), v!({"id": recs.recs("user_id").await?.id()?.to_value()}));
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `set_res_users_settings(self, new_settings)` (res_users_settings.py:47).
    async fn set_res_users_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let new_settings: Object = p.get("new_settings", Object::new())?;
        p.done()?;
        recs.ensure_one()?;
        let mut changed_settings = Object::new();
        for (setting, value) in &new_settings {
            // setting in self._fields and new_settings[setting] != self[setting]
            if recs.class().field(setting).is_some() {
                let current = recs.get(setting).await?;
                if !current.py_eq(value) {
                    changed_settings.insert(setting.clone(), value.clone());
                }
            }
        }
        recs.write(changed_settings.clone()).await?;
        let fields_to_format: Vec<Value> = changed_settings
            .keys()
            .map(|key| Value::from(key.as_str()))
            .chain(std::iter::once(Value::from("id")))
            .collect();
        let formatted = call_value(
            recs,
            "_res_users_settings_format",
            &[Value::from_vec(fields_to_format)],
            &Object::new(),
        )
        .await?;
        Ok(Ret::Value(formatted))
    }
}

/// The classes of this Python file, for `res_users_2::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResUsersSettings)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;

    /// A registry with the composed class of this unit. The fields get their
    /// `setup_attrs`, like the registry composition does.
    fn test_env() -> Environment {
        let mut registry = odoo_orm::registry::Registry::init("unit_base_res_users_settings", Vec::new());
        let def = ResUsersSettings;
        let mut class = odoo_orm::model_class::ModelClass::new("res.users.settings", def.meta());
        for mut field in def.fields() {
            let name = field.name.clone();
            field.setup_attrs("res.users.settings", &name);
            class.fields.insert(name, field);
        }
        let mut order: Vec<&'static str> = Vec::new();
        let mut grouped: std::collections::HashMap<&'static str, Vec<Method>> = std::collections::HashMap::new();
        for method in def.methods() {
            let chain = grouped.entry(method.name).or_insert_with(|| {
                order.push(method.name);
                Vec::new()
            });
            chain.push(method);
        }
        for name in order {
            let methods = grouped.remove(name).expect("grouped methods");
            class.methods.insert(name.to_string(), Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
        registry.set_model("res.users.settings", Arc::new(class));
        Environment::detached(Arc::new(registry))
    }

    async fn call(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.expect("call") {
            Ret::Value(value) => value,
            _ => panic!("{method} did not return a value"),
        }
    }

    // `_get_fields_blacklist` returns ['display_name'].
    #[tokio::test]
    async fn test_get_fields_blacklist() {
        let env = test_env();
        let recs = env.model("res.users.settings");
        let blacklist = call(&recs, "_get_fields_blacklist", &[]).await;
        assert_eq!(
            blacklist.as_slice().map(<[Value]>::to_vec),
            Some(vec![v!("display_name")]),
            "{blacklist}",
        );
    }
}
