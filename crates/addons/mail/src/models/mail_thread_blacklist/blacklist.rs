//! Port of `odoo/addons/mail/models/mail_thread_blacklist.py` (unit
//! mail-mdl-mail_thread_blacklist): `MailThreadBlacklist`
//! (`mail.thread.blacklist`) — the opt-out mixin storing a normalized email
//! and computing the blacklist status from it.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::query::{Query, TableOrName};
use odoo_tools::sql::{SqlArg, SQL};

/// `class MailThreadBlacklist(models.AbstractModel)` (mail_thread_blacklist.py:9):
/// mixin that is inherited by all model with opt out. This mixin stores a
/// normalized email based on primary_email field.
///
/// A normalized email is considered as:
///     - having a left part + @ + a right part (the domain can be without
///       '.something')
///     - being lower case
///     - having no name before the address. Typically, having no 'Name <>'
///     Ex:
///         - Formatted Email : 'Name <NaMe@DoMaIn.CoM>'
///         - Normalized Email : 'name@domain.com'
///
/// The primary email field can be specified on the parent model, if it differs
/// from the default one ('email'). The email_normalized field can then be used
/// on that model to search quickly on emails (by simple comparison and not
/// using time consuming regex anymore).
///
/// Using this email_normalized field, blacklist status is computed.
///
/// Mail Thread capabilities are required for this mixin.
pub struct MailThreadBlacklist;

impl MailThreadBlacklist {
    /// The class attribute `_primary_email = 'email'`
    /// (mail_thread_blacklist.py:32). The port keeps it as an associated
    /// constant: child models overriding `_primary_email` need the
    /// class-attribute slot the port does not have yet (see the status file).
    pub const PRIMARY_EMAIL: &'static str = "email";
}

impl ModelDef for MailThreadBlacklist {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["mail.thread".into()], // _inherit
            ..ModelMeta::new("mail.thread.blacklist") // _name
                .description("Mail Blacklist mixin") // _description
                .abstract_()                         // models.AbstractModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("email_normalized")
                .string("Normalized Email")
                .compute("_compute_email_normalized")
                .compute_sudo(true)
                .store(true)
                .help("This field is used to search on email address as the primary email field can contain more than strictly an email address."),
            // Note : is_blacklisted sould only be used for display. As the compute is not
            // depending on the blacklist, once read, it won't be re-computed again if the
            // blacklist is modified in the same request.
            FieldDef::boolean("is_blacklisted")
                .string("Blacklist")
                .compute("_compute_is_blacklisted")
                .compute_sudo(true)
                .store(false)
                .search("_search_is_blacklisted")
                .groups("base.group_user")
                .help("If the email address is on the blacklist, the contact won't receive mass mailing anymore, from any list"),
            // messaging
            FieldDef::integer("message_bounce")
                .string("Bounce")
                .default(v!(0))
                .help("Counter of the number of bounced emails for this contact"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends(lambda self: [self._primary_email]) — the lambda
            // evaluates to ('email',) on this model
            Method::new("_compute_email_normalized", _compute_email_normalized).depends(&[Self::PRIMARY_EMAIL]),
            // @api.model
            Method::new("_search_is_blacklisted", _search_is_blacklisted).model(),
            // @api.depends('email_normalized')
            Method::new("_compute_is_blacklisted", _compute_is_blacklisted).depends(&["email_normalized"]),
            Method::new("_assert_primary_email", _assert_primary_email),
            Method::new("_message_receive_bounce", _message_receive_bounce),
            Method::new("_message_reset_bounce", _message_reset_bounce),
            Method::new("mail_action_blacklist_remove", mail_action_blacklist_remove),
            // @api.model
            Method::new("_detect_loop_sender_domain", _detect_loop_sender_domain).model(),
        ]
    }
}

