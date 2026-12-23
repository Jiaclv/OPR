//! Port of `odoo/addons/mail/models/discuss/res_users.py` (unit
//! mail-mdl-discuss_res_partner): the discuss extension of `res.users` — the
//! in-call related flag, the automatic (un)subscription of the group-restricted
//! channels on create / write / unlink, and the two `_store_init_*` hooks of
//! the discuss `Store`.
//!
//! `mail.tools.discuss.Store` (`mail/tools/discuss.py`, mail tools unit) has
//! no Rust type yet: the `res` parameter of the `_store_init_*` hooks is a
//! plain `Value` and their `res.*` calls are `todo!()` seams.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class ResUsers(models.Model)` (res_users.py:8):
/// `_inherit = "res.users"` — the in-call flag of the user's partner and the
/// automatic subscription to the group-restricted discuss channels.
pub struct ResUsers;

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.users"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // `is_in_call = fields.Boolean("Is in call", related="partner_id.is_in_call")`
            FieldDef::boolean("is_in_call").string("Is in call").related("partner_id.is_in_call"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("_unsubscribe_from_non_public_channels", _unsubscribe_from_non_public_channels),
            Method::new("_store_init_fields", _store_init_fields),
            Method::new("_store_init_global_fields", _store_init_global_fields),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (res_users.py:14), `@api.model_create_multi`:
    /// subscribe the new users to the group-restricted channels of their
    /// groups.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // Python: `users = super().create(vals_list)`
        let users = match cx.call_super(recs, &[vals_list], &Object::new()).await? {
            Ret::Records(users) => users,
            _ => {
                return Err(OdooError::internal(
                    "res.users.create: super() did not return a recordset",
                ))
            }
        };
        // Python: `self.env["discuss.channel"].search([("group_ids", "in",
        //          users.all_group_ids.ids)])._subscribe_users_automatically()`
        let group_ids = users.recs("all_group_ids").await?.int_ids()?;
        let channels = recs
            .model("discuss.channel")
            .search(&v!([v!(["group_ids", "in", Value::from_vec(group_ids)])]), 0, None, None)
            .await?;
        channels.call("_subscribe_users_automatically", &[], &Object::new()).await?;
        Ok(Ret::Records(users))
    }
}

