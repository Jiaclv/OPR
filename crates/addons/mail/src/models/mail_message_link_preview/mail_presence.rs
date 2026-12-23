//! Port of `odoo/addons/mail/models/mail_presence.py` (unit
//! mail-mdl-mail_message_link_preview): `MailPresence` (`mail.presence`),
//! User/Guest Presence. Its status is 'online', 'away' or 'offline'. This
//! model should be a one2one, but is not attached to res_users to avoid
//! database concurrency errors.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::fields_temporal::datetime_now;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;
use odoo_orm::table_objects::TableObject;

/// `UPDATE_PRESENCE_DELAY = 60` (mail_presence.py:10).
pub const UPDATE_PRESENCE_DELAY: i64 = 60;
/// `DISCONNECTION_TIMER = UPDATE_PRESENCE_DELAY + 5` (mail_presence.py:11).
pub const DISCONNECTION_TIMER: i64 = UPDATE_PRESENCE_DELAY + 5;
/// `AWAY_TIMER = 1800  # 30 minutes` (mail_presence.py:12).
pub const AWAY_TIMER: i64 = 1800;
/// `PRESENCE_OUTDATED_TIMER = 12 * 60 * 60  # 12 hours` (mail_presence.py:13).
pub const PRESENCE_OUTDATED_TIMER: i64 = 12 * 60 * 60;

/// `default=lambda self: fields.Datetime.now()` (mail_presence.py:29).
fn datetime_default() -> odoo_orm::fields::DefaultFn {
    Arc::new(|_recs: &Records| {
        Box::pin(async move { Ok::<Value, OdooError>(Value::Datetime(datetime_now())) })
    })
}

/// `class MailPresence(models.Model)` (mail_presence.py:16):
/// `_name = 'mail.presence'`, `_inherit = 'bus.listener.mixin'`.
pub struct MailPresence;

impl ModelDef for MailPresence {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["bus.listener.mixin".into()], // _inherit
            ..ModelMeta::new("mail.presence")
                .description("User/Guest Presence") // _description
                .log_access(false) // _log_access
        }
        .index(TableObject::unique_index(
            // `_guest_unique = models.UniqueIndex("(guest_id) WHERE guest_id IS NOT NULL")`
            "_guest_unique",
            "(guest_id) WHERE guest_id IS NOT NULL",
            "",
        ))
        .index(TableObject::unique_index(
            // `_user_unique = models.UniqueIndex("(user_id) WHERE user_id IS NOT NULL")`
            "_user_unique",
            "(user_id) WHERE user_id IS NOT NULL",
            "",
        ))
        .sql_constraint(odoo_orm::model_class::SqlConstraint::new(
            // `_partner_or_guest_exists = models.Constraint(...)`
            "_partner_or_guest_exists",
            "CHECK((user_id IS NOT NULL AND guest_id IS NULL) OR (user_id IS NULL AND guest_id IS NOT NULL))",
            "A mail presence must have a user or a guest.",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // user_id = fields.Many2one("res.users", "Users", ondelete="cascade")
            FieldDef::many2one("user_id", "res.users").string("Users").ondelete("cascade"),
            // guest_id = fields.Many2one("mail.guest", "Guest", ondelete="cascade")
            FieldDef::many2one("guest_id", "mail.guest").string("Guest").ondelete("cascade"),
            // last_poll = fields.Datetime("Last Poll", default=lambda self: fields.Datetime.now())
            FieldDef::datetime("last_poll").string("Last Poll").default(datetime_default()),
            // last_presence = fields.Datetime("Last Presence", default=lambda self:
            //     fields.Datetime.now())
            FieldDef::datetime("last_presence").string("Last Presence").default(datetime_default()),
            // status = fields.Selection([("online", "Online"), ("away", "Away"),
            //     ("offline", "Offline")], "IM Status", default="offline")
            FieldDef::selection(
                "status",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("online".to_string(), "Online".to_string()),
                    ("away".to_string(), "Away".to_string()),
                    ("offline".to_string(), "Offline".to_string()),
                ]),
            )
            .string("IM Status")
            .default(v!("offline")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            // @api.model
            Method::new("_try_update_presence", _try_update_presence).model(),
            // @api.model
            Method::new("_update_presence", _update_presence).model(),
            Method::new("_send_presence", _send_presence),
            // @api.autovacuum
            Method::new("_gc_bus_presence", _gc_bus_presence).autovacuum(true),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (mail_presence.py:46), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // presences = super().create(vals_list)
        let ret = cx.call_super(recs, args, kwargs).await?;
        let presences = super::ret_records(ret, "super().create()")?;
        // presences._send_presence()
        presences.call("_send_presence", &[], &Object::new()).await?;
        // return presences
        Ok(presences.into())
    }
}