method! {
    /// `_compute_email_normalized(self)` (mail_thread_blacklist.py:47),
    /// `@api.depends(lambda self: [self._primary_email])`.
    pub async fn _compute_email_normalized(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_assert_primary_email", &[], &Object::new()).await?;
        let primary_email = MailThreadBlacklist::PRIMARY_EMAIL;
        for record in recs.iter() {
            // Python: `record.email_normalized = tools.email_normalize(record[self._primary_email], strict=False)`
            let email = record.get(primary_email).await?;
            let normalized = match email.as_str() {
                Some(text) => odoo_tools::mail::email_normalize(text, false),
                None => None,
            };
            record
                .set("email_normalized", normalized.map(Value::from).unwrap_or(Value::Bool(false)))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_is_blacklisted(self, operator, value)` (mail_thread_blacklist.py:53),
    /// `@api.model`.
    pub async fn _search_is_blacklisted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Python: `if operator not in ('in', 'not in'): return NotImplemented`
        if operator != "in" && operator != "not in" {
            return Err(OdooError::internal("NotImplemented"));
        }
        recs.flush_model(Some(&["email_normalized"])).await?;
        recs.model("mail.blacklist").flush_model(Some(&["email", "active"])).await?;
        recs.call("_assert_primary_email", &[], &Object::new()).await?;

        let table = recs.class().table();
        // Python builds the sub-select as a raw `SQL(...)`; the port builds
        // the equivalent `Query` (same joins and condition): the returned
        // domain leaf carries it as a query token, which survives the
        // dynamic-call round-trip (a `Value` cannot hold an SQL object).
        let query = if operator == "in" {
            let query = Query::from_table("m", SQL::identifier(&table)?)?;
            query.add_join(
                "JOIN",
                "bl".to_string(),
                Some(TableOrName::Name("mail_blacklist".to_string())),
                SQL::new("m.email_normalized = bl.email AND bl.active")?,
            )?;
            query
        } else {
            let query = Query::from_table("m", SQL::identifier(&table)?)?;
            query.add_join(
                "LEFT JOIN",
                "bl".to_string(),
                Some(TableOrName::Name("mail_blacklist".to_string())),
                SQL::new("m.email_normalized = bl.email AND bl.active")?,
            )?;
            query.add_where(SQL::new("bl.id IS NULL")?)?;
            query
        };

        // Python: `self.env.cr.execute(SQL("%s FETCH FIRST ROW ONLY", sql));
        // res = self.env.cr.fetchall()` — check that the query matches at
        // least one row
        let sql = SQL::format("%s FETCH FIRST ROW ONLY", [SqlArg::Sql(query.select(&[])?)])?;
        let (text, params) = sql.sql_tuple();
        let cr = recs.env().cr();
        cr.execute(text, &params).await?;
        let res = cr.fetchall().await?;
        if res.is_empty() {
            // Python: `return [(0, '=', 1)]` — the FALSE domain
            return Ok(Ret::Value(v!([v!([0, "=", 1])])));
        }
        // Python: `return [('id', 'in', SQL("(%s)", sql))]` — the port
        // carries the query as a token; the domain machinery reads it back
        // with `Query::from_token`.
        let domain = Domain::condition("id", "in", query);
        Ok(Ret::Value(super::domain_value(&domain)))
    }
}

method! {
    /// `_compute_is_blacklisted(self)` (mail_thread_blacklist.py:83),
    /// `@api.depends('email_normalized')`.
    pub async fn _compute_is_blacklisted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // TODO : Should remove the sudo as compute_sudo defined on methods.
        // But if user doesn't have access to mail.blacklist, doen't work without sudo().
        let normalized_emails = recs.mapped("email_normalized").await?;
        let blacklist = recs
            .model("mail.blacklist")
            .sudo(true)
            .with_context(vals! {"active_test": true})
            .search(&v!([v!(["email", "in", Value::from_vec(normalized_emails)])]), 0, None, None)
            .await?
            .mapped("email")
            .await?;
        // Python: `set(...mapped('email'))` — normalized emails are strings,
        // so the set membership is plain string equality
        let blacklist: std::collections::HashSet<String> = blacklist
            .iter()
            .filter_map(|email| email.as_str().map(str::to_string))
            .collect();
        for record in recs.iter() {
            let email_normalized = record.get("email_normalized").await?;
            let is_blacklisted = email_normalized
                .as_str()
                .is_some_and(|email| blacklist.contains(email));
            record.set("is_blacklisted", Value::from(is_blacklisted)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_assert_primary_email(self)` (mail_thread_blacklist.py:91): check
    /// that the model has a valid `_primary_email` field.
    pub async fn _assert_primary_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not hasattr(self, "_primary_email") or not
        // isinstance(self._primary_email, str)` — the port reads the class
        // attribute as this unit's constant (a str by construction); models
        // overriding the attribute are not visible here yet.
        let primary_email = MailThreadBlacklist::PRIMARY_EMAIL;
        let field = recs.class().field(primary_email);
        if field.is_none_or(|field| field.ty != odoo_orm::fields::FieldType::Char) {
            return Err(OdooError::user(format!(
                "Invalid primary email field on model {}",
                recs.model_name()
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_message_receive_bounce(self, email, partner)` (mail_thread_blacklist.py:97):
    /// override of mail.thread generic method. Purpose is to increment the
    /// bounce counter of the record.
    pub async fn _message_receive_bounce(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _email: Value = p.get("email", Value::Null)?;
        let _partner: Value = p.get("partner", Value::Null)?;
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        for record in recs.iter() {
            // Python: `record.message_bounce = record.message_bounce + 1`
            let bounce = record.get("message_bounce").await?.as_i64().unwrap_or(0);
            record.set("message_bounce", Value::Int(bounce + 1)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_message_reset_bounce(self, email)` (mail_thread_blacklist.py:104):
    /// override of mail.thread generic method. Purpose is to reset the bounce
    /// counter of the record.
    pub async fn _message_reset_bounce(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _email: Value = p.get("email", Value::Null)?;
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        recs.write(vals! {"message_bounce": 0}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `mail_action_blacklist_remove(self)` (mail_thread_blacklist.py:110):
    /// open the unblacklist wizard, checking the access rights first (the
    /// wizard access rights currently not working as expected and allow users
    /// without access to open this wizard).
    pub async fn mail_action_blacklist_remove(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let can_access = recs.model("mail.blacklist").has_access("write").await?;
        if can_access {
            return Ok(Ret::Value(v!({
                "name": "Are you sure you want to unblacklist this Email Address?",
                "type": "ir.actions.act_window",
                "view_mode": "form",
                "res_model": "mail.blacklist.remove",
                "target": "new",
            })));
        }
        Err(OdooError::access(
            "You do not have the access right to unblacklist emails. Please contact your administrator.",
        ))
    }
}

method! {
    /// `_detect_loop_sender_domain(self, email_from_normalized)` (mail_thread_blacklist.py:126),
    /// `@api.model`: return the domain to be used to detect duplicated records
    /// created by alias.
    ///
    /// :param email_from_normalized: FROM of the incoming email, normalized
    pub async fn _detect_loop_sender_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_from_normalized: Value = p.get("email_from_normalized", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([v!(["email_normalized", "=", email_from_normalized])])))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::ret_value;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailThreadBlacklist;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.thread.blacklist"));
        assert_eq!(meta.description.as_deref(), Some("Mail Blacklist mixin"));
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        assert!(meta.abstract_);
        // the class attribute `_primary_email = 'email'`
        assert_eq!(MailThreadBlacklist::PRIMARY_EMAIL, "email");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailThreadBlacklist.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["email_normalized", "is_blacklisted", "message_bounce"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // email_normalized: Char(compute, compute_sudo=True, store=True)
        let email_normalized = field("email_normalized");
        assert_eq!(email_normalized.ty, FieldType::Char);
        assert_eq!(email_normalized.string.as_deref(), Some("Normalized Email"));
        assert_eq!(email_normalized.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_email_normalized"));
        assert_eq!(email_normalized.compute_sudo, Some(true));
        assert_eq!(email_normalized.store, Some(true));
        // is_blacklisted: Boolean(compute_sudo=True, store=False, search, groups)
        let is_blacklisted = field("is_blacklisted");
        assert_eq!(is_blacklisted.ty, FieldType::Boolean);
        assert_eq!(is_blacklisted.string.as_deref(), Some("Blacklist"));
        assert_eq!(is_blacklisted.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_is_blacklisted"));
        assert_eq!(is_blacklisted.compute_sudo, Some(true));
        assert_eq!(is_blacklisted.store, Some(false));
        assert_eq!(is_blacklisted.search.as_ref().and_then(|s| s.as_name()), Some("_search_is_blacklisted"));
        let xml_ids = |f: &FieldDef| match &f.groups {
            Some(odoo_orm::fields::GroupsSpec::XmlIds(xml_ids)) => xml_ids.as_str().to_string(),
            _ => String::new(),
        };
        assert_eq!(xml_ids(is_blacklisted), "base.group_user");
        // message_bounce: Integer('Bounce', default=0)
        let message_bounce = field("message_bounce");
        assert_eq!(message_bounce.ty, FieldType::Integer);
        assert_eq!(message_bounce.string.as_deref(), Some("Bounce"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailThreadBlacklist.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_email_normalized",
                "_search_is_blacklisted",
                "_compute_is_blacklisted",
                "_assert_primary_email",
                "_message_receive_bounce",
                "_message_reset_bounce",
                "mail_action_blacklist_remove",
                "_detect_loop_sender_domain",
            ]
        );
        // @api.depends(lambda self: [self._primary_email]) — the lambda result
        let compute = methods.iter().find(|m| m.name == "_compute_email_normalized").unwrap();
        assert_eq!(compute.flags.depends, vec!["email".to_string()]);
        // @api.model on the two search helpers
        assert!(methods.iter().find(|m| m.name == "_search_is_blacklisted").unwrap().flags.model);
        assert!(methods.iter().find(|m| m.name == "_detect_loop_sender_domain").unwrap().flags.model);
        // @api.depends('email_normalized')
        let compute_blacklisted = methods.iter().find(|m| m.name == "_compute_is_blacklisted").unwrap();
        assert_eq!(compute_blacklisted.flags.depends, vec!["email_normalized".to_string()]);
    }

    /// A bare `mail.thread.blacklist` class in a registry without a database
    /// (the environment uses a null cursor: every statement succeeds and
    /// selects nothing, and the superuser environment grants the access
    /// checks). The registered methods run as their own chains (the fixture
    /// has no super implementations).
    fn test_recs() -> Records {
        let mut registry = Registry::init("mail_thread_blacklist_test", Vec::new());
        let mut meta = MailThreadBlacklist.meta();
        meta.log_access = false; // the writes of the fixture stay bare
        let mut class = ModelClass::new("mail.thread.blacklist", meta);
        class.fields.insert("id".to_string(), FieldDef::id());
        // a child model would carry the primary email field
        let mut email = FieldDef::char("email");
        email.setup_attrs("mail.thread.blacklist", "email");
        class.fields.insert("email".to_string(), email);
        for field in MailThreadBlacklist.fields() {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("mail.thread.blacklist", &name);
            class.fields.insert(name, field);
        }
        for method in MailThreadBlacklist.methods() {
            class
                .methods
                .insert(method.name.to_string(), Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![method])));
        }
        // the base `check_access` / `check_field_access` (the writes of the
        // fixture go through them)
        let base_methods: [(&str, odoo_orm::method::MethodFn); 2] = [
            ("check_access", odoo_orm::models_access::check_access),
            ("check_field_access", odoo_orm::models_fields_access::check_field_access),
        ];
        for (name, func) in base_methods {
            class.methods.insert(
                name.to_string(),
                Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(name, func)])),
            );
        }
        registry.set_model("mail.thread.blacklist", Arc::new(class));
        // a bare `mail.blacklist` (named by the search and the access check)
        let mut blacklist = ModelClass::new("mail.blacklist", ModelMeta::new("mail.blacklist").log_access(false));
        blacklist.fields.insert("id".to_string(), FieldDef::id());
        for (name, mut field) in [
            ("email", FieldDef::char("email")),
            ("active", FieldDef::boolean("active")),
        ] {
            field.setup_attrs("mail.blacklist", name);
            blacklist.fields.insert(name.to_string(), field);
        }
        let base_methods: [(&str, odoo_orm::method::MethodFn); 2] = [
            ("check_access", odoo_orm::models_access::check_access),
            ("check_field_access", odoo_orm::models_fields_access::check_field_access),
        ];
        for (name, func) in base_methods {
            blacklist.methods.insert(
                name.to_string(),
                Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(name, func)])),
            );
        }
        registry.set_model("mail.blacklist", Arc::new(blacklist));
        Environment::null_cursor(Arc::new(registry)).model("mail.thread.blacklist")
    }

    /// The `MethodFn` of a registered method.
    fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
        MailThreadBlacklist
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    /// A chain positioning the method under test at index 0, with `base` as
    /// its `super()` implementation (an empty chain makes `call_super` fail,
    /// as in Python where there would be no next implementation).
    fn chain_with_base(base: odoo_orm::method::MethodFn) -> Arc<odoo_orm::model_class::MethodChain> {
        Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![
            Method::new("_slot", slot_fn),
            Method::new("_base", base),
        ]))
    }

    /// The placeholder of the slot the method under test takes in the chain.
    fn slot_fn<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx) -> odoo_orm::method::BoxedMethod<'a> {
        unreachable!("the slot holding the method under test is never run")
    }

    /// The base implementation the `super()` of the overrides lands on.
    fn base_none<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx) -> odoo_orm::method::BoxedMethod<'a> {
        Box::pin(async { Ok(Ret::None) })
    }

    #[tokio::test]
    async fn test_search_is_blacklisted_rejects_other_operators() {
        let recs = test_recs();
        let search = method_fn("_search_is_blacklisted");
        let err = search(
            &recs,
            &[v!("="), v!(true)],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain_with_base(base_none), 0),
        )
        .await
        .unwrap_err();
        assert_eq!(err.exception_type(), "RuntimeError");
    }

    #[tokio::test]
    async fn test_search_is_blacklisted_returns_the_false_domain_on_no_match() {
        // the null cursor fetches no row: Python returns [(0, '=', 1)]
        let recs = test_recs();
        let search = method_fn("_search_is_blacklisted");
        let ret = search(
            &recs,
            &[v!("in"), v!([true])],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain_with_base(base_none), 0),
        )
        .await
        .unwrap();
        assert_eq!(ret_value(ret, "_search_is_blacklisted").unwrap().py_repr(), "[[0, '=', 1]]");
    }

    #[tokio::test]
    async fn test_detect_loop_sender_domain_is_a_plain_leaf() {
        let recs = test_recs();
        let detect = method_fn("_detect_loop_sender_domain");
        let ret = detect(
            &recs,
            &[v!("name@domain.com")],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain_with_base(base_none), 0),
        )
        .await
        .unwrap();
        assert_eq!(
            ret_value(ret, "_detect_loop_sender_domain").unwrap().py_repr(),
            "[['email_normalized', '=', 'name@domain.com']]"
        );
    }

    #[tokio::test]
    async fn test_mail_action_blacklist_remove_returns_the_wizard_action() {
        // the fixture user is superuser: the access check grants the write on
        // mail.blacklist and the wizard action comes back
        let recs = test_recs();
        let action = method_fn("mail_action_blacklist_remove");
        let ret = action(
            &recs,
            &[],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain_with_base(base_none), 0),
        )
        .await
        .unwrap();
        let action = ret_value(ret, "mail_action_blacklist_remove").unwrap();
        assert_eq!(action.get("res_model"), Some(&v!("mail.blacklist.remove")));
        assert_eq!(action.get("type"), Some(&v!("ir.actions.act_window")));
        assert_eq!(action.get("target"), Some(&v!("new")));
        assert_eq!(action.get("view_mode"), Some(&v!("form")));
    }

    #[tokio::test]
    async fn test_assert_primary_email_passes_with_the_email_field() {
        // the fixture carries the `email` char field of a child model
        let recs = test_recs();
        let assert_primary = method_fn("_assert_primary_email");
        assert_primary(
            &recs,
            &[],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain_with_base(base_none), 0),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn test_message_receive_bounce_increments_the_counter() {
        // a new record keeps the cache writes local (no access check, no SQL)
        let recs = test_recs().browse(vec![Id::New(NewId::new())]);
        // a cached value of 4: the method adds 1 on top of it
        recs.set("message_bounce", Value::Int(4)).await.unwrap();
        let receive = method_fn("_message_receive_bounce");
        receive(
            &recs,
            &[v!("name@domain.com"), v!(false)],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain_with_base(base_none), 0),
        )
        .await
        .unwrap();
        let bounce = recs.get("message_bounce").await.unwrap();
        assert_eq!(bounce.as_i64(), Some(5), "{bounce}");
    }

    #[tokio::test]
    async fn test_message_reset_bounce_resets_the_counter() {
        let recs = test_recs().browse(vec![Id::New(NewId::new())]);
        recs.set("message_bounce", Value::Int(7)).await.unwrap();
        let reset = method_fn("_message_reset_bounce");
        reset(
            &recs,
            &[v!("name@domain.com")],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(chain_with_base(base_none), 0),
        )
        .await
        .unwrap();
        let bounce = recs.get("message_bounce").await.unwrap();
        assert_eq!(bounce.as_i64(), Some(0), "{bounce}");
    }
}
