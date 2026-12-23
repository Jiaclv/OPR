//! Port of `odoo/addons/mail/models/res_partner.py` (unit mail-mdl-models):
//! the mail redefinition of `res.partner` (chatter + blacklist + activities),
//! the find-or-create helpers and the mention suggestions.
//!
//! Python class attributes with no `ModelMeta` equivalent yet (kept as the
//! associated constants below, for the integrator): `_mail_flat_thread` and
//! `_mail_post_access`. The discuss `Store` methods (`_store_*_fields`) stay
//! `todo!()` until the mail tools unit lands.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldArgs, FieldDef, IndexSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;

use super::ret_records;
use super::ret_value;

/// `class ResPartner(models.Model)` (res_partner.py:12): update partner to add
/// a field about notification preferences. Add a generic opt-out field that
/// can be used to restrict usage of automatic email templates.
pub struct ResPartner;

impl ResPartner {
    /// `_mail_flat_thread = False` (res_partner.py:18): threads are supported,
    /// no parent is forced.
    pub const MAIL_FLAT_THREAD: bool = false;
    /// `_mail_post_access = 'read'` (res_partner.py:19): reading the document
    /// is enough to post a message on it.
    pub const MAIL_POST_ACCESS: &'static str = "read";
}

impl ModelDef for ResPartner {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'res.partner'`, `_inherit = ['mail.thread.blacklist',
        // 'res.partner', 'mail.activity.mixin']` — the name is kept (the
        // redefinition case of contract §4)
        ModelMeta {
            inherit: vec![
                "mail.thread.blacklist".into(),
                "res.partner".into(),
                "mail.activity.mixin".into(),
            ],
            ..ModelMeta::new("res.partner") // _name
        }
        // `_explanation` (res_partner.py:17)
        .explanation(
            "Adds communication and activity management to contacts. It enables the chatter \
             (message history), email blacklisting, and the ability to schedule activities.",
        )
    }

    fn fields(&self) -> Vec<FieldDef> {
        // The field redefinitions update the `res.partner` fields parameter by
        // parameter (contract §4): the port only carries the parameters the
        // Python declarations give.
        //
        // override to add and order tracking
        vec![
            FieldDef::char("name").tracking(1),
            FieldDef::char("email").tracking(1),
            FieldDef::char("email_normalized").index(IndexSpec::BTreeNotNull),
            FieldDef::char("phone").tracking(2),
            // parent_id = fields.Many2one(tracking=3) — no comodel given, the
            // base definition keeps its own
            tracking_many2one("parent_id", 3),
            tracking_many2one("user_id", 4),
            FieldDef::char("vat").tracking(5),
            // tracked field used for chatter logging purposes
            // we need this to be readable inline as tracking messages use inline HTML nodes
            FieldDef::char("contact_address_inline").tracking(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_needaction_count", _get_needaction_count),
            Method::new("_update_address", _update_address),
            Method::new("_mail_get_partners", _mail_get_partners),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            // @api.model
            Method::new("_get_view_cache_key", _get_view_cache_key).model(),
            // @api.model
            Method::new("find_or_create", find_or_create).model(),
            // @api.model
            Method::new("_find_or_create_from_emails", _find_or_create_from_emails).model(),
            Method::new("_get_mention_token", _get_mention_token),
            Method::new("_store_avatar_fields", _store_avatar_fields),
            Method::new("_store_im_status_fields", _store_im_status_fields),
            Method::new("_store_mention_fields", _store_mention_fields),
            Method::new("_store_avatar_card_fields", _store_avatar_card_fields),
            Method::new("_store_partner_fields", _store_partner_fields),
            // @api.readonly @api.model
            Method::new("get_mention_suggestions", get_mention_suggestions).readonly().model(),
            // @api.model
            Method::new("_get_mention_suggestions_domain", _get_mention_suggestions_domain).model(),
            // @api.model
            Method::new("_search_mention_suggestions", _search_mention_suggestions).model(),
        ]
    }
}

/// A `fields.Many2one(tracking=N)` redeclaration: no comodel, only the
/// tracking sequence is given (the registry composition merges it into the
/// base definition).
fn tracking_many2one(name: &str, tracking: i64) -> FieldDef {
    let mut field = FieldDef::many2one(name, "");
    if let FieldArgs::Many2one { comodel, .. } = &mut field.args {
        *comodel = None;
    }
    field.tracking(tracking)
}

// ---------------------------------------------------------------------------
// pseudo computes
// ---------------------------------------------------------------------------

method! {
    /// `_get_needaction_count(self)` (res_partner.py:35): compute the number
    /// of needaction of the current partner.
    pub async fn _get_needaction_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        recs.model("mail.notification").flush_model(Some(&["is_read", "res_partner_id"])).await?;
        let id = recs
            .id()?
            .as_i64()
            .ok_or_else(|| OdooError::internal("_get_needaction_count: the partner has no database id yet"))?;
        recs.env().cr().execute(
            r#"
            SELECT count(*) as needaction_count
            FROM mail_notification R
            WHERE R.res_partner_id = %s AND (R.is_read = false OR R.is_read IS NULL)"#,
            &[v!(id)],
        ).await?;
        let rows = recs.env().cr().dictfetchall().await?;
        let Some(row) = rows.first() else {
            return Err(OdooError::internal("_get_needaction_count: the query returned no row"));
        };
        // self.env.cr.dictfetchall()[0].get('needaction_count')
        let count = row
            .get("needaction_count")
            .cloned()
            .ok_or_else(|| OdooError::internal("_get_needaction_count: no needaction_count column"))?;
        Ok(Ret::Value(count))
    }
}

