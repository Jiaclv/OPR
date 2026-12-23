//! Port of `odoo/addons/mail/models/discuss/res_users_settings.py` (unit
//! mail-mdl-discuss_res_partner): the discuss redefinition of
//! `res.users.settings` — the volume settings one2many, the channel
//! notifications selection and the volume-setting helper.
//!
//! `mail.tools.discuss.Store` (`mail/tools/discuss.py`, mail tools unit) has
//! no Rust type yet: the `res` parameters of `_store_settings_fields` /
//! `_sync_field_names` and the `_bus_send` payload of `set_volume_setting`
//! are `todo!()` seams.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{db_id, ids_of_value, ret_value};

/// `class ResUsersSettings(models.Model)` (res_users_settings.py:8):
/// `_name = "res.users.settings"`,
/// `_inherit = ["res.users.settings", "bus.sync.mixin"]` — the discuss
/// settings of a user (channel notifications, volumes of the other
/// partners).
pub struct ResUsersSettings;

impl ModelDef for ResUsersSettings {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = _inherit[0]`: the redefinition case, plus the bus.sync.mixin
        // inheritance
        ModelMeta {
            inherit: vec!["res.users.settings".into(), "bus.sync.mixin".into()],
            ..ModelMeta::new("res.users.settings")
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // `volume_settings_ids = fields.One2many('res.users.settings.volumes',
            //  'user_setting_id', string="Volumes of other partners")`
            FieldDef::one2many("volume_settings_ids", "res.users.settings.volumes", "user_setting_id")
                .string("Volumes of other partners"),
            // Notifications
            // `channel_notifications = fields.Selection(
            //  [("all", "All Messages"), ("no_notif", "Nothing")], "Channel Notifications", help=...)`
            FieldDef::selection(
                "channel_notifications",
                SelectionSpec::Static(vec![
                    ("all".into(), "All Messages".into()),
                    ("no_notif".into(), "Nothing".into()),
                ]),
            )
            .string("Channel Notifications")
            .help("This setting will only be applied to channels. Mentions only if not specified."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_store_settings_fields", _store_settings_fields),
            Method::new("_sync_field_names", _sync_field_names),
            // @api.model
            Method::new("_format_settings", _format_settings).model(),
            Method::new("set_volume_setting", set_volume_setting),
        ]
    }
}

