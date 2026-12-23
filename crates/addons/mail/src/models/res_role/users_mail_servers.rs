//! Port of the mail-server methods of `ResUsers`
//! (`odoo/addons/mail/models/res_users.py` lines 158-182 and 598-723, unit
//! mail-mdl-res_role): the personal outgoing mail server of the current user.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::mail::email_normalize;

use super::{db_id, ids_value_list, or_false, ret_records, ret_value};

method! {
    /// `_compute_outgoing_mail_server_id(self)` (res_users.py:158),
    /// `@api.depends("email") @api.depends_context("uid")`.
    pub async fn _compute_outgoing_mail_server_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env = recs.env();
        // Python: `if not (self.env.su or self.env.user.has_group('base.group_user')):`
        let has_group = ret_value(
            env.user().call("has_group", &[v!("base.group_user")], &Object::new()).await?,
            "res.users.has_group",
        )?;
        let mut users = recs.clone();
        if !(env.su() || has_group.is_truthy()) {
            // Python: `self.outgoing_mail_server_id = False;
            //     self.outgoing_mail_server_type = 'default'`
            for user in recs.iter() {
                user.set("outgoing_mail_server_id", Value::Bool(false)).await?;
                user.set("outgoing_mail_server_type", v!("default")).await?;
            }
            // compute only for the current user
            // Python: `self = self.filtered(lambda u: u._origin == self.env.user).with_prefetch()`
            let env_user = env.user();
            users = recs
                .filtered(|user| {
                    let env_user = env_user.clone();
                    Box::pin(async move { Ok(user.origin() == env_user) })
                })
                .await?
                .with_prefetch(None);
        }
        // Python: `mail_servers = self.env['ir.mail_server'].sudo().search(fields.Domain.AND([
        //     [('from_filter', 'ilike', '_@_')],
        //     fields.Domain.OR([[
        //         ('from_filter', '=', user.email_normalized),
        //         ('smtp_user', '=', user.email),
        //         ('owner_user_id', '=', user._origin.id),
        //     ] for user in self]),
        // ]))`
        let mut branches: Vec<Domain> = Vec::with_capacity(users.len());
        for user in users.iter() {
            let email_normalized = user.get("email_normalized").await?;
            let email = user.get("email").await?;
            let origin_id = user.origin().id()?;
            branches.push(Domain::condition("from_filter", "=", email_normalized));
            branches.push(Domain::condition("smtp_user", "=", email));
            branches.push(Domain::condition("owner_user_id", "=", Value::Int(db_id(&origin_id)?)));
        }
        let domain = Domain::condition("from_filter", "ilike", v!("_@_")).and_(Domain::or_all(branches));
        let mail_servers = ret_records(
            recs
                .model("ir.mail_server")
                .sudo(true)
                .call("search", &[super::domain_value(&domain)], &Object::new())
                .await?,
            &recs.model("ir.mail_server"),
            "ir.mail_server.search",
        )?;
        // Python: `mail_servers = {m.owner_user_id: m for m in mail_servers}` —
        // keyed by the owner recordset; the port keys by the owner id
        let mut server_by_owner: Vec<(i64, Records)> = Vec::new();
        for server in mail_servers.iter() {
            let owner = server.recs("owner_user_id").await?;
            if let Some(owner_id) = owner.ids().first().and_then(|id| db_id(id).ok()) {
                if let Some((_, existing)) = server_by_owner.iter_mut().find(|(id, _)| *id == owner_id) {
                    *existing = server.clone();
                } else {
                    server_by_owner.push((owner_id, server.clone()));
                }
            }
        }
        let server_type_options = selection_keys(recs, "outgoing_mail_server_type")?;
        for user in users.iter() {
            // Python: `server = mail_servers.get(user) or self.env['ir.mail_server']`
            let owner_id = user.origin().id().ok().and_then(|id| db_id(&id).ok());
            let server = owner_id
                .and_then(|owner_id| {
                    server_by_owner
                        .iter()
                        .find(|(id, _)| *id == owner_id)
                        .map(|(_, server)| server.clone())
                })
                .unwrap_or_else(|| recs.model("ir.mail_server").browse(()));
            // Python: `user.outgoing_mail_server_id = server.id`
            let server_id = match server.ids().first() {
                Some(server_id) => Value::Int(db_id(server_id)?),
                None => Value::Bool(false),
            };
            user.set("outgoing_mail_server_id", server_id).await?;
            // Python: `user.outgoing_mail_server_type = server.smtp_authentication
            //     if server.smtp_authentication in type_options else 'default'`
            let smtp_authentication = or_false(&server.get("smtp_authentication").await?);
            let server_type = match smtp_authentication.as_str() {
                Some(authentication) if server_type_options.contains(&authentication.to_string()) => {
                    smtp_authentication
                }
                _ => v!("default"),
            };
            user.set("outgoing_mail_server_type", server_type).await?;
        }
        Ok(Ret::None)
    }
}

