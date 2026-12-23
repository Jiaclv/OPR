//! Port of `odoo/addons/mail/models/discuss/res_users_settings_volumes.py`
//! (unit mail-mdl-discuss_res_partner):
//! `ResUsersSettingsVolumes` (`res.users.settings.volumes`) — the volume of
//! the sound that the user of user_setting_id will receive from partner_id.
//!
//! `mail.tools.discuss.Store` (`mail/tools/discuss.py`, mail tools unit) has
//! no Rust type yet: the `res` parameters of `_store_volume_fields` /
//! `_sync_field_names` are `todo!()` seams.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObject;

use super::db_id;

/// `class ResUsersSettingsVolumes(models.Model)` (res_users_settings_volumes.py:8):
/// `_name = 'res.users.settings.volumes'`,
/// `_inherit = ["bus.listener.mixin", "bus.sync.mixin"]` — represents the
/// volume of the sound that the user of user_setting_id will receive from
/// partner_id.
pub struct ResUsersSettingsVolumes;

impl ModelDef for ResUsersSettingsVolumes {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        let meta = ModelMeta {
            inherit: vec!["bus.listener.mixin".into(), "bus.sync.mixin".into()],
            ..ModelMeta::new("res.users.settings.volumes").description("User Settings Volumes")
        };
        meta.index(TableObject::unique_index(
            // `_partner_unique = models.UniqueIndex("(user_setting_id, partner_id) WHERE partner_id IS NOT NULL")`
            "_partner_unique",
            "(user_setting_id, partner_id) WHERE partner_id IS NOT NULL",
            "",
        ))
        .index(TableObject::unique_index(
            // `_guest_unique = models.UniqueIndex("(user_setting_id, guest_id) WHERE guest_id IS NOT NULL")`
            "_guest_unique",
            "(user_setting_id, guest_id) WHERE guest_id IS NOT NULL",
            "",
        ))
        // `_partner_or_guest_exists = models.Constraint(...)`
        .sql_constraint(SqlConstraint::new(
            "_partner_or_guest_exists",
            "CHECK((partner_id IS NOT NULL AND guest_id IS NULL) OR (partner_id IS NULL AND guest_id IS NOT NULL))",
            "A volume setting must have a partner or a guest.",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("user_setting_id", "res.users.settings")
                .required(true)
                .ondelete("cascade")
                .index(true),
            FieldDef::many2one("partner_id", "res.partner").ondelete("cascade").index(true),
            FieldDef::many2one("guest_id", "res.partner").ondelete("cascade").index(true),
            FieldDef::float("volume")
                .default(v!(0.5))
                .help("Ranges between 0.0 and 1.0, scale depends on the browser implementation"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('user_setting_id', 'partner_id', 'guest_id')
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["user_setting_id", "partner_id", "guest_id"]),
            Method::new("_discuss_users_settings_volume_format", _discuss_users_settings_volume_format),
            Method::new("_bus_channels", _bus_channels),
            Method::new("_store_volume_fields", _store_volume_fields),
            Method::new("_sync_field_names", _sync_field_names),
        ]
    }
}

method! {
    /// `_compute_display_name(self)` (res_users_settings_volumes.py:27),
    /// `@api.depends('user_setting_id', 'partner_id', 'guest_id')`:
    /// `"<user name> - <partner or guest name>"`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rec in recs.iter() {
            // Python: `rec.user_setting_id.user_id.name` — the falsy `False`
            // of an empty recordset read, like in Python
            let user_name = rec
                .recs("user_setting_id")
                .await?
                .recs("user_id")
                .await?
                .get("name")
                .await?;
            // Python: `rec.partner_id.name or rec.guest_id.name`
            let partner_name = rec.recs("partner_id").await?.get("name").await?;
            let guest_name = rec.recs("guest_id").await?.get("name").await?;
            let name = if partner_name.is_truthy() { partner_name } else { guest_name };
            rec.set("display_name", format!("{} - {}", user_name.to_string(), name.to_string()))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_discuss_users_settings_volume_format(self)` (res_users_settings_volumes.py:31):
    /// the discuss format of the volume settings of ``self``.
    pub async fn _discuss_users_settings_volume_format(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut volume_settings: Vec<Value> = Vec::new();
        for volume_setting in recs.iter() {
            // Python:
            //
            // ```python
            // {
            //     'id': volume_setting.id,
            //     'volume': volume_setting.volume,
            //     "partner_id": {
            //         "id": volume_setting.partner_id.id,
            //         "name": volume_setting.partner_id.name,
            //     } if volume_setting.partner_id else None,
            //     "guest_id": {
            //         "id": volume_setting.guest_id.id,
            //     } if volume_setting.guest_id else None,
            //     'user_setting_id': {
            //         'id': volume_setting.user_setting_id.id,
            //     },
            // }
            // ```
            let partner_id = volume_setting.recs("partner_id").await?;
            let guest_id = volume_setting.recs("guest_id").await?;
            let user_setting_id = volume_setting.recs("user_setting_id").await?;
            volume_settings.push(vals! {
                "id": db_id(&volume_setting.id()?)?,
                "volume": volume_setting.get("volume").await?,
                "partner_id": if partner_id.is_empty() {
                    null
                } else {
                    v!({"id": db_id(&partner_id.id()?)?, "name": partner_id.get("name").await?})
                },
                "guest_id": if guest_id.is_empty() {
                    null
                } else {
                    v!({"id": db_id(&guest_id.id()?)?})
                },
                "user_setting_id": v!({"id": db_id(&user_setting_id.id()?)?}),
            }.into());
        }
        Ok(Ret::Value(Value::from_vec(volume_settings)))
    }
}

