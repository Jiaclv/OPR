//! Port of `odoo/addons/mail/models/mail_blacklist.py` (unit
//! mail-mdl-mail_alias_domain): `MailBlacklist` (`mail.blacklist`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_tools::mail::email_normalize;

use super::vals_list_value;

/// `class MailBlacklist(models.Model)` (mail_blacklist.py:8): model of
/// blacklisted email addresses to stop sending emails.
pub struct MailBlacklist;

impl ModelDef for MailBlacklist {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // _inherit = ['mail.thread']
            inherit: vec!["mail.thread".to_string()],
            ..ModelMeta::new("mail.blacklist") // _name
        }
        .description("Mail Blacklist") // _description
        .rec_name("email") // _rec_name
        .sql_constraint(SqlConstraint::new(
            // `_unique_email = models.Constraint(...)` (the attribute name is
            // the constraint name, `__set_name__`)
            "_unique_email",
            "unique (email)",
            "Email address already exists!",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("email")
                .string("Email Address")
                .required(true)
                .index(IndexSpec::Trigram)
                .help("This field is case insensitive.")
                .tracking(1),
            FieldDef::boolean("active").default(v!(true)).tracking(2),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_search", _search),
            Method::new("_add", _add),
            Method::new("_remove", _remove),
            Method::new("mail_action_blacklist_remove", mail_action_blacklist_remove),
            Method::new("action_add", action_add),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (mail_blacklist.py:25),
    /// `@api.model_create_multi`: first of all, extract values to ensure
    /// emails are really unique (and don't modify values in place).
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_arg: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list = vals_list_value(&vals_list_arg)?;

        let mut new_values: Vec<Object> = Vec::new();
        let mut all_emails: Vec<String> = Vec::new();
        for value in &vals_list {
            // Python: `email = tools.email_normalize(value.get('email'))`
            let raw_email = value.get("email").cloned().unwrap_or(Value::Null);
            let email = match raw_email.as_str() {
                Some(raw) => email_normalize(raw, true),
                None => {
                    // Python: `value['email']` raises a KeyError when the key
                    // is missing (the UserError formats it)
                    return Err(OdooError::internal("KeyError: 'email'"));
                }
            };
            let Some(email) = email else {
                return Err(OdooError::user(format!("Invalid email address “{}”", raw_email.to_string())));
            };
            if all_emails.contains(&email) {
                continue;
            }
            all_emails.push(email.clone());
            let mut new_value = value.clone();
            new_value.insert("email".to_string(), Value::from(email));
            new_values.push(new_value);
        }

        // To avoid crash during import due to unique email, return the
        // existing records if any.
        // Python: `bl_entries = dict(self.env.cr.fetchall())` — the port keeps
        // the `(email, id)` pairs of the dict (unique keys, last one wins).
        let mut bl_entries: Vec<(String, i64)> = Vec::new();
        if !new_values.is_empty() {
            let emails: Vec<Value> =
                new_values.iter().map(|v| Value::from(v.get("email").and_then(Value::as_str).unwrap_or_default())).collect();
            let sql = "SELECT email, id FROM mail_blacklist WHERE email = ANY(%s)";
            recs.env().cr().execute(sql, &[Value::from_vec(emails)]).await?;
            let rows: Vec<Vec<Value>> = recs.env().cr().fetchall().await?;
            for row in rows {
                let (Some(email), Some(id)) = (row.first().and_then(Value::as_str), row.get(1).and_then(Value::as_i64))
                else {
                    return Err(OdooError::internal("mail_blacklist: the email lookup returned an unexpected row"));
                };
                let email = email.to_string();
                match bl_entries.iter_mut().find(|(existing, _)| *existing == email) {
                    Some((_, stored_id)) => *stored_id = id,
                    None => bl_entries.push((email, id)),
                }
            }
        }
        // Python: `to_create = [v for v in new_values if v['email'] not in bl_entries]`
        let to_create: Vec<&Object> = new_values
            .iter()
            .filter(|v| {
                let email = v.get("email").and_then(Value::as_str).unwrap_or_default();
                !bl_entries.iter().any(|(existing, _)| existing == email)
            })
            .collect();
        // TODO DBE Fixme : reorder ids according to incoming ids.
        // Python: `results = super().create(to_create)`
        let super_args = [Value::from_vec(to_create.iter().map(|vals| Value::Object((*vals).clone())).collect::<Vec<_>>())];
        let results = match cx.call_super(recs, &super_args, &Object::new()).await? {
            Ret::Records(records) => records,
            _ => return Err(OdooError::internal("mail.blacklist.create: super() did not return a recordset")),
        };
        // Python: `return self.env['mail.blacklist'].browse(bl_entries.values()) | results`
        let existing_ids: Vec<i64> = bl_entries.into_iter().map(|(_, id)| id).collect();
        let union = recs.model("mail.blacklist").browse(existing_ids).union_one(&results)?;
        Ok(Ret::Records(union))
    }
}

