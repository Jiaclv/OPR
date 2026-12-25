//! Port of `odoo/addons/calendar/models/calendar_calendar.py` (unit
//! calendar-mdl-calendar_alarm): `CalendarCalendar` (`calendar.calendar`).
//!
//! The `calendar.user` / `calendar.event` / `calendar.recurrence` models are
//! other units: every call goes through the method chain. The `_search` query
//! of `_search_calendar_user_id` crosses the dynamic call as its token
//! (docs/ORM_DESIGN.md §11).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class CalendarCalendar(models.Model)` (calendar_calendar.py:5): User
/// Calendar.
pub struct CalendarCalendar;

impl ModelDef for CalendarCalendar {
    fn module(&self) -> &'static str {
        "calendar"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("calendar.calendar") // _name
            .description("User Calendar") // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name"),
            FieldDef::one2many("event_ids", "calendar.event", "calendar_id").string("Events"),
            FieldDef::one2many("recurrence_ids", "calendar.recurrence", "calendar_id").string("Recurrences"),
            FieldDef::selection(
                "calendar_default_privacy",
                SelectionSpec::Static(vec![
                    ("public".into(), "Public by default".into()),
                    ("private".into(), "Private by default".into()),
                    ("confidential".into(), "Internal users only".into()),
                    ("members_only".into(), "Shared Calendar Members Only".into()),
                ]),
            )
            // Python: `default=lambda self: self.env['ir.config_parameter'].sudo()
            //          .get_str('calendar.default_privacy', 'private')`
            .default("_default_calendar_default_privacy")
            .required(true),
            // All user membership records of this calendar
            FieldDef::one2many("calendar_user_ids", "calendar.user", "calendar_id")
                .string("Users")
                .default("_default_calendar_user_ids"),
            // Because we support importing shared calendars through sync, we can have calendars without an owner_id.
            FieldDef::many2one("owner_id", "res.users").compute("_compute_owner_id"),
            FieldDef::many2many("share_user_ids", "res.users", "calendar_calendar_res_users_rel", "calendar_calendar_id", "res_users_id")
                .string("Shared with")
                .compute("_compute_share_user_ids")
                .inverse("_inverse_share_user_ids")
                .domain(DomainSpec::Expr("[('id', 'not in', [owner_id, uid]), ('share', '=', False)]".to_string())),
            // The current user's membership record of this calendar, if any
            FieldDef::many2one("calendar_user_id", "calendar.user")
                .string("Current Membership Record")
                .compute("_compute_calendar_user")
                .search("_search_calendar_user_id"),
            FieldDef::integer("color").related("calendar_user_id.filter_color").readonly(false),
            FieldDef::boolean("is_primary").related("calendar_user_id.is_primary"),
            // Access roles based on Google Calendar. The only roles managed in the base calendar module are:
            //     owner - has full access to the calendar, can read/write/delete events and change the calendar settings
            //    writer - can read/write/delete non-private events, but cannot edit settings like calendar privacy
            //
            // Other roles (reader, freeBusyReader) are managed in the google_calendar module, as they are not relevant
            // to the base calendar module.
            FieldDef::selection("user_access_role", SelectionSpec::Static(Vec::new()))
                .related("calendar_user_id.access_role"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_calendar_user_ids", _default_calendar_user_ids),
            Method::new("_get_default_calendar_user_values", _get_default_calendar_user_values),
            Method::new("_default_calendar_default_privacy", _default_calendar_default_privacy),
            Method::new("write", write),
            // @api.depends_context('uid')
            // @api.depends('calendar_user_ids')
            Method::new("_compute_calendar_user", _compute_calendar_user)
                .depends_context(&["uid"])
                .depends(&["calendar_user_ids"]),
            // @api.model
            Method::new("_search_calendar_user_id", _search_calendar_user_id).model(),
            // @api.depends('calendar_user_ids.user_id', 'calendar_user_ids.access_role')
            Method::new("_compute_share_user_ids", _compute_share_user_ids)
                .depends(&["calendar_user_ids.user_id", "calendar_user_ids.access_role"]),
            Method::new("_inverse_share_user_ids", _inverse_share_user_ids),
            // @api.depends_context('uid')
            // @api.depends('calendar_user_id')
            Method::new("_compute_display_name", _compute_display_name)
                .depends_context(&["uid"])
                .depends(&["calendar_user_id"]),
            // @api.depends('calendar_user_ids.access_role', 'calendar_user_ids.user_id')
            Method::new("_compute_owner_id", _compute_owner_id)
                .depends(&["calendar_user_ids.access_role", "calendar_user_ids.user_id"]),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_primary", _unlink_except_primary).ondelete(false),
            Method::new("add_filter_to_list", add_filter_to_list),
            Method::new("unlink", unlink),
            Method::new("_get_public_writable_fields", _get_public_writable_fields),
        ]
    }
}

