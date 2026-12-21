//! Port of `odoo/addons/web/models/res_users_settings_embedded_action.py`
//! (unit web-extensions).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;

/// `res.users.settings.embedded.action` (`models.Model`,
/// `_name = 'res.users.settings.embedded.action'`).
pub struct ResUsersSettingsEmbeddedAction;

impl ModelDef for ResUsersSettingsEmbeddedAction {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        odoo_orm::model_class::ModelMeta::new("res.users.settings.embedded.action")
            .description("User Settings for Embedded Actions")
            .sql_constraint(SqlConstraint::new(
                // `_res_user_settings_embedded_action_unique` (`__set_name__`
                // strips the leading underscore)
                "res_user_settings_embedded_action_unique",
                "UNIQUE (user_setting_id, action_id, res_id)",
                "The user should have one unique embedded action setting per user setting, action and record id.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        // All the fields pass `export_string_translation=False` in Python; the
        // parameter has no slot in `FieldDef` (see the status file).
        vec![
            // user_setting_id = fields.Many2one('res.users.settings',
            //     required=True, ondelete='cascade', index='btree_not_null')
            {
                let mut field = FieldDef::many2one("user_setting_id", "res.users.settings")
                    .required(true)
                    .ondelete("cascade");
                field.index = Some(IndexSpec::BTreeNotNull);
                field
            },
            // action_id = fields.Many2one('ir.actions.act_window', required=True, ondelete='cascade')
            FieldDef::many2one("action_id", "ir.actions.act_window")
                .required(true)
                .ondelete("cascade"),
            // res_model = fields.Char(required=True)
            FieldDef::char("res_model").required(true),
            // res_id = fields.Integer()
            FieldDef::integer("res_id"),
            // embedded_actions_order = fields.Char('List order of embedded action ids')
            FieldDef::char("embedded_actions_order").string("List order of embedded action ids"),
            // embedded_actions_visibility = fields.Char('List visibility of embedded actions ids')
            FieldDef::char("embedded_actions_visibility")
                .string("List visibility of embedded actions ids"),
            // embedded_visibility = fields.Boolean('Is top bar visible')
            FieldDef::boolean("embedded_visibility").string("Is top bar visible"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_embedded_actions_order", _check_embedded_actions_order)
                .constrains(&["embedded_actions_order"]),
            Method::new("_check_embedded_actions_visibility", _check_embedded_actions_visibility)
                .constrains(&["embedded_actions_visibility"]),
            Method::new("_check_embedded_actions_field_format", _check_embedded_actions_field_format)
                .private(),
            Method::new("_embedded_action_settings_format", _embedded_action_settings_format),
        ]
    }
}

odoo_orm::method! {
    /// `_check_embedded_actions_order(self)` (res_users_settings_embedded_action.py:23).
    async fn _check_embedded_actions_order(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        check_embedded_actions_field_format(recs, "embedded_actions_order").await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_embedded_actions_visibility(self)` (res_users_settings_embedded_action.py:27).
    async fn _check_embedded_actions_visibility(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        check_embedded_actions_field_format(recs, "embedded_actions_visibility").await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_embedded_actions_field_format(self, field_name)`
    /// (res_users_settings_embedded_action.py:30).
    async fn _check_embedded_actions_field_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        check_embedded_actions_field_format(recs, &field_name).await?;
        Ok(Ret::None)
    }
}

/// The body of `_check_embedded_actions_field_format`: validate the value of
/// ``field_name`` on every record of ``self``.
async fn check_embedded_actions_field_format(recs: &Records, field_name: &str) -> OdooResult<()> {
    for setting in recs.iter() {
        let value = setting.get(field_name).await?;
        if !value.is_truthy() {
            // Python: `if not value: return` — stops validating the remaining
            // records (a quirk of the Python source, kept as-is)
            return Ok(());
        }
        check_embedded_actions_value(field_name, &value)?;
    }
    Ok(())
}

/// The pure validation of one stored value: a comma-separated list of action
/// ids, each an integer or `"false"`, without duplicates. `value` is the
/// stored string (`Value`): falsy values are skipped, like the Python
/// `if not value: return`.
fn check_embedded_actions_value(field_name: &str, value: &Value) -> OdooResult<()> {
    if !value.is_truthy() {
        return Ok(());
    }
    let value = value.to_string();
    let action_ids = value.split(',').collect::<Vec<_>>();
    // if len(action_ids) != len(set(action_ids)): raise ValidationError
    let mut seen = std::collections::HashSet::new();
    if action_ids.iter().any(|action_id| !seen.insert(*action_id)) {
        return Err(OdooError::validation(format!(
            "The ids in {field_name} must not be duplicated: \"{}\"",
            py_list_repr(action_ids.iter().copied()),
        )));
    }
    for action_id in &action_ids {
        if !(action_id.chars().all(|c| c.is_ascii_digit()) || *action_id == "false") {
            return Err(OdooError::validation(format!(
                "The ids in {field_name} must only be integers or \"false\": \"{}\"",
                py_list_repr(action_ids.iter().copied()),
            )));
        }
    }
    Ok(())
}

/// `str(list)` of the Python source (the validation messages interpolate the
/// id list): `['1', '2']`.
fn py_list_repr<'a>(items: impl Iterator<Item = &'a str>) -> String {
    format!("['{}']", items.collect::<Vec<_>>().join("', '"))
}

odoo_orm::method! {
    /// `_embedded_action_settings_format(self)`
    /// (res_users_settings_embedded_action.py:54): the settings of every
    /// record, keyed by ``"<action_id>+<res_id>"``.
    async fn _embedded_action_settings_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let mut result = Object::new();
        for setting in recs.iter() {
            let action_id = setting.get("action_id").await?;
            let res_id = setting.get("res_id").await?;
            let order = setting.get("embedded_actions_order").await?;
            let visibility = setting.get("embedded_actions_visibility").await?;
            let embedded_visibility = setting.get("embedded_visibility").await?;

            // f'{setting.action_id.id}+{setting.res_id or ""}'
            let key = format!(
                "{}+{}",
                action_id.to_id().unwrap_or_default(),
                if res_id.is_truthy() { res_id.to_string() } else { String::new() },
            );
            result.insert(
                key,
                v!({
                    "embedded_actions_order": parse_embedded_action_ids(&order),
                    "embedded_actions_visibility": parse_embedded_action_ids(&visibility),
                    "embedded_visibility": embedded_visibility,
                }),
            );
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// `False if action_id == 'false' else int(action_id)` for one stored list
/// (empty/falsy values give an empty list, like the Python conditional
/// expression).
fn parse_embedded_action_ids(value: &Value) -> Value {
    let Some(value) = value.as_str() else {
        return v!([]);
    };
    let ids = value
        .split(',')
        .filter(|action_id| !action_id.is_empty())
        .map(|action_id| {
            if action_id == "false" {
                v!(false)
            } else {
                Value::Int(action_id.parse::<i64>().unwrap_or_default())
            }
        })
        .collect::<Vec<_>>();
    Value::from_vec(ids)
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResUsersSettingsEmbeddedAction)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_check_embedded_actions_value() {
        // valid lists
        assert!(check_embedded_actions_value("embedded_actions_order", &v!("1,false,2")).is_ok());
        assert!(check_embedded_actions_value("embedded_actions_order", &v!("false")).is_ok());
        // falsy values are skipped (`if not value: return`)
        assert!(check_embedded_actions_value("embedded_actions_order", &v!(false)).is_ok());
        assert!(check_embedded_actions_value("embedded_actions_order", &v!("")).is_ok());
        // duplicates are refused, with the message of the Python source
        let err = check_embedded_actions_value("embedded_actions_order", &v!("1,2,1")).unwrap_err();
        assert!(err.is_user_error());
        assert_eq!(
            err.to_string(),
            "The ids in embedded_actions_order must not be duplicated: \"['1', '2', '1']\""
        );
        // only integers and "false" are allowed
        let err = check_embedded_actions_value("embedded_actions_visibility", &v!("1,x")).unwrap_err();
        assert!(err.is_user_error());
        assert_eq!(
            err.to_string(),
            "The ids in embedded_actions_visibility must only be integers or \"false\": \"['1', 'x']\""
        );
    }

    #[test]
    fn test_parse_embedded_action_ids() {
        // 'false' becomes False, everything else an int
        assert_eq!(parse_embedded_action_ids(&v!("false,5,12")), v!([false, 5, 12]));
        // empty / falsy stored values give an empty list
        assert_eq!(parse_embedded_action_ids(&v!("")), v!([]));
        assert_eq!(parse_embedded_action_ids(&v!(false)), v!([]));
    }
}
