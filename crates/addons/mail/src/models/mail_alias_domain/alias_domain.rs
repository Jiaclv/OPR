//! Port of `odoo/addons/mail/models/mail_alias_domain.py` (unit
//! mail-mdl-mail_alias_domain): `MailAliasDomain` (`mail.alias.domain`).

use std::collections::HashSet;
use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use regex::Regex;

use super::{call_value, db_id, vals_list_value};

/// `dot_atom_text` imported from `mail_alias.py` (mail_alias_domain.py:5).
/// Transcribed from unit mail-mdl-mail_activity_mixin
/// (`mail_activity_mixin/alias.rs`), which is not visible from a unit crate.
/// INTEGRATION: use `crate::models::mail_activity_mixin::alias::DOT_ATOM_TEXT`.
static DOT_ATOM_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z0-9!#$%&'*+\-/=?^_`{|}~]+(\.[a-zA-Z0-9!#$%&'*+\-/=?^_`{|}~]+)*$").unwrap());

/// `class MailAliasDomain(models.Model)` (mail_alias_domain.py:9): model alias
/// domains, now company-specific. Alias domains are email domains used to
/// receive emails through catchall and bounce aliases, as well as using
/// mail.alias records to redirect email replies.
///
/// This replaces ``mail.alias.domain`` configuration parameter use until v16.
pub struct MailAliasDomain;