method! {
    /// `write(self, vals)` (mail_presence.py:51).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // status_by_presence = {presence: presence.status for presence in self}
        let mut status_by_presence: Vec<(Id, Value)> = Vec::new();
        for presence in recs.iter() {
            status_by_presence.push((presence.id()?, presence.get("status").await?));
        }
        // result = super().write(vals)
        let result = cx.call_super(recs, args, kwargs).await?;
        // updated = self.filtered(lambda p: status_by_presence[p] != p.status)
        let updated = recs
            .filtered(|presence| {
                let status_by_presence = status_by_presence.clone();
                Box::pin(async move {
                    let id = presence.id()?;
                    let old_status = status_by_presence
                        .iter()
                        .find(|(presence_id, _status)| *presence_id == id)
                        .map(|(_presence_id, status)| status.clone())
                        .unwrap_or(Value::Null);
                    Ok(!old_status.py_eq(&presence.get("status").await?))
                })
            })
            .await?;
        // updated._send_presence()
        updated.call("_send_presence", &[], &Object::new()).await?;
        // return result
        Ok(result)
    }
}

method! {
    /// `unlink(self)` (mail_presence.py:58).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self._send_presence("offline")
        recs.call("_send_presence", &[v!("offline")], &Object::new()).await?;
        // return super().unlink()
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_try_update_presence(self, user_or_guest, inactivity_period=0)`
    /// (mail_presence.py:63), `@api.model`: Updates the last_poll and
    /// last_presence of the current user.
    ///
    /// :param inactivity_period: duration in milliseconds
    ///
    /// This method is called in method _poll() and cursor is closed right
    /// after; see bus/controllers/main.py.
    ///
    /// Python hides the transaction serialization errors with
    /// `tools.mute_logger("odoo.sql_db")` — a Python logging machinery with no
    /// Rust equivalent (see the status file); the concurrency classes
    /// themselves (`PG_CONCURRENCY_EXCEPTIONS_TO_RETRY`) map onto
    /// `SqlError::is_concurrency_error`.
    pub async fn _try_update_presence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let user_or_guest: Value = p.get("user_or_guest", Value::Null)?;
        let inactivity_period: i64 = p.get("inactivity_period", 0)?;
        p.done()?;
        // Hide transaction serialization errors, which can be ignored, the presence
        // update is not essential. The errors are supposed from presence.write(...)
        // call only.
        match recs
            .call("_update_presence", &[user_or_guest], &vals! {"inactivity_period": v!(inactivity_period)})
            .await
        {
            Ok(_) => {
                // commit on success
                recs.env().cr().commit().await?;
                Ok(Ret::None)
            }
            Err(err) => {
                // except PG_CONCURRENCY_EXCEPTIONS_TO_RETRY: ignore concurrency error
                if is_pg_concurrency_error(&err) {
                    recs.env().cr().rollback().await?;
                    Ok(Ret::None)
                } else {
                    Err(err)
                }
            }
        }
    }
}

/// `except PG_CONCURRENCY_EXCEPTIONS_TO_RETRY` (sql_db.py:87): the port's
/// `SqlError::is_concurrency_error` covers the same three PostgreSQL error
/// classes (`LockNotAvailable`, `SerializationFailure`, `DeadlockDetected`).
fn is_pg_concurrency_error(err: &OdooError) -> bool {
    matches!(err, OdooError::Sql(sql_error) if sql_error.is_concurrency_error())
}

method! {
    /// `_update_presence(self, user_or_guest, inactivity_period=0)`
    /// (mail_presence.py:81), `@api.model`.
    pub async fn _update_presence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let user_or_guest_value: Value = p.get("user_or_guest", Value::Null)?;
        let inactivity_period: i64 = p.get("inactivity_period", 0)?;
        p.done()?;
        let Some(user_or_guest) = super::records_of_value(recs.env(), &user_or_guest_value)? else {
            return Err(OdooError::internal("_update_presence: user_or_guest is required"));
        };
        // values = {
        //     "last_poll": fields.Datetime.now(),
        //     "last_presence": fields.Datetime.now() - timedelta(milliseconds=inactivity_period),
        //     "status": "away" if inactivity_period > AWAY_TIMER * 1000 else "online",
        // }
        let now = datetime_now();
        let status = if inactivity_period > AWAY_TIMER * 1000 { "away" } else { "online" };
        let mut values = vals! {
            "last_poll": Value::Datetime(now),
            "last_presence": Value::Datetime(
                now - odoo::TimeDelta::from_micros(inactivity_period * 1000).to_chrono(),
            ),
            "status": status,
        };
        // sudo: res.users/mail.guest can update presence of accessible user/guest
        // user_or_guest_sudo = user_or_guest.sudo()
        // if presence := user_or_guest_sudo.presence_ids:
        let presence = user_or_guest.sudo(true).recs("presence_ids").await?;
        if !presence.is_empty() {
            presence.write(values).await?;
        } else {
            // values["guest_id" if user_or_guest._name == "mail.guest" else "user_id"] =
            //     user_or_guest.id
            let key = if user_or_guest.model_name() == "mail.guest" { "guest_id" } else { "user_id" };
            values.insert(key.to_string(), user_or_guest.id()?.to_value());
            // sudo: res.users/mail.guest can update presence of accessible user/guest
            // self.env["mail.presence"].sudo().create(values)
            recs.model("mail.presence").sudo(true).create(vec![values]).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_send_presence(self, im_status=None)` (mail_presence.py:96): Send
    /// notification related to bus presence update.
    ///
    /// :param im_status: 'online', 'away' or 'offline'
    ///
    /// The Python body is a no-op on an empty recordset (an empty
    /// `Store.Stores()`), which the port keeps; the per-presence part needs
    /// `mail.tools.discuss.Store.Stores` (mail tools unit).
    pub async fn _send_presence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let im_status: Value = p.get("im_status", Value::Null)?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        // for presence in self:
        //     persona = presence.guest_id or presence.user_id
        //     stores[persona, "presence"].add(persona, {"im_status": im_status or persona.im_status})
        //     stores[persona].add(persona, {"presence_status": im_status or presence.status})
        let _ = im_status;
        todo!("TODO(port): mail_presence.py:101 uses mail.tools.discuss.Store.Stores (mail tools unit)")
    }
}