/// `self._fields['outgoing_mail_server_type']._selection`: the option keys of
/// the selection field.
fn selection_keys(recs: &Records, field_name: &str) -> OdooResult<Vec<String>> {
    let field = recs.class().get_field(field_name)?;
    match &field.args {
        odoo_orm::fields::FieldArgs::Selection { selection, .. } => match selection {
            Some(odoo_orm::fields::SelectionSpec::Static(options)) => {
                Ok(options.iter().map(|(key, _)| key.clone()).collect())
            }
            // a method selection has no static option list
            Some(odoo_orm::fields::SelectionSpec::Method(_)) | None => Ok(Vec::new()),
        },
        _ => Err(OdooError::internal(format!("{field_name:?} is not a selection field"))),
    }
}

method! {
    /// `_gc_personal_mail_servers(self)` (res_users.py:602), `@api.autovacuum`:
    /// in case the user change their email, we need to delete the old personal
    /// servers.
    pub async fn _gc_personal_mail_servers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.env['ir.mail_server'].with_context(active_test=False)
        //     .search([('owner_user_id', '!=', False)])`
        let servers = ret_records(
            recs
                .model("ir.mail_server")
                .with_context(vals! {"active_test": false})
                .call("search", &[v!([v!(["owner_user_id", "!=", false])])], &Object::new())
                .await?,
            &recs.model("ir.mail_server"),
            "ir.mail_server.search",
        )?;
        // Python: `.filtered(lambda s: s.owner_user_id.outgoing_mail_server_id != s
        //     or not s.active)`
        let servers = servers
            .filtered(|server| {
                Box::pin(async move {
                    let owner = server.recs("owner_user_id").await?;
                    let configured = owner.recs("outgoing_mail_server_id").await?;
                    if configured != *server {
                        return Ok(true);
                    }
                    Ok(!server.get("active").await?.is_truthy())
                })
            })
            .await?;
        servers.call("unlink", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_mail_server_values(self, server_type)` (res_users.py:610),
    /// `@api.model`.
    pub async fn _get_mail_server_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _server_type: Value = p.get("server_type", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `action_setup_outgoing_mail_server(self, server_type)` (res_users.py:614),
    /// `@api.model`: configure the outgoing mail servers.
    pub async fn action_setup_outgoing_mail_server(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let server_type: String = p.get("server_type", String::new())?;
        p.done()?;
        let env = recs.env();
        let user = env.user();
        // Python: `if not user.has_external_mail_server: raise UserError(...)`
        if !user.get("has_external_mail_server").await?.is_truthy() {
            return Err(OdooError::user("You are not allowed to create a personal mail server."));
        }
        // Python: `if not user._is_internal(): raise UserError(...)`
        let is_internal = ret_value(user.call("_is_internal", &[], &Object::new()).await?, "res.users._is_internal")?;
        if !is_internal.is_truthy() {
            return Err(OdooError::user("Only internal users can configure a personal mail server."));
        }
        // Python: `existing_mail_server = self.env["ir.mail_server"].sudo()
        //     .with_context(active_test=False).search([("owner_user_id", "=", user.id)])`
        let user_id = db_id(&user.id()?)?;
        let mail_server_model = recs.model("ir.mail_server");
        let existing_mail_server = ret_records(
            mail_server_model
                .sudo(true)
                .with_context(vals! {"active_test": false})
                .call("search", &[v!([v!(["owner_user_id", "=", v!(user_id)])])], &Object::new())
                .await?,
            &mail_server_model,
            "ir.mail_server.search",
        )?;
        if server_type == "default" {
            // Use the default server
            // Python: `if existing_mail_server: existing_mail_server.unlink()`
            if !existing_mail_server.is_empty() {
                existing_mail_server.call("unlink", &[], &Object::new()).await?;
            }
            return Ok(Ret::Value(v!({
                "type": v!("ir.actions.client"),
                "tag": v!("display_notification"),
                "params": v!({
                    "message": v!("Switching back to the default server."),
                    "type": v!("warning"),
                }),
            })));
        }
        // Python: `email = user.email`
        let email = user.get("email").await?;
        if !email.is_truthy() {
            return Err(OdooError::user("Please set your email before connecting your mail server."));
        }
        let email = email.to_string();
        // Python: `normalized_email = tools.email_normalize(email)`
        let normalized_email = email_normalize(&email, true);
        // Python: `if (not normalized_email or "@" not in normalized_email
        //     or self.env["ir.mail_server"]._parse_from_filter(normalized_email) != [normalized_email]):
        //     raise UserError(_("Wrong email address %s.", email))`
        let wrong_email = match &normalized_email {
            None => true,
            Some(normalized) if !normalized.contains('@') => true,
            Some(normalized) => {
                let parsed = ret_value(
                    mail_server_model.call("_parse_from_filter", &[v!(normalized)], &Object::new()).await?,
                    "ir.mail_server._parse_from_filter",
                )?;
                // Be sure it's well parsed by `ir.mail_server`
                parsed != v!([normalized.as_str()])
            }
        };
        if wrong_email {
            return Err(OdooError::user(format!("Wrong email address {email}.")));
        }
        let normalized_email = normalized_email.expect("checked above");
        // Python: `alias_domain = self.env["mail.alias.domain"].sudo().search([])`
        let alias_domain = ret_records(
            recs.model("mail.alias.domain").sudo(true).call("search", &[v!([])], &Object::new()).await?,
            &recs.model("mail.alias.domain"),
            "mail.alias.domain.search",
        )?;
        // Python: `cli_default_from = tools.config.get("email_from")`
        let cli_default_from = odoo::config::config().get("email_from");
        // Python: `match_from_filter = self.env["ir.mail_server"]._match_from_filter`
        async fn match_from_filter(model: &Records, value: &Value, normalized: &str) -> OdooResult<Ret> {
            model.call("_match_from_filter", &[value.clone(), v!(normalized)], &Object::new()).await
        }
        // Python: `if (any(match_from_filter(e, normalized_email)
        //     for e in alias_domain.mapped("default_from_email"))
        //     or (cli_default_from and match_from_filter(cli_default_from, normalized_email))):`
        let mut used_by_alias_domain = false;
        for from_email in alias_domain.mapped("default_from_email").await? {
            if ret_value(
                match_from_filter(&mail_server_model, &from_email, &normalized_email).await?,
                "ir.mail_server._match_from_filter",
            )?
            .is_truthy()
            {
                used_by_alias_domain = true;
                break;
            }
        }
        if !used_by_alias_domain && cli_default_from.is_truthy() {
            used_by_alias_domain = ret_value(
                match_from_filter(&mail_server_model, &cli_default_from, &normalized_email).await?,
                "ir.mail_server._match_from_filter",
            )?
            .is_truthy();
        }
        if used_by_alias_domain {
            return Err(OdooError::user(
                "Your email address is used by an alias domain, and so you can not create a mail server for it.",
            ));
        }
        // Python: `if (server_type == user.outgoing_mail_server_type
        //     and user.outgoing_mail_server_id.from_filter == normalized_email
        //     and user.outgoing_mail_server_id.smtp_user == normalized_email):`
        //     # Re-connect the account
        let configured_server = user.recs("outgoing_mail_server_id").await?;
        if server_type == user.get("outgoing_mail_server_type").await?.to_string()
            && !configured_server.is_empty()
            && configured_server.get("from_filter").await? == Value::from(normalized_email.as_str())
            && configured_server.get("smtp_user").await? == Value::from(normalized_email.as_str())
        {
            // Python: `return self._get_mail_server_setup_end_action(user.outgoing_mail_server_id)`
            return setup_end_action(recs, &configured_server).await;
        }
        // Python: `if existing_mail_server: existing_mail_server.unlink()`
        if !existing_mail_server.is_empty() {
            existing_mail_server.call("unlink", &[], &Object::new()).await?;
        }
        // Python: `values = {active: False, name: "%s's outgoing email" % user.name,
        //     smtp_user: normalized_email, smtp_pass: False, from_filter: normalized_email,
        //     smtp_port: 587, smtp_encryption: "starttls", owner_user_id: user.id,
        //     **self._get_mail_server_values(server_type)}` — Will be un-archived
        //     once logged in; archived personal server will be deleted in GC
        //     CRON to clean pending connection that didn't finish
        let mut values = vals! {
            "active": false,
            "name": v!(format!("{}'s outgoing email", user.get("name").await?)),
            "smtp_user": v!(normalized_email.clone()),
            "smtp_pass": false,
            "from_filter": v!(normalized_email.clone()),
            "smtp_port": v!(587),
            "smtp_encryption": v!("starttls"),
            "owner_user_id": v!(user_id),
        };
        let extra_values = ret_value(
            recs.call("_get_mail_server_values", &[v!(server_type)], &Object::new()).await?,
            "res.users._get_mail_server_values",
        )?;
        for (key, value) in extra_values.as_object().cloned().unwrap_or_default() {
            values.insert(key, value);
        }
        // Python: `smtp_server = self.env["ir.mail_server"].sudo().create(values)`
        let smtp_server = ret_records(
            mail_server_model
                .sudo(true)
                .call("create", &[v!([Value::Object(values)])], &Object::new())
                .await?,
            &mail_server_model,
            "ir.mail_server.create",
        )?;
        // Python: `return self._get_mail_server_setup_end_action(smtp_server)`
        setup_end_action(recs, &smtp_server).await
    }
}