method! {
    /// `_get_default_calendar_user_values(self, user)`
    /// (calendar_calendar.py:12).
    pub async fn _get_default_calendar_user_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let user_value: Value = p.get("user", Value::Null)?;
        p.done()?;
        let user = recs.model("res.users").browse(
            super::db_ids_of_value(&user_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        let user_id = if user.is_empty() { Value::Bool(false) } else { user.id()?.to_value() };
        // Python: `_('%s')` — the port keeps the English text
        Ok(Ret::Value(vals! {
            "user_id": user_id,
            "access_role": "owner",
            "is_filter_active": true,
            "is_filter_checked": true,
            "name": "Calendar",
        }.into()))
    }
}

method! {
    /// `_default_calendar_user_ids(self)` (calendar_calendar.py:9): the
    /// `default` of the `calendar_user_ids` field —
    /// `[Command.create(self._get_default_calendar_user_values(self.env.user))]`.
    pub async fn _default_calendar_user_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let user = recs.env().user();
        let values = super::ret_object(
            recs.call("_get_default_calendar_user_values", &[super::rec_ids_value(&user)?], &Object::new()).await?,
            "_get_default_calendar_user_values",
        )?;
        // Python: `Command.create(values)` — the `(0, 0, values)` triple
        Ok(Ret::Value(v!([v!([0, 0, Value::Object(values)])])))
    }
}

method! {
    /// The `default` of `calendar_default_privacy` (calendar_calendar.py:30):
    /// `self.env['ir.config_parameter'].sudo().get_str('calendar.default_privacy', 'private')`.
    pub async fn _default_calendar_default_privacy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let default_privacy = super::ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("calendar.default_privacy"), v!("private")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        Ok(Ret::Value(default_privacy))
    }
}