method! {
    /// `_bus_channels(self)` (res_users_settings_volumes.py:47): the volumes
    /// are broadcast on the channels of their settings user.
    pub async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.user_setting_id._bus_channels()`
        recs.recs("user_setting_id").await?.call("_bus_channels", &[], &Object::new()).await
    }
}

method! {
    /// `_store_volume_fields(self, res)` (res_users_settings_volumes.py:50):
    /// the fields the discuss `Store` reads on a volume setting.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter carries it as a
    /// plain `Value` until then.
    pub async fn _store_volume_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users_settings_volumes.py:51 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_sync_field_names(self, res)` (res_users_settings_volumes.py:53): the
    /// field names to sync on the bus after a write — the volume fields.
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
        // Python: `self._store_volume_fields(res[None])`
        todo!("TODO(port): res_users_settings_volumes.py:55 uses mail.tools.discuss.Store.FieldList res[None] (mail tools unit)")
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
        let def = ResUsersSettingsVolumes;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("res.users.settings.volumes"));
        assert_eq!(
            meta.inherit,
            vec!["bus.listener.mixin".to_string(), "bus.sync.mixin".to_string()]
        );
        assert_eq!(meta.description.as_deref(), Some("User Settings Volumes"));
        // the two `models.UniqueIndex` declarations
        assert_eq!(meta.indexes.len(), 2);
        assert_eq!(meta.indexes[0].name, "_partner_unique");
        assert_eq!(
            meta.indexes[0].get_definition(),
            "UNIQUE INDEX (user_setting_id, partner_id) WHERE partner_id IS NOT NULL"
        );
        assert_eq!(meta.indexes[1].name, "_guest_unique");
        assert_eq!(
            meta.indexes[1].get_definition(),
            "UNIQUE INDEX (user_setting_id, guest_id) WHERE guest_id IS NOT NULL"
        );
        // the `models.Constraint` declaration
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_partner_or_guest_exists");
        assert_eq!(
            meta.sql_constraints[0].definition,
            "CHECK((partner_id IS NOT NULL AND guest_id IS NULL) OR (partner_id IS NULL AND guest_id IS NOT NULL))"
        );
        assert_eq!(meta.sql_constraints[0].message, "A volume setting must have a partner or a guest.");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResUsersSettingsVolumes.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["user_setting_id", "partner_id", "guest_id", "volume"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // user_setting_id: Many2one('res.users.settings', required=True,
        // ondelete='cascade', index=True)
        let user_setting_id = field("user_setting_id");
        assert_eq!(user_setting_id.comodel(), Some("res.users.settings"));
        assert_eq!(user_setting_id.required, Some(true));
        let FieldArgs::Many2one { ondelete, .. } = &user_setting_id.args else {
            panic!("user_setting_id is a many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        assert_eq!(user_setting_id.index, Some(odoo_orm::fields::IndexSpec::BTree));
        // partner_id / guest_id: Many2one('res.partner', ondelete='cascade', index=True)
        for name in ["partner_id", "guest_id"] {
            let field = field(name);
            assert_eq!(field.comodel(), Some("res.partner"), "{name}");
            let FieldArgs::Many2one { ondelete, .. } = &field.args else {
                panic!("{name} is a many2one");
            };
            assert_eq!(ondelete.as_deref(), Some("cascade"), "{name}");
            assert_eq!(field.index, Some(odoo_orm::fields::IndexSpec::BTree), "{name}");
        }
        // volume: Float(default=0.5, help=...)
        let volume = field("volume");
        assert_eq!(volume.ty, odoo_orm::fields::FieldType::Float);
        assert_eq!(volume.help.as_deref(), Some("Ranges between 0.0 and 1.0, scale depends on the browser implementation"));
        assert!(matches!(
            &volume.default,
            Some(odoo_orm::fields::MethodSpec::Static(value)) if value.as_f64() == Some(0.5)
        ));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResUsersSettingsVolumes.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_display_name",
                "_discuss_users_settings_volume_format",
                "_bus_channels",
                "_store_volume_fields",
                "_sync_field_names",
            ]
        );
        // @api.depends('user_setting_id', 'partner_id', 'guest_id')
        let display_name = methods.iter().find(|m| m.name == "_compute_display_name").unwrap();
        assert_eq!(
            display_name.flags.depends,
            vec!["user_setting_id".to_string(), "partner_id".to_string(), "guest_id".to_string()]
        );
    }
}
