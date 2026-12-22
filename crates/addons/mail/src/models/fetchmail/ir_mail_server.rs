//! Port of `odoo/addons/mail/models/ir_mail_server.py` (unit
//! mail-mdl-fetchmail): the `ir.mail_server` extension adding the personal
//! (owner-bound) mail servers, their template usage and the mail-defined
//! default from/bounce addresses.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;
use odoo_tools::mail::email_normalize;

use super::call_value;

/// `class IrMail_Server(models.Model)` (ir_mail_server.py:10): a pure
/// extension of `ir.mail_server`.
pub struct IrMailServer;

impl ModelDef for IrMailServer {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.mail_server"])
            // `_unique_owner_user_id = models.Constraint("UNIQUE(owner_user_id)", ...)`
            .sql_constraint(SqlConstraint::new(
                "unique_owner_user_id",
                "UNIQUE(owner_user_id)",
                "owner_user_id must be unique",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::one2many("mail_template_ids", "mail.template", "mail_server_id")
                .string("Mail template using this mail server")
                .readonly(true),
            FieldDef::many2one("owner_user_id", "res.users").string("Owner").copy(false),
            // Store the current time, and the number of emails we sent
            // Each minute, the time and the count will be reset
            // Used to throttle the number of emails we send for the personal
            // mail servers.
            FieldDef::datetime("owner_limit_time").string("Owner Limit Time").copy(false),
            FieldDef::integer("owner_limit_count").string("Owner Limit Count").copy(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_active_usages_compute", _active_usages_compute),
            Method::new("_get_default_bounce_address", _get_default_bounce_address).model(),
            Method::new("_get_default_from_address", _get_default_from_address).model(),
            Method::new("_get_test_email_from", _get_test_email_from),
            Method::new("_filter_mail_servers_fallback", _filter_mail_servers_fallback).model(),
            Method::new("_find_mail_server_allowed_domain", _find_mail_server_allowed_domain),
            Method::new("_check_forced_mail_server", _check_forced_mail_server),
            Method::new("_get_personal_mail_servers_limit", _get_personal_mail_servers_limit),
        ]
    }
}

odoo_orm::method! {
    /// `_active_usages_compute(self)` (ir_mail_server.py:34): complete the
    /// base usages with the mail templates using each server.
    ///
    /// The base implementation returns `{ir_mail_server.id: usage_str_list}`;
    /// the port carries it as a `Value::Object` keyed by the decimal string
    /// of the server id (see the base unit's status file).
    pub(super) async fn _active_usages_compute(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let Ret::Value(usages) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal(
                "ir.mail_server._active_usages_compute did not return a dict",
            ));
        };
        let mut usages = usages
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("ir.mail_server._active_usages_compute did not return a dict"))?;
        for record in recs.filtered_field("mail_template_ids").await?.iter() {
            let entry = usages
                .entry(super::db_id(&record.id()?)?.to_string())
                .or_insert_with(|| Value::from_vec(Vec::<Value>::new()));
            let mut list = entry.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            for template in record.recs("mail_template_ids").await?.iter() {
                let display_name = template.get("display_name").await?.to_string();
                // `self.env._('%s (Email Template)', t.display_name)`
                list.push(Value::from(format!("{display_name} (Email Template)")));
            }
            *entry = Value::from_vec(list);
        }
        Ok(Ret::Value(Value::Object(usages)))
    }
}