method! {
    /// `write(self, vals)` (calendar_calendar.py:59): forbid the calendar
    /// default privacy update from different users for keeping private events
    /// secured.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // Python: `if ('calendar_default_privacy' in vals and
        //     any(self.env.user != calendar.owner_id and not self.env.su for calendar in self)):`
        if vals.contains_key("calendar_default_privacy") {
            for calendar in recs.iter() {
                let owner = calendar.recs("owner_id").await?;
                let is_owner = !owner.is_empty()
                    && owner.get("id").await?.py_eq(&v!(recs.env().uid()));
                if !is_owner && !recs.env().su() {
                    // Python: `raise AccessError(_("You are not allowed to change the default privacy of a calendar you do not own."))`
                    return Err(OdooError::access(
                        "You are not allowed to change the default privacy of a calendar you do not own.",
                    ));
                }
            }
        }

        // Python: `blacklisted_fields = [k for k in vals if k not in self._get_public_writable_fields()]`
        let public_writable = super::ret_value(
            recs.call("_get_public_writable_fields", &[], &Object::new()).await?,
            "_get_public_writable_fields",
        )?;
        let public_writable: Vec<String> = public_writable
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect();
        let blacklisted_fields: Vec<&str> = vals
            .keys()
            .filter(|key| !public_writable.iter().any(|name| name == *key))
            .map(|key| key.as_str())
            .collect();
        if !blacklisted_fields.is_empty() && !recs.env().su() {
            for calendar in recs.iter() {
                let owner = calendar.recs("owner_id").await?;
                let is_owner = !owner.is_empty()
                    && owner.get("id").await?.py_eq(&v!(recs.env().uid()));
                if !is_owner {
                    // Python: `raise AccessError(_("Only the calendar owner can modify
                    //     these fields: %(fields)s", fields=", ".join(blacklisted_fields)))`
                    let fields = blacklisted_fields.join(", ");
                    return Err(OdooError::access(format!(
                        "Only the calendar owner can modify these fields: {fields}"
                    )));
                }
            }
        }

        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_compute_calendar_user(self)` (calendar_calendar.py:73),
    /// `@api.depends_context('uid')`, `@api.depends('calendar_user_ids')`:
    /// gets the calendar user record for the current user, if present.
    pub async fn _compute_calendar_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let user = recs.env().user();
        for calendar in recs.iter() {
            // Python: `calendar.calendar_user_ids.filtered(lambda c: c.user_id == self.env.user)`
            let membership = calendar
                .recs("calendar_user_ids")
                .await?
                .filtered(|calendar_user| {
                    let user = user.clone();
                    Box::pin(async move {
                        // Python: `c.user_id == self.env.user`
                        let calendar_user_id = calendar_user.recs("user_id").await?;
                        Ok(calendar_user_id.get("id").await?.py_eq(&v!(user.id()?.as_i64().unwrap_or_default())))
                    })
                })
                .await?;
            calendar.set("calendar_user_id", super::rec_ids_value(&membership)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_calendar_user_id(self, operator, value)` (calendar_calendar.py:79),
    /// `@api.model`: search is needed to allow using the computed
    /// calendar_user_id field for related fields. The `_search` query of
    /// `calendar.user` crosses the domain as its token (docs/ORM_DESIGN.md §11).
    pub async fn _search_calendar_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let query_token = super::ret_value(
            recs
                .model("calendar.user")
                .call(
                    "_search",
                    &[
                        v!([v!(["calendar_id", "in", super::rec_ids_value(recs)?]), v!(["user_id", "=", recs.env().uid()])]),
                    ],
                    &Object::new(),
                )
                .await?,
            "calendar.user._search",
        )?;
        Ok(Ret::Value(v!([v!(["id", operator.clone(), query_token])])))
    }
}