method! {
    /// `write(self, vals)` (res_users.py:19): unsubscribe the archived users
    /// from the non-public channels, and subscribe the users to the
    /// group-restricted channels of the groups the write grants.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = Object::from_value(&p.get::<Value>("vals", Value::Null)?)?;
        p.done()?;
        // Python: `res = super().write(vals)`
        let res = cx.call_super(recs, args, kwargs).await?;
        // Python: `if "active" in vals and not vals["active"]:`
        if vals.get("active").is_some_and(|active| !active.is_truthy()) {
            recs.call("_unsubscribe_from_non_public_channels", &[], &vals! {"reset_role": true}).await?;
        }
        // Python: `if vals.get("group_ids"):`
        if vals.get("group_ids").is_some_and(Value::is_truthy) {
            // Python:
            //
            // ```python
            // # form: {'group_ids': [(3, 10), (3, 3), (4, 10), (4, 3)]} or {'group_ids': [(6, 0, [ids]}
            // user_group_ids = [command[1] for command in vals["group_ids"] if command[0] == 4]
            // user_group_ids += [id for command in vals["group_ids"] if command[0] == 6 for id in command[2]]
            // ```
            let commands = vals.get("group_ids").unwrap().as_slice().unwrap_or_default().to_vec();
            let mut user_group_ids: Vec<i64> = Vec::new();
            for command in &commands {
                let parts = command.as_slice().unwrap_or_default();
                match parts.first().and_then(Value::as_i64) {
                    // Python: `command[0] == 4` — Command.link, `command[1]`
                    Some(4) => {
                        if let Some(id) = parts.get(1).and_then(Value::as_i64) {
                            user_group_ids.push(id);
                        }
                    }
                    // Python: `command[0] == 6` — Command.set, `command[2]`
                    Some(6) => {
                        for id in parts.get(2).and_then(Value::as_slice).unwrap_or_default() {
                            if let Some(id) = id.as_i64() {
                                user_group_ids.push(id);
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Python: `user_group_ids = self.env['res.groups']
            //          .browse(user_group_ids).all_implied_ids._ids`
            let implied_groups = recs
                .model("res.groups")
                .browse(user_group_ids)
                .recs("all_implied_ids")
                .await?;
            let user_group_ids = implied_groups.int_ids()?;
            // Python: `self.env["discuss.channel"].search([("group_ids", "in",
            //          user_group_ids)])._subscribe_users_automatically()`
            let channels = recs
                .model("discuss.channel")
                .search(&v!([v!(["group_ids", "in", Value::from_vec(user_group_ids)])]), 0, None, None)
                .await?;
            channels.call("_subscribe_users_automatically", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

method! {
    /// `unlink(self)` (res_users.py:31): unsubscribe the deleted users from
    /// the non-public channels first.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: `self._unsubscribe_from_non_public_channels()`
        recs.call("_unsubscribe_from_non_public_channels", &[], &Object::new()).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_unsubscribe_from_non_public_channels(self, reset_role=False)`
    /// (res_users.py:35): this method un-subscribes users from group
    /// restricted channels. Main purpose of this method is to prevent sending
    /// internal communication to archived / deleted users.
    pub async fn _unsubscribe_from_non_public_channels(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reset_role: bool = p.get("reset_role", false)?;
        p.done()?;
        // Python: `domain = [("partner_id", "in", self.partner_id.ids)]`
        let partner_ids = recs.recs("partner_id").await?.int_ids()?;
        let domain = v!([v!(["partner_id", "in", Value::from_vec(partner_ids)])]);
        // sudo: discuss.channel.member - removing member of other users based on channel restrictions
        // Python: `current_cm = self.env["discuss.channel.member"].sudo().search(domain)`
        let current_cm = recs
            .model("discuss.channel.member")
            .sudo(true)
            .search(&domain, 0, None, None)
            .await?;
        // Python: `if reset_role: current_cm.filtered("channel_role").write({"channel_role": False})`
        if reset_role {
            current_cm
                .filtered_field("channel_role")
                .await?
                .write(vals! {"channel_role": Value::Bool(false)})
                .await?;
        }
        // Python:
        //
        // ```python
        // current_cm.filtered(
        //     lambda cm: (
        //         cm.channel_id.channel_type == "channel"
        //         and cm.channel_id.group_public_id
        //         and not (
        //             cm.channel_id.group_public_id & (cm.partner_id.user_ids - self).all_group_ids
        //         )
        //     )
        // ).unlink()
        // ```
        let users = recs.clone();
        let to_unlink = current_cm
            .filtered(|cm| {
                let users = users.clone();
                Box::pin(async move {
                    let channel = cm.recs("channel_id").await?;
                    if channel.get("channel_type").await? != v!("channel") {
                        return Ok(false);
                    }
                    let group_public_id = channel.recs("group_public_id").await?;
                    if group_public_id.is_empty() {
                        return Ok(false);
                    }
                    // Python: `cm.partner_id.user_ids - self`
                    let other_users = cm.recs("partner_id").await?.recs("user_ids").await?.difference(&users)?;
                    // Python: `not (cm.channel_id.group_public_id & ...all_group_ids)`
                    let common_groups = group_public_id.intersect(&other_users.recs("all_group_ids").await?)?;
                    Ok(common_groups.is_empty())
                })
            })
            .await?;
        to_unlink.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_store_init_fields(self, res)` (res_users.py:54): the discuss `Store`
    /// init fields of a user — the settings singleton of the user.
    ///
    /// TODO(port): the `res.one(...)` call needs
    /// `mail.tools.discuss.Store.FieldList`, not ported yet (mail tools
    /// unit); the `res` parameter carries it as a plain `Value` until then.
    pub async fn _store_init_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `super()._store_init_fields(res)`
        cx.call_super(recs, args, kwargs).await?;
        // Python: `res.one("res_users_settings_id", "_store_settings_fields",
        //          value=self.env["res.users.settings"]._find_or_create_for_user)`
        todo!("TODO(port): res_users.py:57 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_init_global_fields(self, res)` (res_users.py:62): the global
    /// discuss `Store` init fields — the feature flags of the env config
    /// parameters and of the user's canned responses.
    ///
    /// TODO(port): the body after the `super()` call is a sequence of
    /// `res.attr(...)` calls needing
    /// `mail.tools.discuss.Store.FieldList`, not ported yet (mail tools
    /// unit); the `res` parameter carries it as a plain `Value` until then.
    pub async fn _store_init_global_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `super()._store_init_global_fields(res)`
        cx.call_super(recs, args, kwargs).await?;
        // Python:
        //
        // ```python
        // # sudo: ir.config_parameter - reading hard-coded config params to check their existence, safe to
        // # return whether the features are enabled
        // get_bool = self.env["ir.config_parameter"].sudo().get_bool
        // res.attr("hasGifPickerFeature", get_bool("discuss.use_klipy_api"))
        // res.attr("hasMessageTranslationFeature", get_bool("mail.use_google_translate_api"))
        // res.attr(
        //     "hasCannedResponses",
        //     self.env["mail.canned.response"].sudo().search_count(
        //         Domain("create_uid", "=", self.id)
        //         | Domain("group_ids", "in", self.all_group_ids.ids),
        //         limit=1,
        //     ) > 0,
        // )
        // res.attr(
        //     "channel_types_with_seen_infos",
        //     sorted(self.env["discuss.channel"]._types_allowing_seen_infos()),
        // )
        // ```
        todo!("TODO(port): res_users.py:67 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{db_id, ids_of_value, ret_value};
    use odoo_orm::identifiers::Id;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = ResUsers;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_inherit = "res.users"` without `_name`: a pure extension
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.users".to_string()]);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResUsers.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["is_in_call"]);
        // is_in_call: Boolean("Is in call", related="partner_id.is_in_call")
        let is_in_call = &fields[0];
        assert_eq!(is_in_call.ty, odoo_orm::fields::FieldType::Boolean);
        assert_eq!(is_in_call.string.as_deref(), Some("Is in call"));
        assert_eq!(is_in_call.related.as_deref(), Some("partner_id.is_in_call"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResUsers.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "create",
                "write",
                "unlink",
                "_unsubscribe_from_non_public_channels",
                "_store_init_fields",
                "_store_init_global_fields",
            ]
        );
        // @api.model_create_multi
        assert!(methods.iter().find(|m| m.name == "create").unwrap().flags.create_multi);
    }

    /// The group-command decode of `write` (res_users.py:24-26): the LINK
    /// commands give `command[1]`, the SET commands give the ids of
    /// `command[2]`; the UNLINK commands give nothing.
    #[test]
    fn test_group_command_decode() {
        let vals = vals! {"group_ids": v!([
            v!([3, 10]),
            v!([3, 3]),
            v!([4, 10]),
            v!([4, 3]),
            v!([6, 0, v!([7, 9])]),
        ])};
        let mut user_group_ids: Vec<i64> = Vec::new();
        for command in vals.get("group_ids").unwrap().as_slice().unwrap_or_default() {
            let parts = command.as_slice().unwrap_or_default();
            match parts.first().and_then(Value::as_i64) {
                Some(4) => {
                    if let Some(id) = parts.get(1).and_then(Value::as_i64) {
                        user_group_ids.push(id);
                    }
                }
                Some(6) => {
                    for id in parts.get(2).and_then(Value::as_slice).unwrap_or_default() {
                        if let Some(id) = id.as_i64() {
                            user_group_ids.push(id);
                        }
                    }
                }
                _ => {}
            }
        }
        assert_eq!(user_group_ids, vec![10, 3, 7, 9]);
    }

    /// `db_id` / `ids_of_value` round-trip of the dynamic-call plumbing.
    #[test]
    fn test_ids_of_value() {
        assert_eq!(ids_of_value(&v!(42)), vec![Id::Db(42)]);
        assert_eq!(ids_of_value(&v!([1, 2])), vec![Id::Db(1), Id::Db(2)]);
        assert!(ids_of_value(&v!(false)).is_empty());
        assert_eq!(db_id(&Id::Db(7)).unwrap(), 7);
    }

    /// `ret_value` reads `Ret::None` as the falsy `False`.
    #[test]
    fn test_ret_value_none_reads_false() {
        assert_eq!(ret_value(Ret::None, "x").unwrap(), Value::Bool(false));
        assert_eq!(ret_value(Ret::Value(v!(3)), "x").unwrap(), v!(3));
    }

}