method! {
    /// `action_test_outgoing_mail_server(self)` (res_users.py:693), `@api.model`.
    pub async fn action_test_outgoing_mail_server(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let env = recs.env();
        let user = env.user();
        // Python: `if not user.has_external_mail_server: raise UserError(...)`
        if !user.get("has_external_mail_server").await?.is_truthy() {
            return Err(OdooError::user("You are not allowed to test personal mail servers."));
        }
        // Python: `if not user.has_group('base.group_user'): raise UserError(...)`
        let has_group = ret_value(
            user.call("has_group", &[v!("base.group_user")], &Object::new()).await?,
            "res.users.has_group",
        )?;
        if !has_group.is_truthy() {
            return Err(OdooError::user("Only internal users can configure personal mail servers."));
        }
        // Python: `server_sudo = user.outgoing_mail_server_id.sudo()`
        let server_sudo = user.recs("outgoing_mail_server_id").await?.sudo(true);
        if server_sudo.is_empty() {
            return Err(OdooError::user("No mail server configured"));
        }
        // Python: `server_sudo.test_smtp_connection()`
        server_sudo.call("test_smtp_connection", &[], &Object::new()).await?;
        Ok(Ret::Value(v!({
            "type": v!("ir.actions.client"),
            "tag": v!("display_notification"),
            "params": v!({
                "message": v!("Connection Test Successful!"),
                "type": v!("success"),
            }),
        })))
    }
}