method! {
    /// `_compute_share_user_ids(self)` (calendar_calendar.py:84),
    /// `@api.depends('calendar_user_ids.user_id', 'calendar_user_ids.access_role')`.
    pub async fn _compute_share_user_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            // Do not include the owner in this list, as we do not want the user to be able to remove themselves.
            // Doing so could lead to accidental cascade deletion of the calendar
            // Python: `calendar.share_user_ids = calendar.calendar_user_ids
            //     .filtered(lambda cu: cu.access_role != 'owner').user_id`
            let non_owners = calendar
                .recs("calendar_user_ids")
                .await?
                .filtered(|calendar_user| {
                    Box::pin(async move { Ok(calendar_user.get("access_role").await?.as_str() != Some("owner")) })
                })
                .await?
                .recs("user_id")
                .await?;
            calendar.set("share_user_ids", super::rec_ids_value(&non_owners)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_share_user_ids(self)` (calendar_calendar.py:90).
    pub async fn _inverse_share_user_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for calendar in recs.iter() {
            // Python: `non_owner_calendar_users = calendar.calendar_user_ids
            //     .filtered(lambda cu: cu.access_role != 'owner')`
            let non_owner_calendar_users = calendar
                .recs("calendar_user_ids")
                .await?
                .filtered(|calendar_user| {
                    Box::pin(async move { Ok(calendar_user.get("access_role").await?.as_str() != Some("owner")) })
                })
                .await?;
            let users_before = non_owner_calendar_users.recs("user_id").await?;
            let users_after = calendar.recs("share_user_ids").await?;
            // Python: `users_to_remove = users_before - users_after`
            //         `users_to_add = users_after - users_before`
            let users_to_remove = users_before.difference(&users_after)?;
            let users_to_add = users_after.difference(&users_before)?;

            if !users_to_remove.is_empty() {
                // Python: `non_owner_calendar_users.filtered(lambda cu: cu.user_id in users_to_remove).unlink()`
                let to_remove = non_owner_calendar_users
                    .filtered(|calendar_user| {
                        let users_to_remove = users_to_remove.clone();
                        Box::pin(async move {
                            let user_id = calendar_user.recs("user_id").await?.get("id").await?;
                            Ok(users_to_remove.ids().iter().any(|id| id.to_value().py_eq(&user_id)))
                        })
                    })
                    .await?;
                to_remove.call("unlink", &[], &Object::new()).await?;
            }

            // Python: `self.env['calendar.user'].create([{...} for user in users_to_add])`
            let mut create_vals: Vec<Value> = Vec::with_capacity(users_to_add.len());
            for user in users_to_add.iter() {
                let calendar_id = super::db_id(&calendar.id()?)?;
                let calendar_name = calendar.get("name").await?;
                let user_id = user.id()?.to_value();
                create_vals.push(
                    vals! {
                        "access_role": "writer",
                        "calendar_id": calendar_id,
                        "name": calendar_name,
                        "user_id": user_id,
                    }
                    .into(),
                );
            }
            if !create_vals.is_empty() {
                recs
                    .model("calendar.user")
                    .call("create", &[Value::from_vec(create_vals)], &Object::new())
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (calendar_calendar.py:110),
    /// `@api.depends_context('uid')`, `@api.depends('calendar_user_id')`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let user = recs.env().user();
        for calendar in recs.iter() {
            // Python: `if self.env.user == calendar.owner_id`
            let owner = calendar.recs("owner_id").await?;
            let is_owner = !owner.is_empty()
                && owner
                    .get("id")
                    .await?
                    .py_eq(&v!(user.id()?.as_i64().unwrap_or_default()));
            let display_name = if is_owner {
                calendar.get("name").await?
            } else {
                // Python: `calendar.calendar_user_id.name or calendar.name`
                let membership_name = calendar.recs("calendar_user_id").await?.get("name").await?;
                if membership_name.is_truthy() {
                    membership_name
                } else {
                    calendar.get("name").await?
                }
            };
            calendar.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_owner_id(self)` (calendar_calendar.py:118),
    /// `@api.depends('calendar_user_ids.access_role', 'calendar_user_ids.user_id')`.
    pub async fn _compute_owner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `owner_records = self.env['calendar.user'].search([
        //     ('access_role', '=', 'owner'), ('calendar_id', 'in', self.ids),
        // ]).grouped('calendar_id')`
        let owners = recs
            .model("calendar.user")
            .search(
                &v!([v!(["access_role", "=", "owner"]), v!(["calendar_id", "in", super::rec_ids_value(recs)?])]),
                0,
                None,
                None,
            )
            .await?;
        let owner_records = owners.grouped_field("calendar_id").await?;
        for calendar in recs.iter() {
            // Python: `owner_records.get(calendar, self.env['calendar.user']).user_id.id` —
            // the port looks the group up by the decimal calendar id; a
            // missing entry gives the empty `calendar.user` recordset
            let key = calendar.id()?.to_value().to_string();
            let owner_record = owner_records
                .get(&key)
                .map(|(_, records)| records.clone())
                .unwrap_or_else(|| recs.model("calendar.user").browse(()));
            let owner_id = owner_record.recs("user_id").await?.get("id").await?;
            calendar.set("owner_id", owner_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_except_primary(self)` (calendar_calendar.py:127),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_except_primary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.calendar_user_ids.filtered('is_primary'):`
        let primaries = recs.recs("calendar_user_ids").await?.filtered_field("is_primary").await?;
        if !primaries.is_empty() {
            // Python: `raise UserError(_("A primary calendar cannot be deleted."))`
            return Err(OdooError::user("A primary calendar cannot be deleted."));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `add_filter_to_list(self)` (calendar_calendar.py:131).
    pub async fn add_filter_to_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let membership = recs.recs("calendar_user_id").await?;
        // Python: `self.calendar_user_id.is_filter_active = not self.calendar_user_id.is_filter_active`
        let is_filter_active = membership.get("is_filter_active").await?;
        membership.set("is_filter_active", !is_filter_active.is_truthy()).await?;
        membership.set("is_filter_checked", true).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `unlink(self)` (calendar_calendar.py:135).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `events = self.env['calendar.event'].with_context(active_test=False)
        //     .search([('calendar_id', 'in', self.ids)])` (same for recurrences)
        let domain = v!([v!(["calendar_id", "in", super::rec_ids_value(recs)?])]);
        let events = recs
            .model("calendar.event")
            .with_context(vals! {"active_test": false})
            .search(&domain, 0, None, None)
            .await?;
        let recurrences = recs
            .model("calendar.recurrence")
            .with_context(vals! {"active_test": false})
            .search(&domain, 0, None, None)
            .await?;
        // We do not want to delete the events on Google - disconnect them before deletion
        // Python: `events._before_calendar_cascade_unlink()` (same for recurrences)
        events.call("_before_calendar_cascade_unlink", &[], &Object::new()).await?;
        recurrences.call("_before_calendar_cascade_unlink", &[], &Object::new()).await?;
        events.call("unlink", &[], &Object::new()).await?;
        recurrences.call("unlink", &[], &Object::new()).await?;
        // Python: `return super().unlink()`
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_public_writable_fields(self)` (calendar_calendar.py:145): sync
    /// modules can override this to allow write access to some fields.
    /// Python returns `set()` — the port returns the empty list.
    pub async fn _get_public_writable_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo::init::SUPERUSER_ID;
    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::MethodFn;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the model.
    fn fn_of(name: &str) -> MethodFn {
        CalendarCalendar.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// The meta, fields and methods of the class match the Python file.
    #[test]
    fn test_meta_fields_and_methods_match_the_python_definitions() {
        let def = CalendarCalendar;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("calendar.calendar"));
        assert_eq!(meta.description.as_deref(), Some("User Calendar"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "event_ids",
                "recurrence_ids",
                "calendar_default_privacy",
                "calendar_user_ids",
                "owner_id",
                "share_user_ids",
                "calendar_user_id",
                "color",
                "is_primary",
                "user_access_role",
            ]
        );
        let privacy = fields.iter().find(|f| f.name == "calendar_default_privacy").unwrap();
        assert_eq!(
            privacy.default.as_ref().and_then(|d| d.as_name()),
            Some("_default_calendar_default_privacy")
        );
        assert_eq!(privacy.required, Some(true));
        let share = fields.iter().find(|f| f.name == "share_user_ids").unwrap();
        assert_eq!(share.inverse.as_ref().and_then(|i| i.as_name()), Some("_inverse_share_user_ids"));
        let calendar_user_id = fields.iter().find(|f| f.name == "calendar_user_id").unwrap();
        assert_eq!(
            calendar_user_id.search.as_ref().and_then(|s| s.as_name()),
            Some("_search_calendar_user_id")
        );

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_default_calendar_user_ids",
                "_get_default_calendar_user_values",
                "_default_calendar_default_privacy",
                "write",
                "_compute_calendar_user",
                "_search_calendar_user_id",
                "_compute_share_user_ids",
                "_inverse_share_user_ids",
                "_compute_display_name",
                "_compute_owner_id",
                "_unlink_except_primary",
                "add_filter_to_list",
                "unlink",
                "_get_public_writable_fields",
            ]
        );
        let ondelete = methods.iter().find(|m| m.name == "_unlink_except_primary").unwrap();
        assert_eq!(ondelete.flags.ondelete, Some(odoo_orm::decorators::OndeleteFlag { at_uninstall: false }));
        let compute = methods.iter().find(|m| m.name == "_compute_calendar_user").unwrap();
        assert_eq!(compute.flags.depends_context, vec!["uid"]);
        assert_eq!(compute.flags.depends, vec!["calendar_user_ids"]);
    }

    /// A registry with a bare `calendar.calendar` (and the comodels) on the
    /// null cursor; the unit's methods ride on top of the base ones. The
    /// log-access columns are skipped (`log_access = False`).
    fn test_env(registry: Registry) -> Environment {
        Environment::new(Cursor::null("calendar_calendar_test"), SUPERUSER_ID, Object::new(), true, Arc::new(registry))
            .expect("environment")
    }

    /// The registry half of the fixture (shared by the su and non-su envs).
    fn fixture_registry() -> Registry {
        let mut registry = Registry::init("calendar_calendar_test", Vec::new());
        let mut meta = CalendarCalendar.meta();
        meta.log_access = false;
        let mut class = ModelClass::new("calendar.calendar", meta);
        let mut fields = vec![FieldDef::id(), FieldDef::char("display_name")];
        fields.extend(CalendarCalendar.fields());
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("calendar.calendar", &name);
            class.fields.insert(name, field);
        }
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in CalendarCalendar.methods().into_iter().chain(odoo_orm::models::base_model_methods()) {
            let name = method.name.to_string();
            match chains.iter_mut().find(|(existing, _)| *existing == name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((name, vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("calendar.calendar", Arc::new(class));
        // `res.users._get_group_ids()` stand-in: the access checks of the
        // base write call it on the non-su environment
        method! {
            async fn fixture_user_group_ids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Value(v!([])))
            }
        }
        let mut users = ModelClass::new("res.users", {
            let mut meta = ModelMeta::new("res.users");
            meta.log_access = false;
            meta
        });
        users.fields.insert("id".to_string(), FieldDef::id());
        users.fields.insert("display_name".to_string(), FieldDef::char("display_name"));
        users.methods.insert(
            "_get_group_ids".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get_group_ids", fixture_user_group_ids).model()])),
        );
        // the ir.access model the base write consults: the empty access table
        // means every read is allowed, the write would need the access rules
        // (`_make_model_access_error` raising like the real one)
        method! {
            async fn fixture_get_all_access(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Value(v!([])))
            }
        }
        method! {
            async fn fixture_make_model_access_error(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Err(OdooError::access(
                    "Sorry, you are not allowed to access this document. Only users with the following access rights are allowed to do this: Calendar/Calendar (Create/Write)",
                ))
            }
        }
        let mut ir_access = ModelClass::new("ir.access", {
            let mut meta = ModelMeta::new("ir.access");
            meta.log_access = false;
            meta
        });
        ir_access.fields.insert("id".to_string(), FieldDef::id());
        ir_access.methods.insert(
            "_get_all_access".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get_all_access", fixture_get_all_access).model()])),
        );
        ir_access.methods.insert(
            "_make_model_access_error".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_make_model_access_error",
                fixture_make_model_access_error,
            )
            .model()])),
        );
        registry.set_model("ir.access", Arc::new(ir_access));
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            let name = method.name.to_string();
            match chains.iter_mut().find(|(existing, _)| *existing == name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((name, vec![method])),
            }
        }
        for (name, methods) in chains {
            users.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.users", Arc::new(users));
        for model in ["calendar.user", "calendar.event", "calendar.recurrence", "res.company"] {
            let mut class = ModelClass::new(model, {
                let mut meta = ModelMeta::new(model);
                meta.log_access = false;
                meta
            });
            for field in [
                FieldDef::id(),
                FieldDef::char("display_name"),
                FieldDef::many2one("calendar_id", "calendar.calendar"),
                FieldDef::many2one("user_id", "res.users"),
                FieldDef::char("access_role"),
                FieldDef::boolean("is_primary"),
                FieldDef::boolean("is_filter_active"),
                FieldDef::boolean("is_filter_checked"),
                FieldDef::char("name"),
            ] {
                let name = field.name.clone();
                let mut field = field;
                field.setup_attrs(model, &name);
                class.fields.insert(name, field);
            }
            let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
            for method in odoo_orm::models::base_model_methods() {
                let name = method.name.to_string();
                match chains.iter_mut().find(|(existing, _)| *existing == name) {
                    Some((_, methods)) => methods.push(method),
                    None => chains.push((name, vec![method])),
                }
            }
            for (name, methods) in chains {
                class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
            }
            registry.set_model(model, Arc::new(class));
        }
        registry
    }

    /// A calendar record with cached values.
    async fn calendar_record(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("calendar.calendar").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.unwrap();
        recs
    }

    #[tokio::test]
    async fn test_get_default_calendar_user_values() {
        let registry = fixture_registry();
        let env = test_env(registry);
        let recs = env.model("calendar.calendar");
        let user = env.user();
        let values = super::super::ret_object(
            fn_of("_get_default_calendar_user_values")(
                &recs,
                &[super::super::rec_ids_value(&user).unwrap()],
                &Object::new(),
                &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0),
            )
            .await
            .unwrap(),
            "values",
        )
        .unwrap();
        assert_eq!(values.get("user_id"), Some(&v!(env.uid())));
        assert_eq!(values.get("access_role"), Some(&v!("owner")));
        assert_eq!(values.get("is_filter_active"), Some(&v!(true)));
        assert_eq!(values.get("is_filter_checked"), Some(&v!(true)));
        assert_eq!(values.get("name"), Some(&v!("Calendar")));
    }

    #[tokio::test]
    async fn test_default_calendar_user_ids_is_a_create_command() {
        let registry = fixture_registry();
        let env = test_env(registry);
        let recs = env.model("calendar.calendar");
        let default = super::super::ret_value(
            fn_of("_default_calendar_user_ids")(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
                .await
                .unwrap(),
            "default",
        )
        .unwrap();
        // `[Command.create({...})]` — the `(0, 0, values)` triple
        let default = default.as_slice().unwrap();
        let command = default.first().unwrap().as_slice().unwrap();
        assert_eq!(command[0], v!(0));
        assert_eq!(command[1], v!(0));
        let values = command[2].as_object().unwrap();
        assert_eq!(values.get("access_role"), Some(&v!("owner")));
    }

    #[tokio::test]
    async fn test_unlink_except_primary_rejects_primary_calendars() {
        let env = test_env(fixture_registry());
        // a membership record marked primary, cached on the calendar
        let membership = env.model("calendar.user").browse(vec![Id::Db(5)]);
        membership.update_cache(vals! {"is_primary": true}, false).await.unwrap();
        let recs = calendar_record(&env, 1, vals! {"calendar_user_ids": v!([5])}).await;
        let err = recs.call("_unlink_except_primary", &[], &Object::new()).await.unwrap_err();
        assert!(
            format!("{err}").contains("A primary calendar cannot be deleted."),
            "unexpected error: {err}"
        );
        // a non-primary membership passes
        membership.update_cache(vals! {"is_primary": false}, false).await.unwrap();
        recs.call("_unlink_except_primary", &[], &Object::new()).await.unwrap();
    }

    #[tokio::test]
    async fn test_write_rejects_the_privacy_change_of_a_foreign_calendar() {
        // uid 2, no superuser: the calendar is owned by user 9 (cached, so the
        // compute — and its calendar.user search — never runs), and
        // `env.user != calendar.owner_id` holds
        let registry = fixture_registry();
        let env = Environment::new(Cursor::null("calendar_calendar_test"), 2, Object::new(), false, Arc::new(registry))
            .expect("environment");
        let recs = calendar_record(&env, 1, vals! {"owner_id": 9}).await;
        let err = recs
            .call("write", &[Value::Object(vals! {"calendar_default_privacy": "public"})], &Object::new())
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("You are not allowed to change the default privacy of a calendar you do not own."),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn test_write_skips_the_owner_check_in_superuser_mode() {
        // su: the blacklist check is skipped entirely
        let env = test_env(fixture_registry());
        let recs = calendar_record(&env, 1, vals! {}).await;
        let _ = recs.call("write", &[Value::Object(vals! {"calendar_default_privacy": "public"})], &Object::new()).await;
    }

    #[tokio::test]
    async fn test_get_public_writable_fields_is_empty() {
        let registry = fixture_registry();
        let env = test_env(registry);
        let recs = env.model("calendar.calendar");
        let fields = super::super::ret_value(
            fn_of("_get_public_writable_fields")(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
                .await
                .unwrap(),
            "fields",
        )
        .unwrap();
        assert_eq!(fields, v!([]));
    }

    #[tokio::test]
    async fn test_add_filter_to_list_toggles_and_checks() {
        let env = test_env(fixture_registry());
        let membership = env.model("calendar.user").browse(vec![Id::Db(5)]);
        membership.update_cache(vals! {"is_filter_active": false, "is_filter_checked": false}, false).await.unwrap();
        let recs = calendar_record(&env, 1, vals! {"calendar_user_id": 5}).await;
        recs.call("add_filter_to_list", &[], &Object::new()).await.unwrap();
        assert_eq!(membership.get("is_filter_active").await.unwrap(), v!(true));
        assert_eq!(membership.get("is_filter_checked").await.unwrap(), v!(true));
    }
}
