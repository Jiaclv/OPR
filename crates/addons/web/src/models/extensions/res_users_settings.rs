//! Port of `odoo/addons/web/models/res_users_settings.py` (unit web-extensions).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `res.users.settings` extension (`models.Model`,
/// `_inherit = 'res.users.settings'`).
pub struct ResUsersSettings;

impl ModelDef for ResUsersSettings {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.users.settings"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // embedded_actions_config_ids = fields.One2many(
            //     'res.users.settings.embedded.action', 'user_setting_id')
            FieldDef::one2many("embedded_actions_config_ids", "res.users.settings.embedded.action", "user_setting_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_format_settings", _format_settings),
            Method::new("get_embedded_actions_settings", get_embedded_actions_settings),
            Method::new("set_embedded_actions_setting", set_embedded_actions_setting),
        ]
    }
}

odoo_orm::method! {
    /// `_format_settings(self, fields_to_format)` (res_users_settings.py:10).
    async fn _format_settings(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // res = super()._format_settings(fields_to_format)
        let mut res = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(res) => res.as_object().cloned().ok_or_else(|| {
                OdooError::internal("super()._format_settings() did not return a dict")
            })?,
            _ => return Err(OdooError::internal("super()._format_settings() did not return a value")),
        };
        let mut p = Params::new(args, kwargs);
        let fields_to_format: Vec<String> = p.get("fields_to_format", Vec::new())?;
        p.done()?;
        if fields_to_format.iter().any(|fname| fname == "embedded_actions_config_ids") {
            let config_ids = recs.recs("embedded_actions_config_ids").await?;
            let formatted = config_ids
                .call("_embedded_action_settings_format", &[], &Object::new())
                .await?;
            res.insert(
                "embedded_actions_config_ids".to_string(),
                match formatted {
                    Ret::Value(value) => value,
                    _ => return Err(OdooError::internal(
                        "_embedded_action_settings_format() did not return a value",
                    )),
                },
            );
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

odoo_orm::method! {
    /// `get_embedded_actions_settings(self)` (res_users_settings.py:16).
    async fn get_embedded_actions_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let config_ids = recs.recs("embedded_actions_config_ids").await?;
        config_ids.call("_embedded_action_settings_format", &[], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `set_embedded_actions_setting(self, action_id, res_id, vals)`
    /// (res_users_settings.py:20).
    async fn set_embedded_actions_setting(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let action_id: Value = p.get("action_id", v!(false))?;
        let res_id: Value = p.get("res_id", null)?;
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        recs.ensure_one()?;

        // embedded_actions_config = self.env['res.users.settings.embedded.action'].search(
        //     [('user_setting_id', '=', self.id), ('action_id', '=', action_id),
        //      ('res_id', '=', res_id)], limit=1)
        let domain = v!([
            v!(["user_setting_id", "=", recs.id()?.to_value()]),
            v!(["action_id", "=", action_id.clone()]),
            v!(["res_id", "=", res_id.clone()]),
        ]);
        let config_model = recs.model("res.users.settings.embedded.action");
        let embedded_actions_config = config_model.search(&domain, 0, Some(1), None).await?;

        // new_vals: the list fields are stored as 'id,false,id' strings
        let mut new_vals = Object::new();
        for (field, value) in &vals {
            if field == "embedded_actions_order" || field == "embedded_actions_visibility" {
                let joined = value
                    .as_slice()
                    .unwrap_or(&[])
                    .iter()
                    .map(|action_id| {
                        if matches!(action_id, Value::Bool(false)) {
                            "false".to_string()
                        } else {
                            action_id.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                new_vals.insert(field.clone(), Value::from(joined));
            } else {
                new_vals.insert(field.clone(), value.clone());
            }
        }

        if embedded_actions_config.is_empty() {
            new_vals.insert("user_setting_id".to_string(), recs.id()?.to_value());
            new_vals.insert("action_id".to_string(), action_id);
            new_vals.insert("res_id".to_string(), res_id);
            config_model.create(vec![new_vals]).await?;
        } else {
            embedded_actions_config.write(new_vals).await?;
        }
        Ok(Ret::None)
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResUsersSettings)]
}