odoo_orm::method! {
    /// `@api.model def _get_default_bounce_address(self)` (ir_mail_server.py:44):
    /// compute the default bounce address; try to use the mail-defined config
    /// parameter bounce alias if set, then the base implementation.
    pub(super) async fn _get_default_bounce_address(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let bounce_email = recs.env().company().await?.get("bounce_email").await?;
        if bounce_email.is_truthy() {
            return Ok(Ret::Value(bounce_email));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `@api.model def _get_default_from_address(self)` (ir_mail_server.py:52):
    /// default from: try to use default_from defined on company's alias
    /// domain, then the base implementation.
    pub(super) async fn _get_default_from_address(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let default_from = recs.env().company().await?.get("default_from_email").await?;
        if default_from.is_truthy() {
            return Ok(Ret::Value(default_from));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_get_test_email_from(self)` (ir_mail_server.py:59): the email used to
    /// test the connection — the first complete email of `from_filter`, then
    /// the default from of a matching alias domain, then the fake
    /// `odoo@<domain>`, then the base implementation.
    pub(super) async fn _get_test_email_from(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let from_filter = recs.get("from_filter").await?.to_string();
        let from_filter_parts: Vec<String> = from_filter
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(String::from)
            .collect();
        if !from_filter_parts.is_empty() {
            // find first found complete email in filter parts
            if let Some(mail_from) = from_filter_parts.iter().find(|email| email.contains('@')) {
                return Ok(Ret::Value(Value::from(mail_from.clone())));
            }
            // the mail server is configured for a domain that matches the default email address
            let alias_domains = recs.model("mail.alias.domain").sudo(true).search(&v!([]), 0, None, None).await?;
            for alias_domain in alias_domains.iter() {
                let default_from_email = alias_domain.get("default_from_email").await?;
                let matches = call_value(
                    recs,
                    "_match_from_filter",
                    &[default_from_email.clone(), Value::from(from_filter.as_str())],
                    &Object::new(),
                )
                .await?;
                if matches.is_truthy() {
                    return Ok(Ret::Value(default_from_email));
                }
            }
            // fake default_from "odoo@domain"
            return Ok(Ret::Value(Value::from(format!("odoo@{}", from_filter_parts[0]))));
        }
        // no from_filter or from_filter is configured for a domain different that
        // the default_from of company's alias_domain -> fallback
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `@api.model def _filter_mail_servers_fallback(self, servers)`
    /// (ir_mail_server.py:81): keep only the servers no user owns. The port
    /// receives the servers as a list of ids and returns the filtered
    /// recordset (see the base unit's status file).
    pub(super) async fn _filter_mail_servers_fallback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let servers: Vec<i64> = p.get("servers", Vec::new())?;
        p.done()?;
        let servers = recs.browse(servers);
        let owned = servers.filtered_field("owner_user_id").await?;
        Ok(Ret::Records(servers.difference(&owned)?))
    }
}

odoo_orm::method! {
    /// `_find_mail_server_allowed_domain(self)` (ir_mail_server.py:84):
    /// restrict the search to 'public' servers — no owner.
    pub(super) async fn _find_mail_server_allowed_domain(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let domain = cx.call_super(recs, args, kwargs).await?;
        let Ret::Value(domain) = domain else {
            return Err(OdooError::internal(
                "ir.mail_server._find_mail_server_allowed_domain did not return a domain",
            ));
        };
        let domain = Domain::new(&domain)?.and_(Domain::leaf(&v!("owner_user_id"), &v!("="), &v!(false))?);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `_check_forced_mail_server(self, mail_server, allow_archived, smtp_from)`
    /// (ir_mail_server.py:90): refuse to force a personal mail server. The
    /// port receives the mail server by id, like the base implementation.
    pub(super) async fn _check_forced_mail_server(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_server_id: i64 = p.get("mail_server", 0)?;
        let allow_archived: bool = p.get("allow_archived", false)?;
        let smtp_from: Option<String> = p.opt("smtp_from")?;
        p.done()?;
        let mail_server = recs.sudo(true).browse(mail_server_id);
        cx.call_super(recs, args, kwargs).await?;
        check_forced_mail_server_impl(&mail_server, allow_archived, smtp_from.as_deref()).await?;
        Ok(Ret::None)
    }
}

/// The body of the owner checks of `_check_forced_mail_server`
/// (ir_mail_server.py:93-99), run after the base check.
async fn check_forced_mail_server_impl(
    mail_server: &Records,
    allow_archived: bool,
    smtp_from: Option<&str>,
) -> OdooResult<()> {
    let _ = allow_archived;
    if mail_server.get("owner_user_id").await?.is_truthy() {
        // `email_normalize(smtp_from) != mail_server.from_filter`: Python
        // compares the normalized address (None when invalid) with the field
        let from_filter = mail_server.get("from_filter").await?;
        let normalized = smtp_from.and_then(|from| email_normalize(from, true));
        let normalized_matches = match &normalized {
            Some(normalized) => from_filter.py_eq(&Value::from(normalized.as_str())),
            None => false,
        };
        if !normalized_matches {
            let display_name = mail_server.get("display_name").await?.to_string();
            return Err(OdooError::user(format!(
                "The server \"{display_name}\" cannot be forced as it belongs to a user."
            )));
        }
        if !mail_server.get("active").await?.is_truthy() {
            let display_name = mail_server.get("display_name").await?.to_string();
            return Err(OdooError::user(format!(
                "The server \"{display_name}\" cannot be forced as it belongs to a user and is archived."
            )));
        }
        let owner_server = mail_server.recs("owner_user_id").await?.recs("outgoing_mail_server_id").await?;
        if owner_server != *mail_server {
            let display_name = mail_server.get("display_name").await?.to_string();
            return Err(OdooError::user(format!(
                "The server \"{display_name}\" cannot be forced as the owner does not use it anymore."
            )));
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_get_personal_mail_servers_limit(self)` (ir_mail_server.py:101):
    /// return the number of email we can send in 1 minutes for this outgoing
    /// server. 0 fallbacks to 30 to avoid blocking servers.
    pub(super) async fn _get_personal_mail_servers_limit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let limit = call_value(
            &recs.model("ir.config_parameter").sudo(true),
            "get_int",
            &[v!("mail.server.personal.limit.minutes")],
            &Object::new(),
        )
        .await?
        .to_i64()
        .filter(|limit| *limit != 0)
        .unwrap_or(30);
        Ok(Ret::Value(v!(limit)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_registration() {
        let meta = IrMailServer.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.mail_server".to_string()]);
        // `_unique_owner_user_id = models.Constraint(...)`
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "unique_owner_user_id");
        assert_eq!(constraint.definition, "UNIQUE(owner_user_id)");
        assert_eq!(constraint.message, "owner_user_id must be unique");

        let fields = IrMailServer.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["mail_template_ids", "owner_user_id", "owner_limit_time", "owner_limit_count"]
        );
        let owner = fields.iter().find(|f| f.name == "owner_user_id").unwrap();
        assert_eq!(owner.comodel(), Some("res.users"));
        assert_eq!(owner.copy, Some(false));

        let methods = IrMailServer.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_active_usages_compute",
                "_get_default_bounce_address",
                "_get_default_from_address",
                "_get_test_email_from",
                "_filter_mail_servers_fallback",
                "_find_mail_server_allowed_domain",
                "_check_forced_mail_server",
                "_get_personal_mail_servers_limit",
            ]
        );
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        assert!(flags_of("_get_default_bounce_address").model);
        assert!(flags_of("_get_default_from_address").model);
        assert!(flags_of("_filter_mail_servers_fallback").model);
    }

    #[test]
    fn test_find_mail_server_allowed_domain_adds_the_owner_leaf() {
        // `super() & Domain('owner_user_id', '=', False)`: the TRUE domain
        // absorbs, the result is the single leaf
        let domain = Domain::true_().and_(Domain::leaf(&v!("owner_user_id"), &v!("="), &v!(false)).unwrap());
        let legacy = domain.iter_legacy();
        assert_eq!(
            legacy,
            vec![v!(["owner_user_id", "=", false])],
            "the port carries domains as their legacy (polish) list"
        );
    }
}