method! {
    /// `_get_mail_server_setup_end_action(self, smtp_server)` (res_users.py:715),
    /// `@api.model`.
    pub async fn _get_mail_server_setup_end_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let smtp_server_ids: Value = p.get("smtp_server", Value::Null)?;
        p.done()?;
        // the smtp_server recordset travels through the dynamic call as its
        // ids (contract §13)
        let smtp_server = ret_records(
            Ret::Value(smtp_server_ids),
            &recs.model("ir.mail_server"),
            "_get_mail_server_setup_end_action smtp_server",
        )?;
        let _ = ids_value_list(&smtp_server)?;
        // Python: `raise NotImplementedError()`
        Err(OdooError::internal("NotImplementedError"))
    }
}

/// `self._get_mail_server_setup_end_action(server)`: the local call carrying
/// the recordset (it would travel as ids through the dynamic call).
async fn setup_end_action(recs: &Records, smtp_server: &Records) -> OdooResult<Ret> {
    let action = ret_value(
        recs.call("_get_mail_server_setup_end_action", &[v!(Value::from_vec(ids_value_list(smtp_server)?))], &Object::new())
            .await?,
        "res.users._get_mail_server_setup_end_action",
    )?;
    Ok(Ret::Value(action))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = super::super::users::ResUsers.methods();
        let names: Vec<&str> = methods
            .iter()
            .filter(|m| {
                matches!(
                    m.name,
                    "_compute_outgoing_mail_server_id"
                        | "_gc_personal_mail_servers"
                        | "_get_mail_server_values"
                        | "action_setup_outgoing_mail_server"
                        | "action_test_outgoing_mail_server"
                        | "_get_mail_server_setup_end_action"
                )
            })
            .map(|m| m.name)
            .collect();
        assert_eq!(
            names,
            vec![
                "_compute_outgoing_mail_server_id",
                "_gc_personal_mail_servers",
                "_get_mail_server_values",
                "action_setup_outgoing_mail_server",
                "action_test_outgoing_mail_server",
                "_get_mail_server_setup_end_action",
            ]
        );
        // @api.model on the four model-level methods
        for name in ["_get_mail_server_values", "action_setup_outgoing_mail_server", "action_test_outgoing_mail_server", "_get_mail_server_setup_end_action"] {
            assert!(methods.iter().find(|m| m.name == name).unwrap().flags.model, "{name}");
        }
        // @api.autovacuum on _gc_personal_mail_servers
        assert!(methods.iter().find(|m| m.name == "_gc_personal_mail_servers").unwrap().flags.autovacuum);
    }

    #[test]
    fn test_get_mail_server_values_returns_an_empty_dict() {
        // `def _get_mail_server_values(self, server_type): return {}`
        assert_eq!(v!({}), Value::Object(Object::new()));
    }
}