method! {
    /// `_store_settings_fields(self, res)` (res_users_settings.py:21): fields
    /// to send to the store settings singleton. Modules override to add
    /// theirs.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter carries it as a
    /// plain `Value` until then.
    pub async fn _store_settings_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users_settings.py:23 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_sync_field_names(self, res)` (res_users_settings.py:26): the field
    /// names to sync on the bus after a write — the settings fields.
    ///
    /// TODO(port): `res[None]` is the `Store.FieldList` of the main store
    /// (mail tools unit); the `res` parameter carries it as a plain `Value`
    /// until then.
    pub async fn _sync_field_names(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `super()._sync_field_names(res)`
        cx.call_super(recs, args, kwargs).await?;
        // Python: `self._store_settings_fields(res[None])`
        todo!("TODO(port): res_users_settings.py:28 uses mail.tools.discuss.Store.FieldList res[None] (mail tools unit)")
    }
}

method! {
    /// `_format_settings(self, fields_to_format)` (res_users_settings.py:31),
    /// `@api.model`: format the settings, replacing the `volume_settings_ids`
    /// entry by the `volumes` ADD command of the discuss format.
    pub async fn _format_settings(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields_to_format: Value = p.get("fields_to_format", Value::Null)?;
        p.done()?;
        // Python: `res = super()._format_settings(fields_to_format)` — a dict
        let res = match cx.call_super(recs, &[fields_to_format.clone()], &Object::new()).await? {
            Ret::Value(res) => Object::from_value(&res)?,
            Ret::None | Ret::Records(_) => {
                return Err(OdooError::internal(
                    "res.users.settings._format_settings: super() did not return a dict",
                ))
            }
        };
        let mut res = res;
        // Python: `if 'volume_settings_ids' in fields_to_format:`
        let wants_volumes = fields_to_format
            .as_slice()
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some("volume_settings_ids")));
        if wants_volumes {
            // Python: `volume_settings = self.volume_settings_ids._discuss_users_settings_volume_format()`
            let volume_settings = ret_value(
                recs
                    .recs("volume_settings_ids")
                    .await?
                    .call("_discuss_users_settings_volume_format", &[], &Object::new())
                    .await?,
                "res.users.settings.volumes._discuss_users_settings_volume_format",
            )?;
            // Python: `res.pop('volume_settings_ids', None)`
            res.shift_remove("volume_settings_ids");
            // Python: `if volume_settings: res["volumes"] = [("ADD", volume_settings)]`
            if volume_settings.is_truthy() {
                res.insert("volumes".to_string(), v!([v!(["ADD", volume_settings])]));
            }
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `set_volume_setting(self, partner_id, volume, guest_id=None)`
    /// (res_users_settings.py:40): saves the volume of a guest or a partner.
    /// Either partner_id or guest_id must be specified.
    ///
    /// :param volume: the selected volume between 0 and 1
    /// :param partner_id:
    /// :param guest_id:
    pub async fn set_volume_setting(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(partner_id): Option<Value> = p.opt("partner_id")? else {
            return Err(OdooError::internal(
                "set_volume_setting() missing 1 required positional argument: 'partner_id'",
            ));
        };
        let Some(volume): Option<f64> = p.opt("volume")? else {
            return Err(OdooError::internal(
                "set_volume_setting() missing 1 required positional argument: 'volume'",
            ));
        };
        let guest_id: Value = p.get("guest_id", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let self_id = Value::Int(db_id(&recs.id()?)?);
        // Python: `if guest_id and not self.env['res.partner'].browse(guest_id).exists(): return`
        // — skip a guest id that matches no partner, as the volume stores the
        // guest in a res.partner field.
        if guest_id.is_truthy()
            && recs
                .model("res.partner")
                .browse(ids_of_value(&guest_id))
                .exists()
                .await?
                .is_empty()
        {
            return Ok(Ret::None);
        }
        // Python: `volume_setting = self.env['res.users.settings.volumes'].search([
        //     ('user_setting_id', '=', self.id), ('partner_id', '=', partner_id),
        //     ('guest_id', '=', guest_id)])`
        let volume_setting = recs
            .model("res.users.settings.volumes")
            .search(
                &v!([
                    v!(["user_setting_id", "=", self_id.clone()]),
                    v!(["partner_id", "=", partner_id.clone()]),
                    v!(["guest_id", "=", guest_id.clone()]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        // Python: `if volume_setting: volume_setting.volume = volume`
        if !volume_setting.is_empty() {
            volume_setting.set("volume", volume).await?;
        } else {
            // Python: `volume_setting = self.env['res.users.settings.volumes'].create({
            //     'user_setting_id': self.id, 'volume': volume,
            //     'partner_id': partner_id, 'guest_id': guest_id})`
            let volume_setting = recs
                .model("res.users.settings.volumes")
                .create(vec![vals! {
                    "user_setting_id": self_id,
                    "volume": volume,
                    "partner_id": partner_id,
                    "guest_id": guest_id,
                }])
                .await?;
            // Python: `volume_setting._bus_send("mail.record/insert",
            //          Store().add(volume_setting, "_store_volume_fields"))` —
            // the payload needs the discuss Store tool.
            let _ = &volume_setting;
            todo!("TODO(port): res_users_settings.py:64 uses mail.tools.discuss.Store (mail tools unit)")
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldArgs;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = ResUsersSettings;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_name = "res.users.settings"` with
        // `_inherit = ["res.users.settings", "bus.sync.mixin"]`: the
        // redefinition case
        assert_eq!(meta.name.as_deref(), Some("res.users.settings"));
        assert_eq!(
            meta.inherit,
            vec!["res.users.settings".to_string(), "bus.sync.mixin".to_string()]
        );
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResUsersSettings.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["volume_settings_ids", "channel_notifications"]);
        // volume_settings_ids: One2many('res.users.settings.volumes',
        // 'user_setting_id', string="Volumes of other partners")
        let volume_settings_ids = &fields[0];
        assert_eq!(volume_settings_ids.comodel(), Some("res.users.settings.volumes"));
        assert_eq!(volume_settings_ids.string.as_deref(), Some("Volumes of other partners"));
        let FieldArgs::One2many { inverse_name, .. } = &volume_settings_ids.args else {
            panic!("volume_settings_ids is a one2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("user_setting_id"));
        // channel_notifications: Selection([("all", "All Messages"), ("no_notif", "Nothing")],
        // "Channel Notifications", help=...)
        let channel_notifications = &fields[1];
        assert_eq!(channel_notifications.ty, odoo_orm::fields::FieldType::Selection);
        assert_eq!(channel_notifications.string.as_deref(), Some("Channel Notifications"));
        assert_eq!(
            channel_notifications.help.as_deref(),
            Some("This setting will only be applied to channels. Mentions only if not specified.")
        );
        let FieldArgs::Selection { selection, .. } = &channel_notifications.args else {
            panic!("channel_notifications is a selection");
        };
        let odoo_orm::fields::SelectionSpec::Static(items) = selection.as_ref().unwrap() else {
            panic!("channel_notifications has a static selection");
        };
        assert_eq!(
            items.as_slice(),
            &[
                ("all".to_string(), "All Messages".to_string()),
                ("no_notif".to_string(), "Nothing".to_string()),
            ][..]
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResUsersSettings.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_store_settings_fields",
                "_sync_field_names",
                "_format_settings",
                "set_volume_setting",
            ]
        );
        // @api.model
        assert!(methods.iter().find(|m| m.name == "_format_settings").unwrap().flags.model);
    }
}