method! {
    /// `write(self, vals)` (mail_blacklist.py:53): normalize the email.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let mut vals = Object::from_value(&vals_value)?;
        if let Some(email) = vals.get("email") {
            // Python: `vals['email'] = tools.email_normalize(vals['email'])` —
            // a non-normalizable email becomes `None`
            let normalized = email.as_str().and_then(|raw| email_normalize(raw, true)).map(Value::from);
            vals.insert("email".to_string(), normalized.unwrap_or(Value::Null));
        }
        cx.call_super(recs, &[Value::Object(vals)], &Object::new()).await
    }
}

method! {
    /// `_search(self, domain, offset=0, limit=None, order=None, *,
    /// active_test=True, bypass_access=False)` (mail_blacklist.py:58):
    /// override _search in order to grep search on email field and make it
    /// lower-case and sanitized.
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_value: Value = p.get("domain", v!([]))?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        let active_test: bool = p.get("active_test", true)?;
        let bypass_access: bool = p.get("bypass_access", false)?;
        // Python: `*args, **kwargs` — forwarded to `super()._search`
        let (_, extra_kwargs) = p.remaining();

        // Python:
        //   domain = Domain(domain).map_conditions(
        //       lambda cond: Domain(cond.field_expr, cond.operator, norm_value)
        //       if cond.field_expr == 'email' and isinstance(cond.value, str)
        //       and (norm_value := tools.email_normalize(cond.value))
        //       else cond)
        let mapped = map_email_conditions(&Domain::new(&domain_value)?)?;

        let mut super_kwargs = Object::new();
        super_kwargs.insert("domain".to_string(), Value::from_vec(mapped.iter_legacy()));
        super_kwargs.insert("offset".to_string(), Value::Int(offset));
        super_kwargs.insert("limit".to_string(), limit.clone().unwrap_or(Value::Null));
        super_kwargs.insert("order".to_string(), order.clone().map_or(Value::Null, Value::from));
        super_kwargs.insert("active_test".to_string(), Value::from(active_test));
        super_kwargs.insert("bypass_access".to_string(), Value::from(bypass_access));
        for (key, value) in extra_kwargs {
            super_kwargs.insert(key, value);
        }
        // Python: `return super()._search(domain, *args, **kwargs)`
        cx.call_super(recs, &[], &super_kwargs).await
    }
}

/// The `map_conditions` body of `_search`: the conditions on `email` with a
/// string value are rewritten on the normalized email (a non-normalizable
/// value keeps the original condition).
fn map_email_conditions(domain: &Domain) -> OdooResult<Domain> {
    let mut leaves: Vec<Value> = Vec::new();
    for leaf in domain.iter_legacy() {
        match leaf.as_slice() {
            Some([field, operator, value])
                if field.as_str() == Some("email") && value.as_str().is_some() =>
            {
                let raw = value.as_str().expect("checked above");
                if let Some(normalized) = email_normalize(raw, true) {
                    leaves.push(Value::from_vec([
                        Value::from("email"),
                        operator.clone(),
                        Value::from(normalized),
                    ]));
                    continue;
                }
                leaves.push(leaf);
            }
            _ => leaves.push(leaf),
        }
    }
    Domain::new(&Value::from_vec(leaves))
}

method! {
    /// `_add(self, email, message=None)` (mail_blacklist.py:70).
    pub async fn _add(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email: Value = p.get("email", Value::Null)?;
        let message: Option<Value> = p.opt("message")?;
        p.done()?;
        let normalized = email_value_of(&email)?;
        // Python: `record = self.env["mail.blacklist"].with_context(active_test=False)
        //          .search([('email', '=', normalized)])`
        let record = recs
            .model("mail.blacklist")
            .with_context(vals! {"active_test": false})
            .search(&v!([v!(["email", "=", normalized])]), 0, None, None)
            .await?;
        let record = if !record.is_empty() {
            if let Some(message) = &message {
                // Python: `record._track_set_log_message(message)` (mail.thread)
                record.call("_track_set_log_message", &[message.clone()], &Object::new()).await?;
            }
            record.action_unarchive().await?;
            record
        } else {
            let record = recs.create(vec![vals! {"email": email}]).await?;
            if let Some(message) = &message {
                record
                    .with_context(vals! {"mail_post_autofollow_author_skip": true})
                    .call(
                        "message_post",
                        &[],
                        &vals! {"body": message.clone(), "subtype_xmlid": "mail.mt_note"},
                    )
                    .await?;
            }
            record
        };
        Ok(Ret::Records(record))
    }
}

