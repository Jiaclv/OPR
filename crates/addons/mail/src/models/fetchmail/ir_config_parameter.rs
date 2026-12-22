//! Port of `odoo/addons/mail/models/ir_config_parameter.py` (unit
//! mail-mdl-fetchmail): the `ir.config_parameter` extension handling the
//! template-rendering group (de)activation and sanitizing the allowed
//! catchall domains.
//!
//! The class comment of the Python source documents the mail ICP keys; it
//! carries no code and is kept in the crate documentation of this module.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;

use super::call_value;

/// `class IrConfig_Parameter(models.Model)` (ir_config_parameter.py:7): a
/// pure extension of `ir.config_parameter`.
///
/// Override of the config parameter model to specifically handle the template
/// rendering group (de)activation through ICP (`mail.restrict.template.
/// rendering` toggles `mail.group_mail_template_editor` on `base.group_user`).
pub struct IrConfigParameter;

impl ModelDef for IrConfigParameter {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.config_parameter"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("set_bool", set_bool).model(),
            Method::new("set_str", set_str).model(),
            Method::new("_sanitize_param_value", _sanitize_param_value),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model def set_bool(self, key, value)` (ir_config_parameter.py:88):
    /// (de)activate the template rendering group with the parameter, then run
    /// the base implementation.
    pub(super) async fn set_bool(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let value: bool = p.get("value", false)?;
        p.done()?;
        if key == "mail.restrict.template.rendering" {
            let group_user = required_ref(recs, "base.group_user").await?;
            let group_mail_template_editor = required_ref(recs, "mail.group_mail_template_editor").await?;
            let has_editor = group_user
                .recs("implied_ids")
                .await?
                .contains(&group_mail_template_editor)?;
            if !value && !has_editor {
                apply_group(&group_user, &group_mail_template_editor, "_apply_group").await?;
            } else if value && has_editor {
                // remove existing users, including inactive template user
                // admin will regain the right via implied_ids on group_system
                apply_group(&group_user, &group_mail_template_editor, "_remove_group").await?;
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `@api.model def set_str(self, key, value)` (ir_config_parameter.py:103):
    /// sanitize and normalize the allowed catchall domains, then run the base
    /// implementation.
    pub(super) async fn set_str(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let mut value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // sanitize and normalize allowed catchall domains
        if key == "mail.catchall.domain.allowed" && value.is_truthy() {
            value = sanitize_allowed_domains(recs, &value).await?;
        }
        // Python returns `super().set_str(key, value)`; the base method is
        // called with the sanitized value
        cx.call_super(recs, &[Value::from(key), value], kwargs).await
    }
}

odoo_orm::method! {
    /// `_sanitize_param_value(self, key, value)` (ir_config_parameter.py:110):
    /// dispatcher for sanitization logic.
    pub(super) async fn _sanitize_param_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if key == "mail.catchall.domain.allowed" && value.is_truthy() {
            return Ok(Ret::Value(sanitize_allowed_domains(recs, &value).await?));
        }
        Ok(Ret::Value(value))
    }
}

odoo_orm::method! {
    /// `@api.model_create_multi def create(self, vals_list)`
    /// (ir_config_parameter.py:117): sanitize the value of each new
    /// parameter, then run the base implementation.
    pub(super) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // Python iterates the list of dicts; a single dict is not supported
        let items = vals_list
            .as_slice()
            .ok_or_else(|| OdooError::internal("ir.config_parameter.create expects a list of dicts"))?
            .to_vec();
        let mut sanitized: Vec<Value> = Vec::with_capacity(items.len());
        for vals in &items {
            let mut vals = vals.clone();
            let key = vals.get("key").cloned().unwrap_or(Value::Null);
            if key.is_truthy() && vals.get("value").is_some() {
                let sanitized_value = call_value(
                    recs,
                    "_sanitize_param_value",
                    &[key, vals.get("value").cloned().unwrap_or(Value::Null)],
                    &Object::new(),
                )
                .await?;
                vals.insert("value".to_string(), sanitized_value);
            }
            sanitized.push(vals);
        }
        cx.call_super(recs, &[Value::from_vec(sanitized)], kwargs).await
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (ir_config_parameter.py:123): sanitize the value on
    /// every written record, then run the base implementation.
    ///
    /// Python mutates the shared ``vals`` dict once per record (the last
    /// record wins when the key changes); the port keeps that order.
    pub(super) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let mut vals = vals;
        if vals.contains_key("value") {
            for record in recs.iter() {
                // Determine the key: from vals if changing, otherwise from the record
                let key = match vals.get("key") {
                    Some(key) => key.to_string(),
                    None => record.get("key").await?.to_string(),
                };
                let sanitized_value = call_value(
                    recs,
                    "_sanitize_param_value",
                    &[Value::from(key), vals.get("value").cloned().unwrap_or(Value::Null)],
                    &Object::new(),
                )
                .await?;
                vals.insert("value".to_string(), sanitized_value);
            }
        }
        cx.call_super(recs, &[Value::Object(vals)], kwargs).await
    }
}

/// `self.env.ref(xml_id)` — Python raises `ValueError` when the record is
/// missing; the port raises the equivalent internal error.
async fn required_ref(recs: &Records, xml_id: &str) -> OdooResult<Records> {
    recs.env()
        .ref_(xml_id, true)
        .await?
        .filter(|record| !record.is_empty())
        .ok_or_else(|| OdooError::internal(format!("ref({xml_id:?}) not found")))
}

/// `group_user._apply_group(group)` / `._remove_group(group)`: the group
/// recordset travels as its ids (contract §13).
async fn apply_group(group_user: &Records, group: &Records, method: &str) -> OdooResult<()> {
    group_user
        .call(method, &[super::rec_ids_value(group)?], &Object::new())
        .await?;
    Ok(())
}

/// `self.env['mail.alias']._sanitize_allowed_domains(value)`
/// (ir_config_parameter.py:106) — the mail alias model is another unit's, the
/// call is dynamic.
async fn sanitize_allowed_domains(recs: &Records, value: &Value) -> OdooResult<Value> {
    call_value(
        &recs.model("mail.alias"),
        "_sanitize_allowed_domains",
        &[value.clone()],
        &Object::new(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_registration() {
        let meta = IrConfigParameter.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.config_parameter".to_string()]);
        let methods = IrConfigParameter.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["set_bool", "set_str", "_sanitize_param_value", "create", "write"]);
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        assert!(flags_of("set_bool").model);
        assert!(flags_of("set_str").model);
        assert!(flags_of("create").create_multi);
        assert!(!flags_of("_sanitize_param_value").model);
    }
}