impl ModelDef for MailAliasDomain {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.alias.domain")     // _name
            .description("Email Domain")         // _description
            .order("sequence ASC, id ASC")       // _order
            .sql_constraint(SqlConstraint::new(
                // `_bounce_email_uniques = models.Constraint(...)` (the attribute
                // name is the constraint name, `__set_name__`)
                "_bounce_email_uniques",
                "UNIQUE(bounce_alias, name)",
                "Bounce emails should be unique",
            ))
            .sql_constraint(SqlConstraint::new(
                // `_catchall_email_uniques = models.Constraint(...)`
                "_catchall_email_uniques",
                "UNIQUE(catchall_alias, name)",
                "Catchall emails should be unique",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name")
                .string("Name")
                .required(true)
                .copy(true)
                .help("Email domain e.g. 'example.com' in 'odoo@example.com'"),
            FieldDef::one2many("company_ids", "res.company", "alias_domain_id")
                .string("Companies")
                .help("Companies using this domain as default for sending mails"),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::char("bounce_alias")
                .string("Bounce Alias")
                .default(v!("bounce"))
                .required(true)
                .help("Local-part of email used for Return-Path used when emails bounce e.g. 'bounce' in 'bounce@example.com'"),
            FieldDef::char("bounce_email").string("Bounce Email").compute("_compute_bounce_email"),
            FieldDef::char("catchall_alias")
                .string("Catchall Alias")
                .default(v!("catchall"))
                .required(true)
                .help("Local-part of email used for Reply-To to catch answers e.g. 'catchall' in 'catchall@example.com'"),
            FieldDef::char("catchall_email").string("Catchall Email").compute("_compute_catchall_email"),
            FieldDef::char("default_from")
                .string("Default From Alias")
                .default(v!("notifications"))
                .help("Default from when it does not match outgoing server filters. Can be either a local-part e.g. 'notifications' either a complete email address e.g. 'notifications@example.com' to override all outgoing emails."),
            FieldDef::char("default_from_email").string("Default From").compute("_compute_default_from_email"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('bounce_alias', 'name')
            Method::new("_compute_bounce_email", _compute_bounce_email).depends(&["bounce_alias", "name"]),
            // @api.depends('catchall_alias', 'name')
            Method::new("_compute_catchall_email", _compute_catchall_email).depends(&["catchall_alias", "name"]),
            // @api.depends('default_from', 'name')
            Method::new("_compute_default_from_email", _compute_default_from_email)
                .depends(&["default_from", "name"]),
            // @api.constrains('bounce_alias', 'catchall_alias')
            Method::new("_check_bounce_catchall_uniqueness", _check_bounce_catchall_uniqueness)
                .constrains(&["bounce_alias", "catchall_alias"]),
            // @api.constrains('name')
            Method::new("_check_name", _check_name).constrains(&["name"]),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_check_default_from_not_used_by_users", _check_default_from_not_used_by_users),
            // @api.model
            Method::new("_sanitize_configuration", _sanitize_configuration).model(),
            // @api.model
            Method::new("_find_aliases", _find_aliases).model(),
            // @api.model
            Method::new("_migrate_icp_to_domain", _migrate_icp_to_domain).model(),
        ]
    }
}

method! {
    /// `_compute_bounce_email(self)` (mail_alias_domain.py:55),
    /// `@api.depends('bounce_alias', 'name')`.
    pub async fn _compute_bounce_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for domain in recs.iter() {
            domain.set("bounce_email", "").await?;
        }
        for domain in recs.filtered_field("bounce_alias").await?.iter() {
            // Python: `domain.bounce_email = f'{domain.bounce_alias}@{domain.name}'`
            let bounce_alias = domain.get("bounce_alias").await?.to_string();
            let name = domain.get("name").await?.to_string();
            domain.set("bounce_email", format!("{bounce_alias}@{name}")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_catchall_email(self)` (mail_alias_domain.py:61),
    /// `@api.depends('catchall_alias', 'name')`.
    pub async fn _compute_catchall_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for domain in recs.iter() {
            domain.set("catchall_email", "").await?;
        }
        for domain in recs.filtered_field("catchall_alias").await?.iter() {
            // Python: `domain.catchall_email = f'{domain.catchall_alias}@{domain.name}'`
            let catchall_alias = domain.get("catchall_alias").await?.to_string();
            let name = domain.get("name").await?.to_string();
            domain.set("catchall_email", format!("{catchall_alias}@{name}")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_default_from_email(self)` (mail_alias_domain.py:67),
    /// `@api.depends('default_from', 'name')`: default from may be a valid
    /// complete email and not only a left-part like bounce or catchall
    /// aliases. Adding domain name should therefore be done only if
    /// necessary.
    pub async fn _compute_default_from_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for domain in recs.iter() {
            domain.set("default_from_email", "").await?;
        }
        for domain in recs.filtered_field("default_from").await?.iter() {
            let default_from = domain.get("default_from").await?;
            if default_from.to_string().contains('@') {
                domain.set("default_from_email", default_from.clone()).await?;
            } else {
                // Python: `domain.default_from_email = f'{domain.default_from}@{domain.name}'`
                let name = domain.get("name").await?.to_string();
                domain.set("default_from_email", format!("{}@{name}", default_from.to_string())).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_bounce_catchall_uniqueness(self)` (mail_alias_domain.py:78),
    /// `@api.constrains('bounce_alias', 'catchall_alias')`.
    pub async fn _check_bounce_catchall_uniqueness(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `names = self.filtered('bounce_alias').mapped('bounce_alias')
        //          + self.filtered('catchall_alias').mapped('catchall_alias')`
        let mut names = recs.filtered_field("bounce_alias").await?.mapped("bounce_alias").await?;
        names.extend(recs.filtered_field("catchall_alias").await?.mapped("catchall_alias").await?);
        if names.is_empty() {
            return Ok(Ret::None);
        }

        // Python: `similar_domains = self.env['mail.alias.domain'].search([('name', 'in', self.mapped('name'))])`
        let name_values = recs.mapped("name").await?;
        let similar_domains = recs
            .search(&v!([v!(["name", "in", Value::from_vec(name_values)])]), 0, None, None)
            .await?;
        for tocheck in recs.iter() {
            let tocheck_bounce = tocheck.get("bounce_alias").await?;
            let tocheck_catchall = tocheck.get("catchall_alias").await?;
            let tocheck_name = tocheck.get("name").await?;
            // Python: `if any(similar.bounce_alias == tocheck.bounce_alias for similar in
            //          similar_domains if similar != tocheck and similar.name == tocheck.name):`
            for similar in similar_domains.iter() {
                if similar == tocheck || !similar.get("name").await?.py_eq(&tocheck_name) {
                    continue;
                }
                if similar.get("bounce_alias").await?.py_eq(&tocheck_bounce) {
                    return Err(OdooError::validation(format!(
                        "Bounce alias {} is already used for another domain with same name. \
                         Use another bounce or simply use the other alias domain.",
                        tocheck.get("bounce_email").await?.to_string(),
                    )));
                }
            }
            // Python: the same check on the catchall alias
            for similar in similar_domains.iter() {
                if similar == tocheck || !similar.get("name").await?.py_eq(&tocheck_name) {
                    continue;
                }
                if similar.get("catchall_alias").await?.py_eq(&tocheck_catchall) {
                    return Err(OdooError::validation(format!(
                        "Catchall alias {} is already used for another domain with same name. \
                         Use another catchall or simply use the other alias domain.",
                        tocheck.get("catchall_email").await?.to_string(),
                    )));
                }
            }
        }

        // search on left-part only to speedup, then filter on right part
        // Python: `potential_aliases = self.env['mail.alias'].search([
        //              ('alias_name', 'in', list(set(names))), ('alias_domain_id', '!=', False)])`
        // (a Python set is unordered; the port dedupes keeping the first
        // occurrences, like `HashSet` would for strings)
        let mut unique_names: Vec<Value> = Vec::new();
        let mut seen: Vec<Value> = Vec::new();
        for name in names {
            if !seen.iter().any(|seen_name| seen_name.py_eq(&name)) {
                seen.push(name.clone());
                unique_names.push(name);
            }
        }
        let potential_aliases = recs
            .model("mail.alias")
            .search(
                &v!([v!(["alias_name", "in", Value::from_vec(unique_names)]), v!(["alias_domain_id", "!=", false])]),
                0,
                None,
                None,
            )
            .await?;
        // Python: `existing = next((alias for alias in potential_aliases if alias.display_name in
        //          (self.mapped('bounce_email') + self.mapped('catchall_email'))), self.env['mail.alias'])`
        let existing_names: Vec<Value> = recs
            .mapped("bounce_email")
            .await?
            .into_iter()
            .chain(recs.mapped("catchall_email").await?)
            .collect();
        let mut existing = recs.model("mail.alias");
        for alias in potential_aliases.iter() {
            let display_name = alias.get("display_name").await?;
            if existing_names.iter().any(|name| name.py_eq(&display_name)) {
                existing = alias;
                break;
            }
        }
        if !existing.is_empty() {
            let mut document_name = Value::Bool(false);
            // If owner or target: display document name also in the warning
            let parent_model = existing.recs("alias_parent_model_id").await?;
            let parent_thread_id = existing.get("alias_parent_thread_id").await?;
            if !parent_model.is_empty() && parent_thread_id.is_truthy() {
                // Python: `self.env[existing.alias_parent_model_id.model].sudo().browse(...).display_name`
                let model = parent_model.get("model").await?.to_string();
                let thread_id = parent_thread_id.to_i64().ok_or_else(|| {
                    OdooError::internal(format!("alias_parent_thread_id is not an id: {parent_thread_id:?}"))
                })?;
                document_name = recs.model(&model).sudo(true).browse(thread_id).get("display_name").await?;
            } else {
                let alias_model = existing.recs("alias_model_id").await?;
                let force_thread_id = existing.get("alias_force_thread_id").await?;
                if !alias_model.is_empty() && force_thread_id.is_truthy() {
                    let model = alias_model.get("model").await?.to_string();
                    let thread_id = force_thread_id.to_i64().ok_or_else(|| {
                        OdooError::internal(format!("alias_force_thread_id is not an id: {force_thread_id:?}"))
                    })?;
                    document_name = recs.model(&model).sudo(true).browse(thread_id).get("display_name").await?;
                }
            }
            if document_name.is_truthy() {
                return Err(OdooError::validation(format!(
                    "Bounce/Catchall '{}' is already used by {}. Choose another alias or change it on the other document.",
                    existing.get("display_name").await?.to_string(),
                    document_name.to_string(),
                )));
            }
            return Err(OdooError::validation(format!(
                "Bounce/Catchall '{}' is already used. Choose another alias or change it on the linked model.",
                existing.get("display_name").await?.to_string(),
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_name(self)` (mail_alias_domain.py:129),
    /// `@api.constrains('name')`: should match a sanitized version of itself,
    /// otherwise raise to warn user (do not dynamically change it, would be
    /// confusing).
    pub async fn _check_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for domain in recs.iter() {
            let name = domain.get("name").await?;
            if !name.is_truthy() {
                return Err(OdooError::validation("You cannot assign an empty domain name."));
            } else if !DOT_ATOM_TEXT.is_match(&name.to_string()) {
                return Err(OdooError::validation(format!(
                    "You cannot use anything else than unaccented latin characters in the domain name {}.",
                    name.to_string(),
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (mail_alias_domain.py:144),
    /// `@api.model_create_multi`: sanitize bounce_alias / catchall_alias /
    /// default_from.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_arg: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list = vals_list_value(&vals_list_arg)?;
        for vals in vals_list.iter_mut() {
            let sanitized =
                call_value(recs, "_sanitize_configuration", &[Value::Object(vals.clone())], &Object::new()).await?;
            *vals = Object::from_value(&sanitized)?;
        }

        // Python: `alias_domains = super().create(vals_list)`
        let super_args = [Value::from_vec(
            vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>(),
        )];
        let alias_domains = match cx.call_super(recs, &super_args, &Object::new()).await? {
            Ret::Records(records) => records,
            _ => return Err(OdooError::internal("mail.alias.domain.create: super() did not return a recordset")),
        };
        alias_domains.call("_check_default_from_not_used_by_users", &[], &Object::new()).await?;

        // alias domain init: populate companies and aliases at first creation.
        // During first init we assume that we want to attribute this alias
        // domain to all companies, irrespective of the fact that they are
        // archived or not. So we run active_test=False on the just created
        // alias domain.
        if !alias_domains.is_empty() && recs.search_count(&v!([]), None).await? == alias_domains.len() as i64 {
            let first_id = db_id(alias_domains.ids().first().expect("checked non-empty"))?;
            recs.model("res.company")
                .with_context(vals! {"active_test": false})
                .search(&v!([v!(["alias_domain_id", "=", false])]), 0, None, None)
                .await?
                .set("alias_domain_id", Value::Int(first_id))
                .await?;
            recs.model("mail.alias")
                .sudo(true)
                .search(&v!([v!(["alias_domain_id", "=", false])]), 0, None, None)
                .await?
                .set("alias_domain_id", Value::Int(first_id))
                .await?;
        }

        Ok(Ret::Records(alias_domains))
    }
}

method! {
    /// `write(self, vals)` (mail_alias_domain.py:169): sanitize name /
    /// bounce_alias / catchall_alias / default_from.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let sanitized = call_value(recs, "_sanitize_configuration", &[vals_value], &Object::new()).await?;
        let ret = cx.call_super(recs, &[sanitized], &Object::new()).await?;
        recs.call("_check_default_from_not_used_by_users", &[], &Object::new()).await?;
        Ok(ret)
    }
}

method! {
    /// `_check_default_from_not_used_by_users(self)` (mail_alias_domain.py:176):
    /// check that the default from is not used by a personal mail servers.
    pub async fn _check_default_from_not_used_by_users(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let personal_mail_servers = recs
            .model("ir.mail_server")
            .sudo(true)
            .search(&v!([v!(["owner_user_id", "!=", false])]), 0, None, None)
            .await?;
        for default_from_email in recs.mapped("default_from_email").await? {
            for server in personal_mail_servers.iter() {
                let from_filter = server.get("from_filter").await?;
                // Python: `match_from_filter = self.env["ir.mail_server"]._match_from_filter`
                let matches = call_value(
                    &recs.model("ir.mail_server"),
                    "_match_from_filter",
                    &[default_from_email.clone(), from_filter],
                    &Object::new(),
                )
                .await?;
                if matches.is_truthy() {
                    return Err(OdooError::user(
                        "A personal mail server is using that address, you can not use it.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_sanitize_configuration(self, config_values)` (mail_alias_domain.py:188),
    /// `@api.model`: tool sanitizing configuration values for domains. The
    /// dict travels by value; the sanitized copy is returned (the Python
    /// version mutates and returns it).
    pub async fn _sanitize_configuration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let config_value: Value = p.get("config_values", Value::Null)?;
        p.done()?;
        let mut config_values = Object::from_value(&config_value)?;
        if config_values.get("name").is_some_and(Value::is_truthy) {
            let name = config_values.get("name").cloned().unwrap_or(Value::Bool(false));
            config_values.insert("name".to_string(), sanitize_alias_name(recs, name, false).await?);
        }
        if config_values.get("bounce_alias").is_some_and(Value::is_truthy) {
            let bounce_alias = config_values.get("bounce_alias").cloned().unwrap_or(Value::Bool(false));
            config_values.insert("bounce_alias".to_string(), sanitize_alias_name(recs, bounce_alias, false).await?);
        }
        if config_values.get("catchall_alias").is_some_and(Value::is_truthy) {
            let catchall_alias = config_values.get("catchall_alias").cloned().unwrap_or(Value::Bool(false));
            config_values.insert("catchall_alias".to_string(), sanitize_alias_name(recs, catchall_alias, false).await?);
        }
        if config_values.get("default_from").is_some_and(Value::is_truthy) {
            let default_from = config_values.get("default_from").cloned().unwrap_or(Value::Bool(false));
            config_values.insert("default_from".to_string(), sanitize_alias_name(recs, default_from, true).await?);
        }
        Ok(Ret::Value(Value::Object(config_values)))
    }
}

/// `self.env['mail.alias']._sanitize_alias_name(value, is_email=is_email)`.
async fn sanitize_alias_name(recs: &Records, value: Value, is_email: bool) -> OdooResult<Value> {
    let kwargs = if is_email { vals! {"is_email": true} } else { Object::new() };
    call_value(&recs.model("mail.alias"), "_sanitize_alias_name", &[value], &kwargs).await
}

method! {
    /// `_find_aliases(self, email_list)` (mail_alias_domain.py:203),
    /// `@api.model`: utility method to find both alias domains aliases
    /// (bounce, catchall or default from) and mail aliases from an email
    /// list.
    ///
    /// :param email_list: list of normalized emails; normalization / removing
    ///     wrong emails is considered as being caller's job
    pub async fn _find_aliases(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_list_value: Value = p.get("email_list", Value::Null)?;
        p.done()?;
        let email_list: Vec<String> = email_list_value
            .as_slice()
            .map(|items| items.iter().map(Value::to_string).collect())
            .unwrap_or_default();
        // Python: `filtered_emails = [e for e in email_list if e and 0 < e.find('@') < len(e) - 1]`
        let filtered_emails: Vec<String> = email_list
            .into_iter()
            .filter(|email| {
                if email.is_empty() {
                    return false;
                }
                match email.find('@') {
                    Some(pos) => 0 < pos && pos < email.chars().count() - 1,
                    None => false,
                }
            })
            .collect();
        if filtered_emails.is_empty() {
            return Ok(Ret::Value(Value::from_vec(Vec::<Value>::new())));
        }
        let all_domains = recs.search(&v!([]), 0, None, None).await?;
        // Python: `aliases = set(all_domains.mapped('bounce_email') + all_domains.mapped('catchall_email')
        //          + all_domains.mapped('default_from_email'))`
        let mut aliases: HashSet<String> = HashSet::new();
        for value in all_domains
            .mapped("bounce_email")
            .await?
            .into_iter()
            .chain(all_domains.mapped("catchall_email").await?)
            .chain(all_domains.mapped("default_from_email").await?)
        {
            aliases.insert(value.to_string());
        }

        // Python: `catchall_params = self.env["ir.config_parameter"].sudo().get_str(
        //              "mail.catchall.domain.allowed") or ''`
        let catchall_params = call_value(
            &recs.model("ir.config_parameter").sudo(true),
            "get_str",
            &[v!("mail.catchall.domain.allowed")],
            &Object::new(),
        )
        .await?
        .to_string();
        // Python: `catchall_domains_allowed = set(filter(None, catchall_params.split(',')))`
        let mut catchall_domains_allowed: HashSet<String> = catchall_params
            .split(',')
            .filter(|domain| !domain.is_empty())
            .map(String::from)
            .collect();
        let email_localparts_tocheck: Vec<Value> = if !catchall_domains_allowed.is_empty() {
            catchall_domains_allowed.extend(all_domains.mapped("name").await?.into_iter().map(|v| v.to_string()));
            filtered_emails
                .iter()
                .filter_map(|email| email.split_once('@'))
                .filter(|(_, domain)| catchall_domains_allowed.contains(*domain))
                .map(|(local_part, _)| Value::from(local_part))
                .collect()
        } else {
            // Python: `[email.partition('@')[0] for email in filtered_emails if email]`
            filtered_emails
                .iter()
                .filter(|email| !email.is_empty())
                .map(|email| Value::from(email.split('@').next().unwrap_or_default()))
                .collect()
        };

        // search on aliases using the proposed list, as we could have a lot of
        // aliases better than returning 'all alias emails'
        // Python: `potential_aliases = self.env['mail.alias'].search(['|',
        //              ('alias_full_name', 'in', filtered_emails),
        //              '&', ('alias_name', 'in', email_localparts_tocheck),
        //              ('alias_incoming_local', '=', True)])`
        let filtered_value = Value::from_vec(filtered_emails.iter().map(|email| Value::from(email.as_str())));
        let potential_aliases = recs
            .model("mail.alias")
            .search(
                &v!([
                    "|",
                    v!(["alias_full_name", "in", filtered_value]),
                    "&",
                    v!(["alias_name", "in", Value::from_vec(email_localparts_tocheck)]),
                    v!(["alias_incoming_local", "=", true]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        // Global aliases match by full name
        // Python: `aliases.update(potential_aliases.filtered(lambda x: not x.alias_incoming_local)
        //          .mapped('alias_full_name'))`
        let global_aliases = potential_aliases
            .filtered(|alias| {
                Box::pin(async move { Ok(!alias.get("alias_incoming_local").await?.is_truthy()) })
            })
            .await?;
        for value in global_aliases.mapped("alias_full_name").await? {
            aliases.insert(value.to_string());
        }

        // Local aliases for validated local part + domain checking
        // Python: `local_alias_names = set(potential_aliases.filtered(lambda x: x.alias_incoming_local)
        //          .mapped('alias_name'))`
        let local_aliases = potential_aliases
            .filtered(|alias| Box::pin(async move { Ok(alias.get("alias_incoming_local").await?.is_truthy()) }))
            .await?;
        let local_alias_names: HashSet<String> = local_aliases
            .mapped("alias_name")
            .await?
            .into_iter()
            .map(|v| v.to_string())
            .collect();

        let mut res: Vec<Value> = Vec::new();
        for email in &filtered_emails {
            if aliases.contains(email) {
                res.push(Value::from(email.as_str()));
                continue;
            }

            // Python: `local_part, _, domain = email.partition('@')`
            let (local_part, domain) = match email.split_once('@') {
                Some((local_part, domain)) => (local_part, domain),
                None => (email.as_str(), ""),
            };
            if local_alias_names.contains(local_part)
                && (catchall_domains_allowed.is_empty() || catchall_domains_allowed.contains(domain))
            {
                res.push(Value::from(email.as_str()));
            }
        }

        Ok(Ret::Value(Value::from_vec(res)))
    }
}

method! {
    /// `_migrate_icp_to_domain(self)` (mail_alias_domain.py:255),
    /// `@api.model`: compatibility layer helping going from pre-v17 ICP to
    /// alias domains. Mainly used when base mail configuration is done with
    /// 'base' module only and 'mail' is installed afterwards: configuration
    /// should not be lost (odoo.sh use case).
    pub async fn _migrate_icp_to_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let icp = recs.model("ir.config_parameter").sudo(true);
        let alias_domain = call_value(&icp, "get_str", &[v!("mail.catchall.domain")], &Object::new()).await?;
        if alias_domain.is_truthy() {
            let existing = recs.search(&v!([v!(["name", "=", alias_domain.clone()])]), 0, None, None).await?;
            if !existing.is_empty() {
                return Ok(Ret::Records(existing));
            }
            let value_or = |value: Value, default: &str| {
                if value.is_truthy() { value } else { Value::from(default) }
            };
            let bounce_alias = value_or(
                call_value(&icp, "get_str", &[v!("mail.bounce.alias")], &Object::new()).await?,
                "bounce",
            );
            let catchall_alias = value_or(
                call_value(&icp, "get_str", &[v!("mail.catchall.alias")], &Object::new()).await?,
                "catchall",
            );
            let default_from = value_or(
                call_value(&icp, "get_str", &[v!("mail.default.from")], &Object::new()).await?,
                "notifications",
            );
            let created = recs
                .create(vec![vals! {
                    "bounce_alias": bounce_alias,
                    "catchall_alias": catchall_alias,
                    "default_from": default_from,
                    "name": alias_domain,
                }])
                .await?;
            return Ok(Ret::Records(created));
        }
        Ok(Ret::Records(recs.browse(())))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, FieldType};

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailAliasDomain;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.alias.domain"));
        assert_eq!(meta.description.as_deref(), Some("Email Domain"));
        assert_eq!(meta.order.as_deref(), Some("sequence ASC, id ASC"));
        assert!(!meta.abstract_);
        // the two `models.Constraint` of the class
        assert_eq!(meta.sql_constraints.len(), 2);
        let bounce = &meta.sql_constraints[0];
        assert_eq!(bounce.name, "_bounce_email_uniques");
        assert_eq!(bounce.definition, "UNIQUE(bounce_alias, name)");
        assert_eq!(bounce.message, "Bounce emails should be unique");
        let catchall = &meta.sql_constraints[1];
        assert_eq!(catchall.name, "_catchall_email_uniques");
        assert_eq!(catchall.definition, "UNIQUE(catchall_alias, name)");
        assert_eq!(catchall.message, "Catchall emails should be unique");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailAliasDomain.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "company_ids",
                "sequence",
                "bounce_alias",
                "bounce_email",
                "catchall_alias",
                "catchall_email",
                "default_from",
                "default_from_email",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // name = fields.Char('Name', required=True, copy=True, help=...)
        let name = field("name");
        assert_eq!(name.ty, FieldType::Char);
        assert_eq!(name.string.as_deref(), Some("Name"));
        assert_eq!(name.required, Some(true));
        assert_eq!(name.copy, Some(true));
        assert_eq!(name.help.as_deref(), Some("Email domain e.g. 'example.com' in 'odoo@example.com'"));
        // company_ids = fields.One2many('res.company', 'alias_domain_id', ...)
        let company_ids = field("company_ids");
        assert_eq!(company_ids.ty, FieldType::One2many);
        assert_eq!(company_ids.comodel(), Some("res.company"));
        let FieldArgs::One2many { inverse_name, .. } = &company_ids.args else {
            panic!("company_ids is a One2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("alias_domain_id"));
        // sequence = fields.Integer(default=10)
        let sequence = field("sequence");
        assert_eq!(sequence.ty, FieldType::Integer);
        assert!(matches!(&sequence.default, Some(odoo_orm::fields::MethodSpec::Static(v)) if v.as_i64() == Some(10)));
        // bounce_alias = fields.Char('Bounce Alias', default='bounce', required=True, ...)
        let bounce_alias = field("bounce_alias");
        assert_eq!(bounce_alias.string.as_deref(), Some("Bounce Alias"));
        assert!(matches!(&bounce_alias.default, Some(odoo_orm::fields::MethodSpec::Static(v)) if v.as_str() == Some("bounce")));
        assert_eq!(bounce_alias.required, Some(true));
        // the three computed email fields (no store: not stored)
        for (computed, method) in [
            ("bounce_email", "_compute_bounce_email"),
            ("catchall_email", "_compute_catchall_email"),
            ("default_from_email", "_compute_default_from_email"),
        ] {
            let field = field(computed);
            match &field.compute {
                Some(odoo_orm::fields::MethodSpec::Name(name)) => assert_eq!(*name, method, "{computed}"),
                _ => panic!("{computed} compute is not a method name"),
            }
            assert_ne!(field.store, Some(true));
        }
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailAliasDomain.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_bounce_email",
                "_compute_catchall_email",
                "_compute_default_from_email",
                "_check_bounce_catchall_uniqueness",
                "_check_name",
                "create",
                "write",
                "_check_default_from_not_used_by_users",
                "_sanitize_configuration",
                "_find_aliases",
                "_migrate_icp_to_domain",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        // @api.depends('bounce_alias', 'name')
        let compute = method("_compute_bounce_email");
        assert_eq!(compute.flags.depends, vec!["bounce_alias", "name"]);
        // @api.constrains('bounce_alias', 'catchall_alias')
        let constrains = method("_check_bounce_catchall_uniqueness");
        assert_eq!(constrains.flags.constrains, vec!["bounce_alias", "catchall_alias"]);
        // @api.model_create_multi / @api.model
        assert!(method("create").flags.create_multi);
        assert!(method("_sanitize_configuration").flags.model);
        assert!(method("_find_aliases").flags.model);
        assert!(method("_migrate_icp_to_domain").flags.model);
    }

    #[test]
    fn test_dot_atom_text_matches_domain_names() {
        // mail_alias.py `dot_atom_text`: the rfc5322 atext runs separated by
        // single dots (`_` is part of atext, like `-`)
        assert!(DOT_ATOM_TEXT.is_match("example.com"));
        assert!(DOT_ATOM_TEXT.is_match("my-domain.example.com"));
        assert!(DOT_ATOM_TEXT.is_match("exam_ple.com"));
        assert!(!DOT_ATOM_TEXT.is_match("example.com."));
        assert!(!DOT_ATOM_TEXT.is_match(".example.com"));
        assert!(!DOT_ATOM_TEXT.is_match("exampl..com"));
        assert!(!DOT_ATOM_TEXT.is_match("example.com "));
        assert!(!DOT_ATOM_TEXT.is_match("example.com;"));
    }
}
