//! Port of `odoo/addons/mail/models/mail_alias.py` (unit
//! mail-mdl-mail_activity_mixin): `MailAlias` (`mail.alias`).

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::mail::is_html_empty;
use odoo_tools::misc::remove_accents;
use odoo_tools::safe_eval::const_eval;
use regex::Regex;

use super::{ids_of_value, ret_value};

// see rfc5322 section 3.2.3
/// `atext = r"[a-zA-Z0-9!#$%&'*+\-/=?^_`{|}~]"` (mail_alias.py:14).
const ATEXT: &str = r"[a-zA-Z0-9!#$%&'*+\-/=?^_`{|}~]";
/// `dot_atom_text = re.compile(r"^%s+(\.%s+)*$" % (atext, atext))` (mail_alias.py:16).
static DOT_ATOM_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r#"^{a}+(\.{a}+)*$"#, a = ATEXT)).unwrap());
/// The dot runs of `_sanitize_alias_name` (mail_alias.py:387): Python writes
/// `re.sub(r'^\.+|\.+$|\.+(?=\.)', '', s)`; the `regex` crate has no
/// lookahead, the port collapses interior dot runs to one dot and trims the
/// ends (same result).
static DOT_RUNS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.{2,}").unwrap());
/// `re.sub(r'[^\w!#$%&\'*+\-/=?^_`{|}~.]+', '-', s)` (mail_alias.py:389).
static DISALLOWED_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[^\w!#$%&'*+\-/=?^_`{|}~.]+"#).unwrap());

/// `class MailAlias(models.Model)` (mail_alias.py:19): a Mail Alias is a
/// mapping of an email address with a given Odoo Document model. It is used by
/// Odoo's mail gateway when processing incoming emails sent to the system. If
/// the recipient address (To) of the message matches a Mail MailAlias, the
/// message will be either processed following the rules of that alias. If the
/// message is a reply it will be attached to the existing discussion on the
/// corresponding record, otherwise a new record of the corresponding model
/// will be created.
///
/// This is meant to be used in combination with a catch-all email
/// configuration on the company's mail server, so that as soon as a new
/// mail.alias is created, it becomes immediately usable and Odoo will accept
/// email for it.
pub struct MailAlias;

impl ModelDef for MailAlias {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.alias")                 // _name
            .description("Email Alias")               // _description
            .order("alias_model_id, alias_name")      // _order
            .rec_name("alias_name")                   // _rec_name
            .rec_names_search(&["alias_name", "alias_domain"]) // _rec_names_search
            .index(odoo_orm::table_objects::TableObject::unique_index(
                // `_name_domain_unique = models.UniqueIndex('(alias_name, COALESCE(alias_domain_id, 0))')`
                "_name_domain_unique",
                "(alias_name, COALESCE(alias_domain_id, 0))",
                "",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("alias_name")
                .string("Alias Name")
                .copy(false)
                .help("The name of the email alias, e.g. 'jobs' if you want to catch emails for <jobs@example.odoo.com>"),
            FieldDef::char("alias_full_name")
                .string("Alias Email")
                .compute("_compute_alias_full_name")
                .store(true)
                .index(IndexSpec::BTreeNotNull),
            FieldDef::many2one("alias_domain_id", "mail.alias.domain")
                .string("Alias Domain")
                .ondelete("restrict")
                .default("_default_alias_domain_id"),
            FieldDef::char("alias_domain").string("Alias domain name").related("alias_domain_id.name"),
            // target: create / update
            // hack to only allow selecting mail_thread models (we might
            // have a few false positives, though)
            FieldDef::many2one("alias_model_id", "ir.model")
                .string("Aliased Model")
                .required(true)
                .ondelete("cascade")
                .domain(v!([v!(["field_id.name", "=", "message_ids"])]))
                .help(
                    "The model (Odoo Document Kind) to which this alias corresponds. Any incoming \
                     email that does not reply to an existing record will cause the creation of a \
                     new record of this model (e.g. a Project Task)",
                ),
            FieldDef::text("alias_defaults")
                .string("Default Values")
                .required(true)
                .default(v!("{}"))
                .help(
                    "A Python dictionary that will be evaluated to provide default values \
                     when creating new records for this alias.",
                ),
            FieldDef::integer("alias_force_thread_id").string("Record Thread ID").help(
                "Optional ID of a thread (record) to which all incoming messages will be attached, even \
                 if they did not reply to it. If set, this will disable the creation of new records completely.",
            ),
            // owner
            FieldDef::many2one("alias_parent_model_id", "ir.model").string("Parent Model").help(
                "Parent model holding the alias. The model holding the alias reference \
                 is not necessarily the model given by alias_model_id \
                 (example: project (parent_model) and task (model))",
            ),
            FieldDef::integer("alias_parent_thread_id").string("Parent Record Thread ID").help(
                "ID of the parent record holding the alias (example: project holding the task creation alias)",
            ),
            // incoming configuration (mailgateway)
            FieldDef::selection(
                "alias_contact",
                SelectionSpec::Static(vec![
                    ("everyone".into(), "Everyone".into()),
                    ("partners".into(), "Authenticated Partners".into()),
                    ("followers".into(), "Followers only".into()),
                ]),
            )
            .default(v!("everyone"))
            .string("Alias Contact Security")
            .required(true)
            .help(
                "Policy to post a message on the document using the mailgateway.\n\
                 - everyone: everyone can post\n\
                 - partners: only authenticated partners\n\
                 - followers: only followers of the related document or members of following channels\n",
            ),
            FieldDef::boolean("alias_incoming_local")
                .string("Local-part based incoming detection")
                .default(v!(false)),
            FieldDef::html("alias_bounced_content")
                .string("Custom Bounced Message")
                .translate(true)
                .help(
                    "If set, this content will automatically be sent out to unauthorized users \
                     instead of the default message.",
                ),
            FieldDef::selection(
                "alias_status",
                SelectionSpec::Static(vec![
                    ("not_tested".into(), "Not Tested".into()),
                    ("valid".into(), "Valid".into()),
                    ("invalid".into(), "Invalid".into()),
                ]),
            )
            .compute("_compute_alias_status")
            .store(true)
            .help("Alias status assessed on the last message received."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.constrains('alias_domain_id', 'alias_force_thread_id', 'alias_parent_model_id',
            //                 'alias_parent_thread_id', 'alias_model_id')
            Method::new("_check_alias_domain_id_mc", _check_alias_domain_id_mc).constrains(&[
                "alias_domain_id",
                "alias_force_thread_id",
                "alias_parent_model_id",
                "alias_parent_thread_id",
                "alias_model_id",
            ]),
            // @api.constrains('alias_name')
            Method::new("_check_alias_is_ascii", _check_alias_is_ascii).constrains(&["alias_name"]),
            // @api.constrains('alias_defaults')
            Method::new("_check_alias_defaults", _check_alias_defaults).constrains(&["alias_defaults"]),
            // @api.constrains('alias_name', 'alias_domain_id')
            Method::new("_check_alias_domain_clash", _check_alias_domain_clash)
                .constrains(&["alias_name", "alias_domain_id"]),
            // @api.depends('alias_domain_id.name', 'alias_name')
            Method::new("_compute_alias_full_name", _compute_alias_full_name)
                .depends(&["alias_domain_id.name", "alias_name"]),
            // @api.depends('alias_domain', 'alias_name')
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["alias_domain", "alias_name"]),
            // @api.depends('alias_contact', 'alias_defaults', 'alias_model_id')
            Method::new("_compute_alias_status", _compute_alias_status)
                .depends(&["alias_contact", "alias_defaults", "alias_model_id"]),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_default_alias_domain_id", _default_alias_domain_id),
            Method::new("_check_unique", _check_unique),
            // @api.model
            Method::new("_sanitize_allowed_domains", _sanitize_allowed_domains).model(),
            // @api.model
            Method::new("_sanitize_alias_name", _sanitize_alias_name).model(),
            // @api.model
            Method::new("_is_encodable", _is_encodable).model(),
            Method::new("open_document", open_document),
            Method::new("open_parent_document", open_parent_document),
            Method::new("_get_alias_bounced_body", _get_alias_bounced_body),
            Method::new("_get_alias_bounced_body_fallback", _get_alias_bounced_body_fallback),
            Method::new("_get_alias_contact_description", _get_alias_contact_description),
            Method::new("_get_alias_invalid_body", _get_alias_invalid_body),
            Method::new("_alias_bounce_incoming_email", _alias_bounce_incoming_email),
        ]
    }
}

method! {
    /// `_default_alias_domain_id(self)` (mail_alias.py:45): the
    /// `default=lambda self: self.env.company.alias_domain_id` of
    /// `alias_domain_id` (a default method returns the id `Value`, contract §13).
    pub async fn _default_alias_domain_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env.company.alias_domain_id`
        let alias_domain = recs.env().company().await?.recs("alias_domain_id").await?;
        Ok(Ret::Value(super::id_or_false(&alias_domain)?))
    }
}

method! {
    /// `_check_alias_domain_id_mc(self)` (mail_alias.py:100),
    /// `@api.constrains('alias_domain_id', 'alias_force_thread_id',
    /// 'alias_parent_model_id', 'alias_parent_thread_id', 'alias_model_id')`:
    /// check for invalid alias domains based on company configuration.
    /// When having a parent record and/or updating an existing record alias
    /// domain should match the one used on the related record.
    pub async fn _check_alias_domain_id_mc(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // in sudo, to be able to read alias_parent_model_id (ir.model)
        // Python: `tocheck = self.sudo().filtered(lambda alias: alias.alias_domain_id.company_ids)`
        let tocheck = recs
            .sudo(true)
            .filtered(|alias| {
                Box::pin(async move { Ok(!alias.recs("alias_domain_id").await?.recs("company_ids").await?.is_empty()) })
            })
            .await?;
        // transient check, mainly for tests / install
        // Python: `tocheck = tocheck.filtered(lambda alias:
        //          (not alias.alias_model_id.model or alias.alias_model_id.model in self.env) and
        //          (not alias.alias_parent_model_id.model or alias.alias_parent_model_id.model in self.env))`
        let tocheck = tocheck
            .filtered(|alias| {
                let env_recs = recs.clone();
                Box::pin(async move {
                    // Python `model in self.env` — a falsy model passes
                    let model_in_env = |model: Value| -> bool {
                        match model.as_str() {
                            Some(model) => env_recs.env().contains_model(model),
                            None => true,
                        }
                    };
                    let alias_model_id = alias.recs("alias_model_id").await?;
                    let alias_model = if alias_model_id.is_empty() {
                        Value::Bool(false)
                    } else {
                        alias_model_id.get("model").await?
                    };
                    let parent_model_id = alias.recs("alias_parent_model_id").await?;
                    let parent_model = if parent_model_id.is_empty() {
                        Value::Bool(false)
                    } else {
                        parent_model_id.get("model").await?
                    };
                    Ok(model_in_env(alias_model) && model_in_env(parent_model))
                })
            })
            .await?;
        if tocheck.is_empty() {
            return Ok(Ret::None);
        }

        // helpers to find owner / target models: Python `_owner_model(alias)` /
        // `_target_model(alias)` (the falsy model of an empty recordset reads
        // as `False`)
        let model_of = |model_id: Records| async move {
            if model_id.is_empty() {
                Ok(Value::Bool(false))
            } else {
                model_id.get("model").await
            }
        };

        // Python: `recs_by_model = defaultdict(list)` — the impacted record ids,
        // classified by model (a `Vec<(String, Vec<i64>)>` keeps the insertion
        // order of the Python dict; `indexmap` is not a dependency of this unit)
        let mut recs_by_model: Vec<(String, Vec<i64>)> = Vec::new();
        for alias in tocheck.iter() {
            let parent_model_id = alias.recs("alias_parent_model_id").await?;
            let parent_thread_id = alias.get("alias_parent_thread_id").await?;
            // Python: `if alias.alias_parent_model_id and alias.alias_parent_thread_id:`
            if !parent_model_id.is_empty() && parent_thread_id.is_truthy() {
                // Python: `if _owner_env(alias)._mail_get_company_field():`
                let owner_model = model_of(parent_model_id).await?.to_string();
                if mail_get_company_field(recs, &owner_model).await?.is_truthy() {
                    push_model_ids(&mut recs_by_model, owner_model, parent_thread_id.to_i64().unwrap_or(0));
                }
            }
            let target_model_id = alias.recs("alias_model_id").await?;
            let force_thread_id = alias.get("alias_force_thread_id").await?;
            // Python: `if alias.alias_model_id and alias.alias_force_thread_id:`
            if !target_model_id.is_empty() && force_thread_id.is_truthy() {
                // Python: `if _target_env(alias)._mail_get_company_field():`
                let target_model = model_of(target_model_id).await?.to_string();
                if mail_get_company_field(recs, &target_model).await?.is_truthy() {
                    push_model_ids(&mut recs_by_model, target_model, force_thread_id.to_i64().unwrap_or(0));
                }
            }
        }

        // Python: `_fetch_owner(alias)` / `_fetch_target(alias)` — the owner /
        // target records, browsed on the model of the alias (the port drops
        // the `with_prefetch` optimization; see the status file)
        let fetch = |model: &str, thread_id: i64| -> Option<Records> {
            if thread_id != 0
                && recs.env().contains_model(model)
                && recs_by_model
                    .iter()
                    .find(|(name, _)| name == model)
                    .is_some_and(|(_, ids)| ids.contains(&thread_id))
            {
                return Some(recs.env().model(model).browse(thread_id));
            }
            None
        };

        // check company domains are compatible
        for alias in tocheck.iter() {
            let alias_domain = alias.recs("alias_domain_id").await?;
            let alias_domain_company_ids = alias_domain.recs("company_ids").await?;
            // Python: `if owner := _fetch_owner(alias):`
            let parent_model = model_of(alias.recs("alias_parent_model_id").await?).await?.to_string();
            let parent_thread_id = alias.get("alias_parent_thread_id").await?.to_i64().unwrap_or(0);
            if let Some(owner) = fetch(&parent_model, parent_thread_id) {
                // Python: `company = owner[owner._mail_get_company_field()]`
                let company_field = mail_get_company_field(recs, &parent_model).await?.to_string();
                let company = owner.recs(&company_field).await?;
                if !company.is_empty()
                    && company.recs("alias_domain_id").await? != alias_domain
                    && !alias_domain_company_ids.is_empty()
                {
                    // Python: `_('We could not create alias %(alias_name)s because domain
                    //          %(alias_domain_name)s belongs to company %(alias_company_names)s
                    //          while the owner document belongs to company %(company_name)s.', ...)`
                    let company_names = alias_domain_company_ids.mapped("name").await?;
                    let joined = company_names.iter().map(Value::to_string).collect::<Vec<_>>().join(",");
                    return Err(OdooError::validation(format!(
                        "We could not create alias {} because domain {} belongs to company {} while the owner document belongs to company {}.",
                        alias.get("display_name").await?.to_string(),
                        alias_domain.get("name").await?.to_string(),
                        joined,
                        company.get("name").await?.to_string(),
                    )));
                }
            }
            // Python: `if target := _fetch_target(alias):`
            let target_model = model_of(alias.recs("alias_model_id").await?).await?.to_string();
            let force_thread_id = alias.get("alias_force_thread_id").await?.to_i64().unwrap_or(0);
            if let Some(target) = fetch(&target_model, force_thread_id) {
                // Python: `company = target[target._mail_get_company_field()]`
                let company_field = mail_get_company_field(recs, &target_model).await?.to_string();
                let company = target.recs(&company_field).await?;
                if !company.is_empty()
                    && company.recs("alias_domain_id").await? != alias_domain
                    && !alias_domain_company_ids.is_empty()
                {
                    // Python: the same message with "the target document"
                    let company_names = alias_domain_company_ids.mapped("name").await?;
                    let joined = company_names.iter().map(Value::to_string).collect::<Vec<_>>().join(",");
                    return Err(OdooError::validation(format!(
                        "We could not create alias {} because domain {} belongs to company {} while the target document belongs to company {}.",
                        alias.get("display_name").await?.to_string(),
                        alias_domain.get("name").await?.to_string(),
                        joined,
                        company.get("name").await?.to_string(),
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

/// `_mail_get_company_field()` of an owner/target model: the name of the
/// company field of the model (`mail.thread` methods, another unit — dynamic
/// call, falsy when the model has none).
async fn mail_get_company_field(recs: &Records, model: &str) -> OdooResult<Value> {
    ret_value(
        recs.model(model).call("_mail_get_company_field", &[], &Object::new()).await?,
        "_mail_get_company_field",
    )
}

/// `recs_by_model[model].append(id)` on the insertion-ordered list form.
fn push_model_ids(recs_by_model: &mut Vec<(String, Vec<i64>)>, model: String, id: i64) {
    if let Some((_, ids)) = recs_by_model.iter_mut().find(|(name, _)| name == &model) {
        ids.push(id);
    } else {
        recs_by_model.push((model, vec![id]));
    }
}

method! {
    /// `_check_alias_is_ascii(self)` (mail_alias.py:179),
    /// `@api.constrains('alias_name')`: the local-part ("display-name"
    /// <local-part@domain>) of an address only contains limited range of ascii
    /// characters. We DO NOT allow anything else than ASCII dot-atom formed
    /// local-part. Quoted-string and internationnal characters are to be
    /// rejected. See rfc5322 sections 3.4.1 and 3.2.3.
    pub async fn _check_alias_is_ascii(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.filtered('alias_name')`
        for alias in recs.filtered_field("alias_name").await?.iter() {
            let alias_name = alias.get("alias_name").await?.to_string();
            if !DOT_ATOM_TEXT.is_match(&alias_name) {
                return Err(OdooError::validation(format!(
                    "You cannot use anything else than unaccented latin characters in the alias address {}.",
                    alias_name,
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_alias_defaults(self)` (mail_alias.py:193),
    /// `@api.constrains('alias_defaults')`.
    pub async fn _check_alias_defaults(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for alias in recs.iter() {
            let alias_defaults = alias.get("alias_defaults").await?.to_string();
            // Python: `dict(ast.literal_eval(alias.alias_defaults))` — the
            // constant expressions of `ast.literal_eval` are `const_eval`
            match const_eval(&alias_defaults) {
                Ok(value) if matches!(value, Value::Object(_)) => {}
                _ => {
                    return Err(OdooError::validation(
                        "Invalid expression, it must be a literal python dictionary definition e.g. \"{'field': 'value'}\"",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_alias_domain_clash(self)` (mail_alias.py:203),
    /// `@api.constrains('alias_name', 'alias_domain_id')`: within a given
    /// alias domain, aliases should not conflict with bounce or catchall email
    /// addresses, as emails should be unique for the gateway.
    pub async fn _check_alias_domain_clash(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `failing = self.filtered(lambda alias: alias.alias_name and alias.alias_name in [
        //          alias.alias_domain_id.bounce_alias, alias.alias_domain_id.catchall_alias])`
        let failing = recs
            .filtered(|alias| {
                Box::pin(async move {
                    let alias_name = alias.get("alias_name").await?;
                    if !alias_name.is_truthy() {
                        return Ok(false);
                    }
                    let alias_domain = alias.recs("alias_domain_id").await?;
                    let bounce_alias = alias_domain.get("bounce_alias").await?;
                    let catchall_alias = alias_domain.get("catchall_alias").await?;
                    Ok(alias_name == bounce_alias || alias_name == catchall_alias)
                })
            })
            .await?;
        if !failing.is_empty() {
            let names = failing.mapped("display_name").await?;
            let joined = names.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
            return Err(OdooError::validation(format!(
                "Aliases {} is already used as bounce or catchall address. Please choose another alias.",
                joined,
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_alias_full_name(self)` (mail_alias.py:217),
    /// `@api.depends('alias_domain_id.name', 'alias_name')`: a bit like
    /// display_name, but without the 'inactive alias' UI display. Moreover it
    /// is stored, allowing to search on it.
    pub async fn _compute_alias_full_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let alias_domain_id = record.recs("alias_domain_id").await?;
            let alias_name = record.get("alias_name").await?;
            let alias_full_name = if !alias_domain_id.is_empty() && alias_name.is_truthy() {
                // Python: `f"{record.alias_name}@{record.alias_domain_id.name}"`
                Value::from(format!(
                    "{}@{}",
                    alias_name.to_string(),
                    alias_domain_id.get("name").await?.to_string(),
                ))
            } else if alias_name.is_truthy() {
                alias_name
            } else {
                Value::Bool(false)
            };
            record.set("alias_full_name", alias_full_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (mail_alias.py:229),
    /// `@api.depends('alias_domain', 'alias_name')`: return the mail alias
    /// display alias_name, including the catchall domain if found otherwise
    /// "Inactive Alias". e.g.`jobs@mail.odoo.com` or `jobs` or 'Inactive Alias'.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let alias_name = record.get("alias_name").await?;
            let alias_domain = record.get("alias_domain").await?;
            let display_name = if alias_name.is_truthy() && alias_domain.is_truthy() {
                // Python: `f"{record.alias_name}@{record.alias_domain}"`
                Value::from(format!("{}@{}", alias_name.to_string(), alias_domain.to_string()))
            } else if alias_name.is_truthy() {
                alias_name
            } else {
                // Python: `_("Inactive Alias")`
                v!("Inactive Alias")
            };
            record.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_alias_status(self)` (mail_alias.py:242),
    /// `@api.depends('alias_contact', 'alias_defaults', 'alias_model_id')`:
    /// reset alias_status to "not_tested" when fields, that can be the source
    /// of an error, are modified.
    pub async fn _compute_alias_status(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.alias_status = 'not_tested'`
        recs.set("alias_status", v!("not_tested")).await?;
        Ok(Ret::None)
    }
}

/// The `vals_list` argument of a `@api.model_create_multi` method: a list of
/// dicts (a single dict for backward compatibility, as in Python).
fn vals_list_of(value: &Value) -> OdooResult<Vec<Object>> {
    match value {
        Value::Object(_) => Ok(vec![Object::from_value(value)?]),
        Value::Null => Ok(Vec::new()),
        _ => {
            let items = Vec::<Value>::from_value(value)?;
            let mut vals_list = Vec::with_capacity(items.len());
            for item in &items {
                vals_list.push(Object::from_value(item)?);
            }
            Ok(vals_list)
        }
    }
}

method! {
    /// `create(self, vals_list)` (mail_alias.py:247),
    /// `@api.model_create_multi`: creates mail.alias records according to the
    /// values provided in ``vals`` but sanitize 'alias_name' by replacing
    /// certain unsafe characters; set default alias domain if not given.
    ///
    /// :raise UserError: if given (alias_name, alias_domain_id) already exists
    ///   or if there are duplicates in given vals_list;
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list = vals_list_of(&vals_list_value)?;
        let mut alias_names: Vec<Value> = Vec::with_capacity(vals_list.len());
        let mut alias_domains: Vec<Value> = Vec::with_capacity(vals_list.len());
        // Python: `self.env.company.alias_domain_id.id`
        let default_domain_id = super::id_or_false(&recs.env().company().await?.recs("alias_domain_id").await?)?;
        for vals in vals_list.iter_mut() {
            // Python: `vals['alias_name'] = self._sanitize_alias_name(vals.get('alias_name'))`
            let sanitized = ret_value(
                recs
                    .call(
                        "_sanitize_alias_name",
                        &[vals.get("alias_name").cloned().unwrap_or(Value::Bool(false))],
                        &Object::new(),
                    )
                    .await?,
                "_sanitize_alias_name",
            )?;
            vals.insert("alias_name".to_string(), sanitized.clone());
            alias_names.push(sanitized);
            // Python: `vals['alias_domain_id'] = vals.get('alias_domain_id',
            //          self.env.company.alias_domain_id.id)` — the default applies
            // only when the key is missing
            if !vals.contains_key("alias_domain_id") {
                vals.insert("alias_domain_id".to_string(), default_domain_id.clone());
            }
            // Python: `alias_domains.append(self.env['mail.alias.domain'].browse(vals['alias_domain_id']))`
            alias_domains.push(vals.get("alias_domain_id").cloned().unwrap_or(Value::Bool(false)));
        }
        // Python: `self._check_unique(alias_names, alias_domains)` — the domains
        // travel as ids (contract §13)
        recs
            .call("_check_unique", &[Value::from_vec(alias_names)], &vals! {"alias_domains": Value::from_vec(alias_domains)})
            .await?;
        // OVERRIDE
        let super_args = [Value::from_vec(
            vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>(),
        )];
        cx.call_super(recs, &super_args, kwargs).await
    }
}

method! {
    /// `write(self, vals)` (mail_alias.py:265): raise UserError with a
    /// meaningful message instead of letting the uniqueness constraint raise
    /// an SQL error. To check uniqueness we have to rebuild pairs of names /
    /// domains to validate, taking into account that a void alias_domain_id is
    /// acceptable (but also raises for uniqueness).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let mut vals = Object::from_value(&vals_value)?;
        let mut alias_names: Vec<Value> = Vec::new();
        let mut alias_domains: Vec<Value> = Vec::new();
        if vals.contains_key("alias_name") {
            // Python: `vals['alias_name'] = self._sanitize_alias_name(vals['alias_name'])`
            let sanitized = ret_value(
                recs
                    .call(
                        "_sanitize_alias_name",
                        &[vals.get("alias_name").cloned().unwrap_or(Value::Bool(false))],
                        &Object::new(),
                    )
                    .await?,
                "_sanitize_alias_name",
            )?;
            vals.insert("alias_name".to_string(), sanitized.clone());
        }
        // Python: `if vals.get('alias_name') and self.ids:`
        if vals.get("alias_name").is_some_and(Value::is_truthy) && !recs.is_empty() {
            alias_names = vec![vals.get("alias_name").cloned().unwrap_or(Value::Bool(false)); recs.len()];
        } else if !vals.contains_key("alias_name") && vals.contains_key("alias_domain_id") {
            // avoid checking when writing the same value
            // Python: `if [vals['alias_domain_id']] != self.alias_domain_id.ids:`
            let new_domain_id = vals.get("alias_domain_id").cloned().unwrap_or(Value::Bool(false));
            let current_ids: Vec<Value> =
                recs.recs("alias_domain_id").await?.ids().iter().map(Id::to_value).collect();
            if vec![new_domain_id] != current_ids {
                // Python: `alias_names = self.filtered('alias_name').mapped('alias_name')`
                alias_names = recs.filtered_field("alias_name").await?.mapped("alias_name").await?;
            }
        }

        if !alias_names.is_empty() {
            // Python: `tocheck_records = self if vals.get('alias_name') else self.filtered('alias_name')`
            let tocheck_records = if vals.get("alias_name").is_some_and(Value::is_truthy) {
                recs.clone()
            } else {
                recs.filtered_field("alias_name").await?
            };
            if vals.contains_key("alias_domain_id") {
                // Python: `alias_domains = [self.env['mail.alias.domain'].browse(
                //          vals['alias_domain_id'])] * len(tocheck_records)` — the
                // domain records travel as ids (contract §13)
                let new_domain_id = vals.get("alias_domain_id").cloned().unwrap_or(Value::Bool(false));
                alias_domains = vec![new_domain_id; tocheck_records.len()];
            } else {
                // Python: `alias_domains = [record.alias_domain_id for record in tocheck_records]`
                for record in tocheck_records.iter() {
                    alias_domains.push(super::id_or_false(&record.recs("alias_domain_id").await?)?);
                }
            }
            // Python: `self._check_unique(alias_names, alias_domains)`
            recs
                .call("_check_unique", &[Value::from_vec(alias_names)], &vals! {"alias_domains": Value::from_vec(alias_domains)})
                .await?;
        }

        // OVERRIDE
        let super_args = [Value::Object(vals)];
        cx.call_super(recs, &super_args, kwargs).await
    }
}

method! {
    /// `_check_unique(self, alias_names, alias_domains)` (mail_alias.py:292):
    /// check unicity constraint won't be raised, otherwise raise a UserError
    /// with a complete error message. Also check unicity against alias config
    /// parameters.
    ///
    /// :param list alias_names: a list of names (considered as sanitized
    ///   and ready to be sent to DB);
    /// :param list alias_domains: list of alias_domain records under which
    ///   the check is performed, as uniqueness is performed for given pair
    ///   (name, alias_domain); (each domain record travels through the dynamic
    ///   call as its id, contract §13)
    pub async fn _check_unique(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let alias_names: Vec<Value> = p.get("alias_names", Vec::new())?;
        let alias_domains_ids: Vec<Value> = p.get("alias_domains", Vec::new())?;
        p.done()?;
        // Python: the domains arrive as recordsets; the port browses their ids
        let alias_domains: Vec<Records> = alias_domains_ids
            .iter()
            .map(|domain_id| recs.model("mail.alias.domain").browse(ids_of_value(domain_id)))
            .collect();
        // Python: `if len(alias_names) != len(alias_domains): raise ValueError(msg)`
        if alias_names.len() != alias_domains.len() {
            let names = alias_names.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
            let mut domains = Vec::with_capacity(alias_domains.len());
            for domain in &alias_domains {
                domains.push(if domain.is_empty() {
                    Value::Bool(false).to_string()
                } else {
                    domain.get("name").await?.to_string()
                });
            }
            return Err(OdooError::internal(format!(
                "Invalid call to '_check_unique': names and domains should make coherent lists, received {} and {}",
                names,
                domains.join(", "),
            )));
        }

        // reorder per alias domain, keep only not void alias names (void domain
        // also checks uniqueness)
        let mut domain_to_names: Vec<(Records, Vec<String>)> = Vec::new();
        for (alias_name_value, alias_domain) in alias_names.iter().zip(alias_domains.iter()) {
            let alias_name = alias_name_value.to_string();
            if !alias_name_value.is_truthy() {
                continue;
            }
            if !domain_to_names.iter().any(|(domain, _)| domain == alias_domain) {
                domain_to_names.push((alias_domain.clone(), Vec::new()));
            }
            let names = &mut domain_to_names
                .iter_mut()
                .find(|(domain, _)| domain == alias_domain)
                .map(|(_, names)| names)
                .expect("the entry was pushed above");
            // Python: `if alias_name and alias_name in domain_to_names[alias_domain]:
            //          raise UserError(_('Email aliases %(alias_name)s cannot be used on
            //          several records at the same time. Please update records one by one.',
            //          alias_name=alias_name))`
            if names.contains(&alias_name) {
                return Err(OdooError::user(format!(
                    "Email aliases {} cannot be used on several records at the same time. Please update records one by one.",
                    alias_name,
                )));
            }
            names.push(alias_name);
        }

        // Python: `domain = Domain.OR(Domain('alias_name', 'in', alias_names) &
        //          Domain('alias_domain_id', '=', alias_domain.id)
        //          for alias_domain, alias_names in domain_to_names.items())`
        let domain = Domain::or_all(domain_to_names.iter().map(|(alias_domain, names)| {
            Domain::condition(
                "alias_name",
                "in",
                Value::from_vec(names.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>()),
            )
            .and_(Domain::condition(
                "alias_domain_id",
                "=",
                alias_domain.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false)),
            ))
        }));
        // Python: `if domain and self: domain &= Domain('id', 'not in', self.ids)`
        // (Python `if domain` is `not domain.is_true()`)
        let domain = if !domain.is_true() && !recs.is_empty() {
            domain.and_(Domain::condition(
                "id",
                "not in",
                Value::from_vec(super::ids_value_list(recs)?),
            ))
        } else {
            domain
        };
        // Python: `existing = self.search(domain, limit=1) if domain else self.env['mail.alias']`
        let existing = if !domain.is_true() {
            recs.search(&super::domain_value(&domain), 0, Some(1), None).await?
        } else {
            recs.model("mail.alias")
        };
        if existing.is_empty() {
            return Ok(Ret::None);
        }
        // Python: `current_id=self.ids if self else _('your alias')` / `_('new')`
        let current_id = if recs.is_empty() {
            "new".to_string()
        } else {
            let ids = recs.int_ids()?;
            format!("[{}]", ids.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(", "))
        };
        let alias_parent_model_id = existing.recs("alias_parent_model_id").await?;
        let alias_parent_thread_id = existing.get("alias_parent_thread_id").await?;
        let msg_begin = if !alias_parent_model_id.is_empty() && alias_parent_thread_id.is_truthy() {
            // Python: `parent_name = self.env[existing.alias_parent_model_id.model].sudo()
            //          .browse(existing.alias_parent_thread_id).display_name`
            let parent_model = alias_parent_model_id.get("model").await?.to_string();
            let parent_name = recs
                .env()
                .model(&parent_model)
                .sudo(true)
                .browse(alias_parent_thread_id.to_i64().unwrap_or(0))
                .get("display_name")
                .await?
                .to_string();
            // Python: `'Alias %(matching_name)s (%(current_id)s) is already linked with
            //          %(alias_model_name)s (%(matching_id)s) and used by the %(parent_name)s
            //          %(parent_model_name)s.'`
            format!(
                "Alias {} ({}) is already linked with {} ({}) and used by the {} {}.",
                existing.get("display_name").await?.to_string(),
                current_id,
                existing.recs("alias_model_id").await?.get("name").await?.to_string(),
                existing.id()?.to_value(),
                parent_name,
                alias_parent_model_id.get("name").await?.to_string(),
            )
        } else {
            // Python: `'Alias %(matching_name)s (%(current_id)s) is already linked with
            //          %(alias_model_name)s (%(matching_id)s).'`
            format!(
                "Alias {} ({}) is already linked with {} ({}).",
                existing.get("display_name").await?.to_string(),
                current_id,
                existing.recs("alias_model_id").await?.get("name").await?.to_string(),
                existing.id()?.to_value(),
            )
        };
        // Python: `msg_end = _('Choose another value or change it on the other document.')`
        let msg_end = "Choose another value or change it on the other document.";
        return Err(OdooError::user(format!("{msg_begin} {msg_end}")));
    }
}

method! {
    /// `_sanitize_allowed_domains(self, allowed_domains)` (mail_alias.py:351):
    /// when having aliases checked on email left-part only we may define an
    /// allowed list for right-part filtering, allowing more fine-grain than
    /// either alias domain, either everything. This method sanitized its value.
    pub async fn _sanitize_allowed_domains(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allowed_domains: String = p.get("allowed_domains", String::new())?;
        p.done()?;
        let _ = recs;
        // Python: `value = [domain.strip().lower() for domain in allowed_domains.split(',')
        //          if domain.strip()]`
        let value: Vec<String> = allowed_domains
            .split(',')
            .map(|domain| domain.trim().to_lowercase())
            .filter(|domain| !domain.is_empty())
            .collect();
        if value.is_empty() {
            return Err(OdooError::validation(format!(
                "Value {} for `mail.catchall.domain.allowed` cannot be validated.\n\
                 It should be a comma separated list of domains e.g. example.com,example.org.",
                allowed_domains,
            )));
        }
        Ok(Ret::Value(Value::from(value.join(","))))
    }
}

method! {
    /// `_sanitize_alias_name(self, name, is_email=False)` (mail_alias.py:365):
    /// cleans and sanitizes the alias name. In some cases we want the alias
    /// to be a complete email instead of just a left-part (when sanitizing
    /// default.from for example). In that case we extract the right part and
    /// put it back after sanitizing the left part.
    ///
    /// :param str name: the alias name to sanitize;
    /// :param bool is_email: whether to keep a right part, otherwise only
    ///   left part is kept;
    ///
    /// :returns: sanitized alias name
    pub async fn _sanitize_alias_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: Value = p.get("name", Value::Bool(false))?;
        let is_email: bool = p.get("is_email", false)?;
        p.done()?;
        let _ = recs;
        // Python: `sanitized_name = name.strip() if name else ''`
        let mut sanitized_name =
            if name.is_truthy() { name.to_string().trim().to_string() } else { String::new() };
        // Python: `right_part = sanitized_name.lower().partition('@')[2]` (an empty
        // string when there is no '@'), `False` otherwise
        let right_part = if is_email {
            sanitized_name
                .to_lowercase()
                .split_once('@')
                .map(|(_, right)| right.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        if !sanitized_name.is_empty() {
            // Python: `remove_accents(sanitized_name).lower().split('@')[0]`
            sanitized_name =
                remove_accents(&sanitized_name).to_lowercase().split('@').next().unwrap_or_default().to_string();
            // cannot start and end with dot
            // Python: `re.sub(r'^\.+|\.+$|\.+(?=\.)', '', sanitized_name)` (see
            // `DOT_RUNS` for the lookahead-free form)
            sanitized_name = DOT_RUNS.replace_all(&sanitized_name, ".").trim_matches('.').to_string();
            // subset of allowed characters
            // Python: `re.sub(r'[^\w!#$%&\'*+\-/=?^_`{|}~.]+', '-', sanitized_name)`
            sanitized_name = DISALLOWED_CHARS.replace_all(&sanitized_name, "-").to_string();
            // Python: `sanitized_name.encode('ascii', errors='replace').decode()`
            sanitized_name = sanitized_name.chars().map(|c| if c.is_ascii() { c } else { '?' }).collect();
        }
        if sanitized_name.trim().is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // Python: `return f'{sanitized_name}@{right_part}' if is_email and right_part
        //          else sanitized_name`
        if is_email && !right_part.is_empty() {
            Ok(Ret::Value(Value::from(format!("{sanitized_name}@{right_part}"))))
        } else {
            Ok(Ret::Value(Value::from(sanitized_name)))
        }
    }
}

method! {
    /// `_is_encodable(self, alias_name, charset='ascii')` (mail_alias.py:396):
    /// check if alias_name is encodable. Standard charset is ascii, as UTF-8
    /// requires a specific extension. Not recommended for outgoing aliases.
    /// 'remove_accents' is performed as sanitization process of the name will
    /// do it anyway.
    pub async fn _is_encodable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let alias_name: String = p.get("alias_name", String::new())?;
        let charset: String = p.get("charset", "ascii".to_string())?;
        p.done()?;
        let _ = recs;
        // Python: `remove_accents(alias_name).encode(charset)` — the charsets the
        // mail gateway uses are 'ascii' and 'utf-8'; any other charset raises
        // `LookupError` in Python
        let unaccented = remove_accents(&alias_name);
        let encodable = match charset.as_str() {
            "ascii" | "us-ascii" => unaccented.chars().all(|c| c.is_ascii()),
            "utf-8" | "utf8" => true,
            other => return Err(OdooError::internal(format!("unknown encoding: {other}"))),
        };
        Ok(Ret::Value(Value::Bool(encodable)))
    }
}

// ---------------------------------------------------------------------------
// ACTIONS (mail_alias.py:407)
// ---------------------------------------------------------------------------

method! {
    /// `open_document(self)` (mail_alias.py:411).
    pub async fn open_document(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let alias_model_id = recs.recs("alias_model_id").await?;
        let alias_force_thread_id = recs.get("alias_force_thread_id").await?;
        // Python: `if not self.alias_model_id or not self.alias_force_thread_id: return False`
        if alias_model_id.is_empty() || !alias_force_thread_id.is_truthy() {
            return Ok(Ret::Value(v!(false)));
        }
        Ok(Ret::Value(Value::Object(vals! {
            "view_mode": "form",
            "res_model": alias_model_id.get("model").await?,
            "res_id": alias_force_thread_id,
            "type": "ir.actions.act_window",
        })))
    }
}

method! {
    /// `open_parent_document(self)` (mail_alias.py:421).
    pub async fn open_parent_document(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let alias_parent_model_id = recs.recs("alias_parent_model_id").await?;
        let alias_parent_thread_id = recs.get("alias_parent_thread_id").await?;
        // Python: `if not self.alias_parent_model_id or not self.alias_parent_thread_id:
        //          return False`
        if alias_parent_model_id.is_empty() || !alias_parent_thread_id.is_truthy() {
            return Ok(Ret::Value(v!(false)));
        }
        Ok(Ret::Value(Value::Object(vals! {
            "view_mode": "form",
            "res_model": alias_parent_model_id.get("model").await?,
            "res_id": alias_parent_thread_id,
            "type": "ir.actions.act_window",
        })))
    }
}

// ---------------------------------------------------------------------------
// MAIL GATEWAY (mail_alias.py:431)
// ---------------------------------------------------------------------------

method! {
    /// `_get_alias_bounced_body(self, message_dict)` (mail_alias.py:435): get
    /// the body of the email return in case of bounced email when the alias
    /// does not accept incoming email e.g. contact is not allowed.
    ///
    /// :param dict message_dict: dictionary holding parsed message variables
    ///
    /// :return: HTML to use as email body
    pub async fn _get_alias_bounced_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_dict: Value = p.get("message_dict", Value::Null)?;
        p.done()?;
        // Python: `lang_author = False` — the try/except around the partner
        // browse keeps the falsy lang on any failure
        let mut lang_author: Option<String> = None;
        let author_id = message_dict.as_object().and_then(|d| d.get("author_id")).cloned();
        if let Some(author_id) = author_id.filter(Value::is_truthy) {
            // Python: `lang_author = self.env['res.partner'].browse(
            //          message_dict['author_id']).lang`
            match recs.model("res.partner").browse(ids_of_value(&author_id)).get("lang").await {
                Ok(lang) => {
                    if let Some(lang) = lang.as_str() {
                        lang_author = Some(lang.to_string());
                    }
                }
                // Python: `except Exception: pass`
                Err(_) => {}
            }
        }
        // Python: `if lang_author: self = self.with_context(lang=lang_author)`
        let aliased = match lang_author {
            Some(lang) => recs.with_context(vals! {"lang": lang}),
            None => recs.clone(),
        };
        // Python: `if not is_html_empty(self.alias_bounced_content):
        //          body = self.alias_bounced_content
        //      else:
        //          body = self._get_alias_bounced_body_fallback(message_dict)`
        let bounced_content = aliased.get("alias_bounced_content").await?;
        let body = if !is_html_empty(bounced_content.as_str()) {
            bounced_content
        } else {
            ret_value(
                aliased.call("_get_alias_bounced_body_fallback", &[message_dict.clone()], &Object::new()).await?,
                "_get_alias_bounced_body_fallback",
            )?
        };
        // Python: `self.env['ir.qweb']._render('mail.mail_bounce_alias_security',
        //          {'body': body, 'message': message_dict}, minimal_qcontext=True)`
        let rendered = recs
            .model("ir.qweb")
            .call(
                "_render",
                &[v!("mail.mail_bounce_alias_security"), Value::Object(vals! {"body": body, "message": message_dict})],
                &vals! {"minimal_qcontext": true},
            )
            .await?;
        Ok(Ret::Value(ret_value(rendered, "ir.qweb._render")?))
    }
}

method! {
    /// `_get_alias_bounced_body_fallback(self, message_dict)` (mail_alias.py:462):
    /// default body of bounced emails. See '_get_alias_bounced_body'.
    pub async fn _get_alias_bounced_body_fallback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_dict: Value = p.get("message_dict", Value::Null)?;
        p.done()?;
        let _ = &message_dict;
        // Python: `contact_description = self._get_alias_contact_description()`
        let contact_description = ret_value(
            recs.call("_get_alias_contact_description", &[], &Object::new()).await?,
            "_get_alias_contact_description",
        )?
        .to_string();
        // Python: `default_email = self.env.company.partner_id.email_formatted
        //          if self.env.company.partner_id.email else self.env.company.name`
        let company = recs.env().company().await?;
        let company_partner = company.recs("partner_id").await?;
        let default_email = if company_partner.get("email").await?.is_truthy() {
            company_partner.get("email_formatted").await?.to_string()
        } else {
            company.get("name").await?.to_string()
        };
        // Python: the Markup %-format of `_("The message below could not be accepted
        // by the address %(alias_display_name)s. Only %(contact_description)s are
        // allowed to contact it.<br /><br /> Please make sure you are using the
        // correct address or contact us at %(default_email)s instead.")`
        let content = format!(
            "The message below could not be accepted by the address {}.\n\
             Only {} are allowed to contact it.<br /><br />\n\
             Please make sure you are using the correct address or contact us at {} instead.",
            recs.get("display_name").await?.to_string(),
            contact_description,
            default_email,
        );
        // Python: `Markup('<p>%(header)s,<br /><br />%(content)s<br /><br />%(regards)s</p>') % {
        //          'content': content, 'header': _('Dear Sender'), 'regards': _('Kind Regards')}`
        Ok(Ret::Value(Value::from(format!(
            "<p>{},<br /><br />{}<br /><br />{}</p>",
            "Dear Sender", content, "Kind Regards",
        ))))
    }
}

method! {
    /// `_get_alias_contact_description(self)` (mail_alias.py:482).
    pub async fn _get_alias_contact_description(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.alias_contact == 'partners':
        //          return _('addresses linked to registered partners')
        //      return _('some specific addresses')`
        if recs.get("alias_contact").await? == v!("partners") {
            Ok(Ret::Value(v!("addresses linked to registered partners")))
        } else {
            Ok(Ret::Value(v!("some specific addresses")))
        }
    }
}

method! {
    /// `_get_alias_invalid_body(self, message_dict)` (mail_alias.py:487): get
    /// the body of the bounced email returned when the alias is incorrectly
    /// configured e.g. error in alias_defaults.
    ///
    /// :param dict message_dict: dictionary holding parsed message variables
    ///
    /// :return: HTML to use as email body
    pub async fn _get_alias_invalid_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_dict: Value = p.get("message_dict", Value::Null)?;
        p.done()?;
        // Python: `content = Markup(_("""The message below could not be accepted by the
        //          address %(alias_display_name)s. Please try again later or contact
        //          %(company_name)s instead.""")) % {...}`
        let content = format!(
            "The message below could not be accepted by the address {}.\nPlease try again later or contact {} instead.",
            recs.get("display_name").await?.to_string(),
            recs.env().company().await?.get("name").await?.to_string(),
        );
        // Python: the Markup '<p>%(header)s,<br /><br />%(content)s<br /><br />%(regards)s</p>'
        let body = format!("<p>{},<br /><br />{}<br /><br />{}</p>", "Dear Sender", content, "Kind Regards",);
        // Python: `self.env['ir.qweb']._render('mail.mail_bounce_alias_security',
        //          {'body': ..., 'message': message_dict}, minimal_qcontext=True)`
        let rendered = recs
            .model("ir.qweb")
            .call(
                "_render",
                &[v!("mail.mail_bounce_alias_security"), Value::Object(vals! {"body": body, "message": message_dict})],
                &vals! {"minimal_qcontext": true},
            )
            .await?;
        Ok(Ret::Value(ret_value(rendered, "ir.qweb._render")?))
    }
}

method! {
    /// `_alias_bounce_incoming_email(self, message, message_dict, set_invalid=True)` (mail_alias.py:512):
    /// set alias status to invalid and create bounce message to the sender.
    ///
    /// This method must be called when a message received on the alias has
    /// caused an error due to the mis-configuration of the alias.
    ///
    /// :param EmailMessage message: email message that is invalid and is about
    ///   to bounce;
    /// :param dict message_dict: dictionary holding parsed message variables
    /// :param bool set_invalid: set alias as invalid, to be done notably if
    ///   bounce is considered as coming from a configuration error instead of
    ///   being rejected due to alias rules;
    pub async fn _alias_bounce_incoming_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let message_dict: Value = p.get("message_dict", Value::Null)?;
        let set_invalid: bool = p.get("set_invalid", true)?;
        p.done()?;
        recs.ensure_one()?;
        let body = if set_invalid {
            // Python: `self.alias_status = 'invalid'`
            recs.set("alias_status", v!("invalid")).await?;
            ret_value(
                recs.call("_get_alias_invalid_body", &[message_dict.clone()], &Object::new()).await?,
                "_get_alias_invalid_body",
            )?
        } else {
            ret_value(
                recs.call("_get_alias_bounced_body", &[message_dict.clone()], &Object::new()).await?,
                "_get_alias_bounced_body",
            )?
        };
        // Python: `self.env['mail.thread']._routing_create_bounce_email(
        //          message_dict['email_from'], body, message, references=message_dict['message_id'])`
        let email_from =
            message_dict.as_object().and_then(|d| d.get("email_from")).cloned().unwrap_or(Value::Bool(false));
        let references =
            message_dict.as_object().and_then(|d| d.get("message_id")).cloned().unwrap_or(Value::Bool(false));
        recs
            .model("mail.thread")
            .call(
                "_routing_create_bounce_email",
                &[email_from, body, message],
                &vals! {"references": references},
            )
            .await?;
        Ok(Ret::None)
    }
}

/// The classes of this Python file, in the file order.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailAlias)]
}