// ---------------------------------------------------------------------------
// MESSAGING
// ---------------------------------------------------------------------------

method! {
    /// `_update_address(self, vals)` (res_partner.py:49).
    pub async fn _update_address(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let tracking_disable = recs.env().context().get("tracking_disable").is_some_and(Value::is_truthy);
        let mail_notrack = recs.env().context().get("mail_notrack").is_some_and(Value::is_truthy);
        if !tracking_disable && !mail_notrack {
            let address_fields_value = ret_value(
                recs.call("_address_fields", &[], &Object::new()).await?,
                "res.partner._address_fields",
            )?;
            let touches_address = address_fields_value
                .as_slice()
                .map(|fnames| fnames.iter().any(|fname| vals.contains_key(fname.as_str().unwrap_or_default())))
                .unwrap_or(false);
            if touches_address {
                // self._track_prepare({'contact_address_inline'}) — the Python
                // set travels as a list
                recs.call("_track_prepare", &[v!([v!("contact_address_inline")])], &Object::new()).await?;
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_mail_get_partners(self, introspect_fields=False)` (res_partner.py:58):
    /// the partner itself is the default customer of the record. The
    /// per-record recordsets travel as ids (contract §14), keyed by record id
    /// like the `Base` implementation.
    pub async fn _mail_get_partners(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _introspect_fields: bool = p.get("introspect_fields", false)?;
        p.done()?;
        // dict((partner.id, partner) for partner in self)
        let mut result = Object::new();
        for partner in recs.iter() {
            let partner_id = partner
                .id()?
                .as_i64()
                .ok_or_else(|| OdooError::internal("_mail_get_partners: the partner has no database id yet"))?;
            result.insert(partner_id.to_string(), Value::from_vec(vec![partner_id]));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

// ---------------------------------------------------------------------------
// ORM
// ---------------------------------------------------------------------------

method! {
    /// `create(self, vals_list)` (res_partner.py:65), `@api.model_create_multi`:
    /// partner being created in a lot of use cases, by default consider creator
    /// want to follow the record.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        // the values travel through the super call unchanged
        let _vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mail_create_nosubscribe = recs
            .env()
            .context()
            .get("mail_create_nosubscribe")
            .map(Value::is_truthy)
            .unwrap_or(true);
        let recs = recs.with_context(vals! {"mail_create_nosubscribe": mail_create_nosubscribe});
        cx.call_super(&recs, args, kwargs).await
    }
}

method! {
    /// `_get_view_cache_key(self, view_id=None, view_type='form', **options)`
    /// (res_partner.py:72), `@api.model`: add context variable force_email in
    /// the key as _get_view depends on it.
    pub async fn _get_view_cache_key(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _view_id: Value = p.opt("view_id")?.unwrap_or(Value::Null);
        let _view_type: String = p.get("view_type", "form".to_string())?;
        let (_, _options) = p.remaining();
        p.done()?;
        // key = super()._get_view_cache_key(view_id, view_type, **options)
        let key = cx.call_super(recs, args, kwargs).await?;
        let mut key = match key {
            Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            _ => {
                return Err(OdooError::internal(
                    "res.partner._get_view_cache_key: super() did not return the key tuple",
                ))
            }
        };
        // return key + (self.env.context.get('force_email'),)
        let force_email = recs.env().context().get("force_email").cloned().unwrap_or(Value::Null);
        key.push(force_email);
        Ok(Ret::Value(Value::from_vec(key)))
    }
}

method! {
    /// `find_or_create(self, email, assert_valid_email=False)`
    /// (res_partner.py:78), `@api.model`: override to use the email_normalized
    /// field.
    pub async fn find_or_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email: String = p.get("email", String::new())?;
        let assert_valid_email: bool = p.get("assert_valid_email", false)?;
        p.done()?;
        if email.is_empty() {
            return Err(OdooError::internal("An email is required for find_or_create to work"));
        }

        let (parsed_name, parsed_email_normalized) = odoo_tools::mail::parse_contact_from_email(Some(&email));
        if parsed_email_normalized.is_empty() && assert_valid_email {
            // the Python message keeps its unsubstituted %(email)s placeholder
            return Err(OdooError::internal(
                "%(email)s is not recognized as a valid email. This is required to create a new customer.",
            ));
        }
        if !parsed_email_normalized.is_empty() {
            let domain = v!([v!(["email_normalized", "=", parsed_email_normalized.clone()])]);
            let partners = recs.search(&domain, 0, Some(1), None).await?;
            if !partners.is_empty() {
                return Ok(Ret::Records(partners));
            }
        }

        // We don't want to call `super()` to avoid searching twice on the email
        // Especially when the search `email =ilike` cannot be as efficient as
        // a search on email_normalized with a btree index
        // If you want to override `find_or_create()` your module should depend on `mail`
        let rec_name = recs.class().rec_name().unwrap_or("name").to_string();
        let mut create_values = Object::new();
        create_values.insert(
            rec_name,
            if !parsed_name.is_empty() { Value::from(parsed_name) } else { Value::from(parsed_email_normalized.clone()) },
        );
        if !parsed_email_normalized.is_empty() {
            // otherwise keep default_email in context
            create_values.insert("email".to_string(), Value::from(parsed_email_normalized));
        }
        let partners = recs.create(vec![create_values]).await?;
        Ok(Ret::Records(partners))
    }
}

method! {
    /// `_find_or_create_from_emails(self, emails, ban_emails=None,
    /// filter_found=None, additional_values=None, no_create=False,
    /// sort_key=None, sort_reverse=True)` (res_partner.py:101), `@api.model`:
    /// based on a list of emails, find or (optionally) create partners.
    /// If an email is not unique (e.g. multi-email input), only the first found
    /// valid email in input is considered. Filter and sort options allow to
    /// tweak the way we link emails to partners (e.g. share partners only, ...).
    ///
    /// Optional additional values allow to customize the created partner. Data
    /// are given per normalized email as it the creation criterion.
    ///
    /// When an email is invalid but not void, it is used for search or create.
    /// It allows updating it afterwards e.g. with notifications resend which
    /// allows fixing typos / wrong emails.
    ///
    /// :param list emails: list of emails that can be formatted;
    /// :param list ban_emails: optional list of banished emails e.g. because
    ///   it may interfere with master data like aliases;
    /// :param callable filter_found: if given, filters found partners based on
    ///   emails (a callable cannot travel through a dynamic call — see the
    ///   status file);
    /// :param dict additional_values: additional values per normalized or raw
    ///   invalid email given to partner creation. Typically used to propagate
    ///   a company_id and customer information from related record. If email
    ///   cannot be normalized, raw value is used as dict key instead;
    /// :param sort_key: an optional sorting key for sorting partners before
    ///   finding one with matching email normalized (same limitation as
    ///   ``filter_found``);
    /// :param bool sort_reverse: given to sorted (see 'reverse' argument of sort);
    /// :param bool no_create: skip the 'create' part of 'find or create'.
    ///   Allows to use tool as 'find and sort' without adding new partners in db;
    ///
    /// :return: res.partner records in a list, following order of emails. Using
    ///   a list allows to to keep Falsy values when no match. The recordsets
    ///   travel as the lists of their ids (contract §14) — one entry per input
    ///   email, an empty list for no match.
    pub async fn _find_or_create_from_emails(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let emails: Vec<String> = p.opt("emails")?.unwrap_or_default();
        let ban_emails: Option<Vec<String>> = p.opt("ban_emails")?;
        let filter_found: Value = p.opt("filter_found")?.unwrap_or(Value::Bool(false));
        let additional_values: Object = p.opt("additional_values")?.unwrap_or_default();
        let no_create: bool = p.get("no_create", false)?;
        let sort_key: Value = p.opt("sort_key")?.unwrap_or(Value::Bool(false));
        // sort_reverse feeds `sorted(key=sort_key, reverse=...)`, unreachable
        // while the callable cannot cross the call boundary
        let _sort_reverse: bool = p.get("sort_reverse", true)?;
        p.done()?;
        let empty_ban: Vec<String> = Vec::new();
        let ban_emails = ban_emails.as_ref().unwrap_or(&empty_ban);

        let mut partners = recs.model("res.partner");
        // name_emails = [tools.parse_contact_from_email(email) for email in emails]
        let name_emails: Vec<(String, String)> =
            emails.iter().map(|email| odoo_tools::mail::parse_contact_from_email(Some(email))).collect();

        // find valid emails_normalized, filtering out false / void values, and search
        // for existing partners based on those emails
        let mut emails_normalized: Vec<String> = Vec::new();
        for (_name, email_normalized) in &name_emails {
            if !email_normalized.is_empty() && !ban_emails.contains(email_normalized)
                && !emails_normalized.contains(email_normalized)
            {
                emails_normalized.push(email_normalized.clone());
            }
        }
        // find partners for invalid (but not void) emails, aka either invalid email
        // either no email and a name that will be used as email
        let mut names: Vec<String> = Vec::new();
        for (name, email_normalized) in &name_emails {
            let stripped = name.trim();
            if email_normalized.is_empty()
                && !stripped.is_empty()
                && !ban_emails.iter().any(|ban| ban == stripped)
                && !names.iter().any(|name| name == stripped)
            {
                names.push(stripped.to_string());
            }
        }
        if !emails_normalized.is_empty() || !names.is_empty() {
            let mut domains: Vec<Domain> = Vec::new();
            if !emails_normalized.is_empty() {
                domains.push(Domain::new(&v!([
                    v!(["email_normalized", "in", Value::from_vec(emails_normalized.clone())])
                ]))?);
            }
            if !names.is_empty() {
                domains.push(Domain::new(&v!([v!(["email", "in", Value::from_vec(names.clone())])]))?);
            }
            let domain = Domain::or_all(domains);
            let domain_value = Value::from_vec(domain.iter_legacy());
            partners = partners.concat_one(
                &recs.search(&domain_value, 0, None, Some("id ASC")).await?,
            )?;
            // if filter_found: partners = partners.filtered(filter_found) — a
            // callable cannot travel through a dynamic call (contract §14)
            if filter_found.is_truthy() {
                todo!("TODO(port): res_partner.py:163 the filter_found callable cannot travel through a dynamic call")
            }
        }

        if !no_create {
            // create partners for valid email without any existing partner. Keep
            // only first found occurrence of each normalized email, aka: ('Norbert',
            // 'norbert@gmail.com'), ('Norbert With Surname', 'norbert@gmail.com')'
            // -> a single partner is created for email 'norbert@gmail.com'
            let mut seen: Vec<String> = Vec::new();
            let existing_normalized: Vec<String> = partners
                .mapped("email_normalized")
                .await?
                .iter()
                .filter(|value| value.is_truthy())
                .map(|value| value.to_string())
                .collect();
            let mut notfound_name_emails: Vec<(String, String)> = Vec::new();
            for name_email in &name_emails {
                let (name, email_normalized) = name_email;
                if emails_normalized.contains(email_normalized)
                    && !existing_normalized.contains(email_normalized)
                    && !seen.contains(email_normalized)
                {
                    seen.push(email_normalized.clone());
                    notfound_name_emails.push((name.clone(), email_normalized.clone()));
                }
            }
            let mut tocreate_vals_list: Vec<Object> = Vec::new();
            let rec_name = recs.class().rec_name().unwrap_or("name").to_string();
            // create partners for valid email without any existing partner
            for (name, email_normalized) in &notfound_name_emails {
                if ban_emails.contains(email_normalized) {
                    continue;
                }
                let mut vals = Object::new();
                vals.insert(
                    rec_name.clone(),
                    if !name.is_empty() { Value::from(name.clone()) } else { Value::from(email_normalized.clone()) },
                );
                vals.insert("email".to_string(), Value::from(email_normalized.clone()));
                for (key, value) in additional_values.get(email_normalized).and_then(Value::as_object).map(|o| o.clone()).unwrap_or_default() {
                    vals.insert(key, value);
                }
                tocreate_vals_list.push(vals);
            }
            // create partners for invalid emails (aka name and not email_normalized)
            // without any existing partner
            let existing_emails: Vec<String> = partners
                .mapped("email")
                .await?
                .iter()
                .filter(|value| value.is_truthy())
                .map(|value| value.to_string())
                .collect();
            for name in &names {
                if existing_emails.contains(name) || ban_emails.contains(name) {
                    continue;
                }
                let mut vals = Object::new();
                vals.insert(rec_name.clone(), Value::from(name.clone()));
                vals.insert("email".to_string(), Value::from(name.clone()));
                for (key, value) in additional_values.get(name).and_then(Value::as_object).map(|o| o.clone()).unwrap_or_default() {
                    vals.insert(key, value);
                }
                tocreate_vals_list.push(vals);
            }
            // create partners once, avoid current user being followers of those
            if !tocreate_vals_list.is_empty() {
                let created = recs
                    .with_context(vals! {"mail_create_nosubscribe": true})
                    .create(tocreate_vals_list)
                    .await?;
                partners = partners.concat_one(&created)?;
            }
        }

        // sort partners (already ordered based on search)
        // if sort_key: partners = partners.sorted(key=sort_key, reverse=sort_reverse)
        //   — a callable cannot travel through a dynamic call (contract §14)
        if sort_key.is_truthy() {
            todo!("TODO(port): res_partner.py:203 the sort_key callable cannot travel through a dynamic call")
        }

        // return the partner matching each input email, following the input
        // order; no match gives the empty recordset, carried as an empty id list
        let mut result: Vec<Value> = Vec::with_capacity(name_emails.len());
        for ((name, email_normalized), email) in name_emails.iter().zip(emails.iter()) {
            let mut found: Option<Records> = None;
            for partner in partners.iter() {
                let partner_email_normalized = partner.get("email_normalized").await?;
                let partner_email = partner.get("email").await?;
                let partner_name = partner.get("name").await?;
                let matches = (!email_normalized.is_empty() && partner_email_normalized.as_str() == Some(email_normalized.as_str()))
                    || (email_normalized.is_empty()
                        && !email.is_empty()
                        && partner_email.as_str() == Some(email.as_str()))
                    || (email_normalized.is_empty()
                        && !name.is_empty()
                        && partner_name.as_str() == Some(name.as_str()));
                if matches {
                    found = Some(partner);
                    break;
                }
            }
            match found {
                Some(partner) => result.push(Value::from_vec(partner.int_ids()?)),
                // self.env['res.partner']
                None => result.push(Value::Array(Vec::new())),
            }
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

// ---------------------------------------------------------------------------
// DISCUSS
// ---------------------------------------------------------------------------

method! {
    /// `_get_mention_token(self)` (res_partner.py:221): return a scoped
    /// limited access token that indicates the current partner can be
    /// mentioned in messages.
    ///
    /// :rtype: str
    pub async fn _get_mention_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _scope: Value = p.get("scope", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        todo!("TODO(port): res_partner.py:228 uses tools.misc.limited_field_access_token (tools/misc unit)")
    }
}

method! {
    /// `_store_avatar_fields(self, res)` (res_partner.py:230): the fields the
    /// discuss `Store` reads on the avatar of a partner.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList` (the
    // discuss Store tool, mail/tools/discuss.py, is not ported yet — the mail
    // tools unit); the `res` parameter will then carry the field list.
    pub async fn _store_avatar_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_partner.py:230 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_im_status_fields(self, res)` (res_partner.py:234): the fields
    /// the discuss `Store` reads on the IM status of a partner.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList` (mail
    // tools unit).
    pub async fn _store_im_status_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_partner.py:234 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_mention_fields(self, res)` (res_partner.py:238): the fields the
    /// discuss `Store` reads on the mentions of a partner.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList` (mail
    // tools unit).
    pub async fn _store_mention_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_partner.py:238 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_avatar_card_fields(self, res)` (res_partner.py:241): the fields
    /// the discuss `Store` reads on the avatar card of a partner.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList` (mail
    // tools unit).
    pub async fn _store_avatar_card_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_partner.py:241 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_partner_fields(self, res)` (res_partner.py:250): the fields the
    /// discuss `Store` reads on a partner.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList` (mail
    // tools unit).
    pub async fn _store_partner_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_partner.py:250 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `get_mention_suggestions(self, search, limit=8,
    /// internal_users_only=False)` (res_partner.py:259), `@api.readonly`
    /// `@api.model`: return 'limit'-first partners' such that the name or email
    /// matches a 'search' string. Prioritize partners that are also (internal)
    /// users, and then extend the research to all partners.
    ///
    // TODO(port): the `Store` construction and the roles addition below need
    // `mail.tools.discuss.Store` (mail tools unit); the partner search and the
    // roles search are ported.
    pub async fn get_mention_suggestions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let search: String = p.get("search", String::new())?;
        let limit: i64 = p.get("limit", 8)?;
        let internal_users_only: bool = p.get("internal_users_only", false)?;
        p.done()?;
        let domain = ret_value(
            recs.call("_get_mention_suggestions_domain", &[v!(search.clone())], &Object::new()).await?,
            "res.partner._get_mention_suggestions_domain",
        )?;
        let mut domain = Domain::new(&domain)?;
        if internal_users_only {
            // domain &= Domain("partner_share", "=", False)
            domain = domain.and_(Domain::condition("partner_share", "=", Value::Bool(false)));
        }
        let partners = ret_records(
            recs.call("_search_mention_suggestions", &[Value::from_vec(domain.iter_legacy())], &vals! {"limit": limit})
                .await?,
            "res.partner._search_mention_suggestions",
        )?;
        // store = Store().add(partners, ...) — needs the discuss Store tool.
        // The roles search below runs after the Store construction in Python;
        // the port runs it before the (panicking) Store seam, it has no side
        // effect (see the status file).
        match recs.model("res.role").search(&v!([v!(["name", "ilike", search])]), 0, Some(8), None).await {
            Ok(_roles) => {
                // store.add(roles, ["name", "user_ids_count"])
            }
            // except AccessError: pass
            Err(err) if matches!(err, OdooError::AccessError(_) | OdooError::AccessDenied(_)) => {}
            Err(err) => return Err(err),
        }
        let _ = partners;
        todo!("TODO(port): res_partner.py:267 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_get_mention_suggestions_domain(self, search)` (res_partner.py:281),
    /// `@api.model`: the mention search domain, in its legacy list form.
    pub async fn _get_mention_suggestions_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let search: String = p.get("search", String::new())?;
        p.done()?;
        let _ = recs;
        // (Domain('name', 'ilike', search) | Domain('email', 'ilike', search))
        //     & Domain('active', '=', True)
        let domain = Domain::condition("name", "ilike", Value::from(search.clone()))
            .or_(Domain::condition("email", "ilike", Value::from(search)))
            .and_(Domain::condition("active", "=", Value::Bool(true)));
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_search_mention_suggestions(self, domain, limit, extra_domain=None)`
    /// (res_partner.py:285), `@api.model`: the 'limit'-first partners matching
    /// ``domain``, prioritizing the (internal) users.
    pub async fn _search_mention_suggestions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_value: Value = p.get("domain", v!([]))?;
        let limit: i64 = p.get("limit", 8)?;
        let extra_domain: Option<Value> = p.opt("extra_domain")?;
        p.done()?;
        let domain = Domain::new(&domain_value)?;
        // domain_is_user = Domain('user_ids', '!=', False)
        //     & Domain('user_ids.active', '=', True) & domain
        let domain_is_user = Domain::condition("user_ids", "!=", Value::Bool(false))
            .and_(Domain::condition("user_ids.active", "=", Value::Bool(true)))
            .and_(domain.clone());
        let mut priority_conditions = vec![
            // Search partners that are internal users
            domain_is_user.clone().and_(Domain::condition("partner_share", "=", Value::Bool(false))),
            // Search partners that are users
            domain_is_user,
            // Search partners that are not users
            domain,
        ];
        if let Some(extra_domain) = extra_domain {
            priority_conditions.push(Domain::new(&extra_domain)?);
        }
        let mut partners = recs.model("res.partner");
        for condition in priority_conditions {
            let remaining_limit = limit - partners.len() as i64;
            if remaining_limit <= 0 {
                break;
            }
            // We are using _search to avoid the default order that is
            // automatically added by the search method. "Order by" makes the
            // query really slow.
            let partner_ids: Vec<Value> =
                partners.ids().iter().filter_map(|id| id.as_i64()).map(Value::Int).collect();
            let combined =
                Domain::condition("id", "not in", Value::from_vec(partner_ids)).and_(condition);
            let token = ret_value(
                recs.call("_search", &[Value::from_vec(combined.iter_legacy())], &vals! {"limit": remaining_limit})
                    .await?,
                "res.partner._search",
            )?;
            let query = Query::from_token(&token).ok_or_else(|| {
                OdooError::internal("res.partner._search did not return its query as a token")
            })?;
            let ids = query.get_result_ids().await?;
            partners = partners.union_one(&recs.browse(ids.iter().copied().map(Id::Db).collect::<Vec<_>>()))?;
        }
        Ok(Ret::Records(partners))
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
        let def = ResPartner;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _name = 'res.partner' with the mail inherits (the redefinition case)
        assert_eq!(meta.name.as_deref(), Some("res.partner"));
        assert_eq!(
            meta.inherit,
            vec![
                "mail.thread.blacklist".to_string(),
                "res.partner".to_string(),
                "mail.activity.mixin".to_string(),
            ]
        );
        assert_eq!(
            meta.explanation.as_deref(),
            Some(
                "Adds communication and activity management to contacts. It enables the chatter \
                 (message history), email blacklisting, and the ability to schedule activities."
            )
        );
        // the class attributes kept as associated constants
        assert!(!ResPartner::MAIL_FLAT_THREAD);
        assert_eq!(ResPartner::MAIL_POST_ACCESS, "read");
    }

    #[test]
    fn test_fields_carry_only_the_redefinition_parameters() {
        let fields = ResPartner.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "email",
                "email_normalized",
                "phone",
                "parent_id",
                "user_id",
                "vat",
                "contact_address_inline",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        use odoo_orm::fields::TrackingSpec;
        let tracking_of = |name: &str| field(name).tracking;
        // name = fields.Char(tracking=1)
        assert_eq!(field("name").ty, odoo_orm::fields::FieldType::Char);
        assert_eq!(tracking_of("name"), Some(TrackingSpec::Sequence(1)));
        assert_eq!(tracking_of("email"), Some(TrackingSpec::Sequence(1)));
        assert_eq!(tracking_of("phone"), Some(TrackingSpec::Sequence(2)));
        assert_eq!(tracking_of("vat"), Some(TrackingSpec::Sequence(5)));
        // email_normalized = fields.Char(index='btree_not_null')
        assert_eq!(field("email_normalized").index, Some(IndexSpec::BTreeNotNull));
        assert!(tracking_of("email_normalized").is_none());
        // parent_id = fields.Many2one(tracking=3) — no comodel given
        assert_eq!(tracking_of("parent_id"), Some(TrackingSpec::Sequence(3)));
        let FieldArgs::Many2one { comodel, .. } = &field("parent_id").args else {
            panic!("parent_id is a Many2one");
        };
        assert_eq!(comodel, &None);
        assert_eq!(tracking_of("user_id"), Some(TrackingSpec::Sequence(4)));
        // contact_address_inline = fields.Char(tracking=True)
        assert_eq!(tracking_of("contact_address_inline"), Some(TrackingSpec::Tracked));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResPartner.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_needaction_count",
                "_update_address",
                "_mail_get_partners",
                "create",
                "_get_view_cache_key",
                "find_or_create",
                "_find_or_create_from_emails",
                "_get_mention_token",
                "_store_avatar_fields",
                "_store_im_status_fields",
                "_store_mention_fields",
                "_store_avatar_card_fields",
                "_store_partner_fields",
                "get_mention_suggestions",
                "_get_mention_suggestions_domain",
                "_search_mention_suggestions",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.model_create_multi
        assert!(flags_of("create").create_multi);
        // @api.model
        assert!(flags_of("_get_view_cache_key").model);
        assert!(flags_of("find_or_create").model);
        assert!(flags_of("_find_or_create_from_emails").model);
        assert!(flags_of("_get_mention_suggestions_domain").model);
        assert!(flags_of("_search_mention_suggestions").model);
        // @api.readonly @api.model
        assert!(flags_of("get_mention_suggestions").model);
        assert!(flags_of("get_mention_suggestions").readonly);
        // no decorator on the others
        assert!(!flags_of("_get_needaction_count").model);
        assert!(!flags_of("_update_address").model);
        assert!(!flags_of("_mail_get_partners").model);
        assert!(!flags_of("_get_mention_token").model);
        assert!(!flags_of("_store_partner_fields").model);
    }

    #[test]
    fn test_mention_suggestions_domain_is_the_python_expression() {
        // (Domain('name', 'ilike', search) | Domain('email', 'ilike', search))
        //     & Domain('active', '=', True)
        let domain = Domain::condition("name", "ilike", v!("bob"))
            .or_(Domain::condition("email", "ilike", v!("bob")))
            .and_(Domain::condition("active", "=", Value::Bool(true)));
        let legacy = Value::from_vec(domain.iter_legacy());
        // the legacy prefix form: ['&', '|', (name ilike), (email ilike),
        //     (active = True)] — the same domain Odoo sends over the wire
        assert_eq!(
            legacy,
            v!([
                "&",
                "|",
                v!(["name", "ilike", "bob"]),
                v!(["email", "ilike", "bob"]),
                v!(["active", "=", true]),
            ])
        );
    }
}