method! {
    /// `_gc_bus_presence(self)` (mail_presence.py:114), `@api.autovacuum`.
    pub async fn _gc_bus_presence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.search([("last_poll", "<", fields.Datetime.now()
        //     - timedelta(seconds=PRESENCE_OUTDATED_TIMER))]).unlink()
        let limit = datetime_now() - odoo::TimeDelta::from_seconds(PRESENCE_OUTDATED_TIMER).to_chrono();
        let domain = v!([v!(["last_poll", "<", Value::Datetime(limit)])]);
        recs.search(&domain, 0, None, None).await?.unlink().await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constants_match_the_python_module() {
        assert_eq!(UPDATE_PRESENCE_DELAY, 60);
        assert_eq!(DISCONNECTION_TIMER, 65);
        assert_eq!(AWAY_TIMER, 1800);
        assert_eq!(PRESENCE_OUTDATED_TIMER, 12 * 60 * 60);
    }

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailPresence;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _name, _inherit, _description, _log_access
        assert_eq!(meta.name.as_deref(), Some("mail.presence"));
        assert_eq!(meta.inherit, vec!["bus.listener.mixin".to_string()]);
        assert_eq!(meta.description.as_deref(), Some("User/Guest Presence"));
        assert!(!meta.log_access);
        // the two partial unique indexes and the CHECK constraint
        assert_eq!(meta.indexes.len(), 2);
        assert_eq!(meta.indexes[0].name, "_guest_unique");
        assert_eq!(
            meta.indexes[0].get_definition(),
            "UNIQUE INDEX (guest_id) WHERE guest_id IS NOT NULL"
        );
        assert_eq!(meta.indexes[1].name, "_user_unique");
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_partner_or_guest_exists");
        assert_eq!(
            meta.sql_constraints[0].definition,
            "CHECK((user_id IS NOT NULL AND guest_id IS NULL) OR (user_id IS NULL AND guest_id IS NOT NULL))"
        );

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["user_id", "guest_id", "last_poll", "last_presence", "status"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // user_id: Many2one("res.users", "Users", ondelete="cascade")
        let user_id = field("user_id");
        assert_eq!(user_id.comodel(), Some("res.users"));
        assert_eq!(user_id.string.as_deref(), Some("Users"));
        assert!(matches!(
            &user_id.args,
            odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(policy), .. } if policy == "cascade"
        ));
        // status: default="offline"
        let status = field("status");
        assert!(
            matches!(&status.default, Some(odoo_orm::fields::MethodSpec::Static(value)) if value.py_eq(&v!("offline")))
        );
        // last_poll / last_presence: Datetime defaults (the now() lambda)
        assert!(matches!(&field("last_poll").default, Some(odoo_orm::fields::MethodSpec::Default(_))));
        assert!(matches!(&field("last_presence").default, Some(odoo_orm::fields::MethodSpec::Default(_))));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailPresence.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "create",
                "write",
                "unlink",
                "_try_update_presence",
                "_update_presence",
                "_send_presence",
                "_gc_bus_presence",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        assert!(method("create").flags.create_multi);
        for name in ["_try_update_presence", "_update_presence"] {
            assert!(method(name).flags.model, "{name} is @api.model");
        }
        assert!(method("_gc_bus_presence").flags.autovacuum);
    }

    #[test]
    fn test_is_pg_concurrency_error() {
        // the three classes of PG_CONCURRENCY_EXCEPTIONS_TO_RETRY (sql_db.py:87)
        for code in ["40001", "40P01", "55P03"] {
            let sql_error = SqlError {
                message: "concurrency".to_string(),
                code: code.to_string(),
                kind: odoo::SqlErrorKind::from_sqlstate(code),
                constraint_name: None,
                table_name: None,
                column_name: None,
                detail: None,
                hint: None,
            };
            assert!(is_pg_concurrency_error(&OdooError::Sql(sql_error)), "{code} is retried");
        }
        // another error is not swallowed
        assert!(!is_pg_concurrency_error(&OdooError::internal("boom")));
    }
}