method! {
    /// `_remove(self, email, message=None)` (mail_blacklist.py:86).
    pub async fn _remove(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email: Value = p.get("email", Value::Null)?;
        let message: Option<Value> = p.opt("message")?;
        p.done()?;
        let normalized = email_value_of(&email)?;
        // Python: `record = self.env["mail.blacklist"].with_context(active_test=False)
        //          .search([('email', '=', normalized)])`
        let record = recs
            .model("mail.blacklist")
            .with_context(vals! {"active_test": false})
            .search(&v!([v!(["email", "=", normalized])]), 0, None, None)
            .await?;
        let record = if !record.is_empty() {
            if let Some(message) = &message {
                // Python: `record._track_set_log_message(message)` (mail.thread)
                record.call("_track_set_log_message", &[message.clone()], &Object::new()).await?;
            }
            record.action_archive().await?;
            record
        } else {
            // Python: `record = record.create({'email': email, 'active': False})`
            let record = record.create(vec![vals! {"email": email, "active": false}]).await?;
            if let Some(message) = &message {
                record
                    .with_context(vals! {"mail_post_autofollow_author_skip": true})
                    .call(
                        "message_post",
                        &[],
                        &vals! {"body": message.clone(), "subtype_xmlid": "mail.mt_note"},
                    )
                    .await?;
            }
            record
        };
        Ok(Ret::Records(record))
    }
}

/// `tools.email_normalize(email)` of `_add` / `_remove`: the normalized email
/// as a domain/vals value (`False` when the email does not normalize, like the
/// falsy Python `None`).
fn email_value_of(email: &Value) -> OdooResult<Value> {
    let raw = email
        .as_str()
        .ok_or_else(|| OdooError::internal(format!("expected an email string, got {email:?}")))?;
    Ok(email_normalize(raw, true).map_or(Value::Bool(false), Value::from))
}

method! {
    /// `mail_action_blacklist_remove(self)` (mail_blacklist.py:102).
    pub async fn mail_action_blacklist_remove(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(vals! {
            "name": "Are you sure you want to unblacklist this email address?",
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "res_model": "mail.blacklist.remove",
            "target": "new",
            "context": v!({"dialog_size": "medium"}),
        }
        .into()))
    }
}

method! {
    /// `action_add(self)` (mail_blacklist.py:112).
    pub async fn action_add(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let email = recs.get("email").await?;
        recs.call("_add", &[email], &Object::new()).await?;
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
    fn test_meta_describes_the_python_class() {
        let def = MailBlacklist;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.blacklist"));
        assert_eq!(meta.description.as_deref(), Some("Mail Blacklist"));
        assert_eq!(meta.rec_name.as_deref(), Some("email"));
        // _inherit = ['mail.thread']
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        assert!(!meta.abstract_);
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "_unique_email");
        assert_eq!(constraint.definition, "unique (email)");
        assert_eq!(constraint.message, "Email address already exists!");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailBlacklist.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["email", "active"]);
        // email = fields.Char(string='Email Address', required=True, index='trigram',
        //                     help='This field is case insensitive.', tracking=1)
        let email = &fields[0];
        assert_eq!(email.ty, odoo_orm::fields::FieldType::Char);
        assert_eq!(email.string.as_deref(), Some("Email Address"));
        assert_eq!(email.required, Some(true));
        assert_eq!(email.index, Some(IndexSpec::Trigram));
        assert_eq!(email.help.as_deref(), Some("This field is case insensitive."));
        assert_eq!(email.tracking, Some(odoo_orm::fields::TrackingSpec::Sequence(1)));
        // active = fields.Boolean(default=True, tracking=2)
        let active = &fields[1];
        assert_eq!(active.ty, odoo_orm::fields::FieldType::Boolean);
        assert!(matches!(&active.default, Some(odoo_orm::fields::MethodSpec::Static(v)) if v.as_bool() == Some(true)));
        assert_eq!(active.tracking, Some(odoo_orm::fields::TrackingSpec::Sequence(2)));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailBlacklist.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "create",
                "write",
                "_search",
                "_add",
                "_remove",
                "mail_action_blacklist_remove",
                "action_add",
            ]
        );
        assert!(methods.iter().find(|m| m.name == "create").unwrap().flags.create_multi);
    }

    #[test]
    fn test_map_email_conditions_normalizes_string_values() {
        // `map_conditions` keeps non-email conditions and rewrites the email
        // ones on the normalized address.
        let domain = Domain::new(&v!([
            "|",
            v!(["email", "=", "Test@Example.Com "]),
            "&",
            v!(["active", "=", true]),
            v!(["email", "ilike", "no-email"]),
        ]))
        .unwrap();
        let mapped = map_email_conditions(&domain).unwrap();
        let leaves = mapped.iter_legacy();
        let email_leaves: Vec<Vec<Value>> = leaves
            .iter()
            .filter_map(|leaf| leaf.as_slice())
            .filter(|leaf| leaf[0].as_str() == Some("email"))
            .map(|leaf| leaf.to_vec())
            .collect();
        // 'Test@Example.Com ' normalizes, the operator is kept
        assert_eq!(
            email_leaves[0].iter().map(Value::to_string).collect::<Vec<_>>(),
            vec!["email".to_string(), "=".to_string(), "test@example.com".to_string()],
        );
        // a value that does not normalize keeps the original condition
        assert_eq!(
            email_leaves[1].iter().map(Value::to_string).collect::<Vec<_>>(),
            vec!["email".to_string(), "ilike".to_string(), "no-email".to_string()],
        );
    }
}
