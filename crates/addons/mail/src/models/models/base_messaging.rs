//! Port of the recipients-mail features of
//! `odoo/addons/mail/models/models.py` lines 239-579 (unit mail-mdl-models):
//! `_message_add_default_recipients`, `_message_get_default_recipients`,
//! `_message_add_suggested_recipients`,
//! `_message_get_suggested_recipients_batch`, `_sort_suggested_messages` and
//! `_message_get_suggested_recipients`. They are registered on `Base` by the
//! sibling module `base`.
//!
//! The recordsets Python keeps inside the per-record dicts travel as ids
//! across the dynamic-call boundary (contract §14): a `partners` entry is the
//! list of `res.partner` ids, keyed by record id like every Python dict.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;

use super::base::value_key_of_id;
use super::ret_value;

/// `email_key(email)` (models.py:300, 422): `email_normalize(email,
/// strict=False) or email.strip()`.
fn email_key(email: &str) -> String {
    match odoo_tools::mail::email_normalize(email, false) {
        Some(normalized) => normalized,
        None => email.trim().to_string(),
    }
}

/// `tools.misc.unique(...)`: the first-seen-order dedup of the ported
/// `odoo.tools.misc.unique`.
fn unique(ids: Vec<i64>) -> Vec<i64> {
    let mut seen: Vec<i64> = Vec::with_capacity(ids.len());
    for id in ids {
        if !seen.contains(&id) {
            seen.push(id);
        }
    }
    seen
}

/// The decoded `suggested` entry of the `_message_add_*_recipients` pair:
/// the email lists and the partner ids (Python keeps recordsets).
#[derive(Clone, Debug, Default)]
struct Suggested {
    email_to_lst: Vec<String>,
    email_cc_lst: Vec<String>,
    partners: Vec<i64>,
    cc_partners: Vec<i64>,
}

/// Encode a `Suggested` entry the way the registered methods carry it.
fn suggested_to_value(suggested: &Suggested) -> Value {
    Value::Object(vals! {
        "email_to_lst": Value::from_vec(suggested.email_to_lst.clone()),
        "email_cc_lst": Value::from_vec(suggested.email_cc_lst.clone()),
        "partners": Value::from_vec(suggested.partners.clone()),
        "cc_partners": Value::from_vec(suggested.cc_partners.clone()),
    })
}

/// Decode a `Suggested` entry a registered method carries.
fn suggested_of_value(value: &Value, what: &str) -> OdooResult<Suggested> {
    let object = value
        .as_object()
        .ok_or_else(|| OdooError::internal(format!("{what}: the entry is not a dict")))?;
    let emails_of = |key: &str| -> Vec<String> {
        object
            .get(key)
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default()
    };
    let ids_of = |key: &str| -> Vec<i64> {
        object
            .get(key)
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default()
    };
    Ok(Suggested {
        email_to_lst: emails_of("email_to_lst"),
        email_cc_lst: emails_of("email_cc_lst"),
        partners: ids_of("partners"),
        cc_partners: ids_of("cc_partners"),
    })
}

/// The per-record bookkeeping of the batch: `record id key -> Suggested`
/// (the Python `suggested` dict keyed by record).
struct SuggestedBook {
    entries: Vec<(String, Suggested)>,
}

impl SuggestedBook {
    fn new() -> Self {
        SuggestedBook { entries: Vec::new() }
    }

    fn key_of(&mut self, key: &str) -> OdooResult<&mut Suggested> {
        self.entries
            .iter_mut()
            .find(|(entry_key, _)| entry_key == key)
            .map(|(_, entry)| entry)
            .ok_or_else(|| OdooError::internal("the suggested recipients have no entry for the record"))
    }

    fn get(&self, key: &str) -> OdooResult<&Suggested> {
        self.entries
            .iter()
            .find(|(entry_key, _)| entry_key == key)
            .map(|(_, entry)| entry)
            .ok_or_else(|| OdooError::internal("the suggested recipients have no entry for the record"))
    }

    fn insert(&mut self, key: String, entry: Suggested) {
        self.entries.push((key, entry));
    }
}

/// The email list of a `Suggested` entry by field name (`email_to_lst` /
/// `email_cc_lst` — the Python `suggested[record.id][lst_field]`).
fn entry_fields(entry: &Suggested, lst_field: &str) -> Vec<String> {
    match lst_field {
        "email_to_lst" => entry.email_to_lst.clone(),
        _ => entry.email_cc_lst.clone(),
    }
}

method! {
    /// `_message_add_default_recipients(self)` (models.py:239): generic
    /// implementation for finding default recipient to mail on a recordset.
    /// This method is a generic implementation available for all models as we
    /// could send an email through mail templates on models not inheriting
    /// from mail.thread. For that purpose we use mail methods to find partners
    /// (customers) and primary emails.
    ///
    /// Override this method on a specific model to implement model-specific
    /// behavior.
    ///
    /// The `partners` entries travel as the ids of the customer recordsets
    /// (`Value` objects cannot carry recordsets — contract §14).
    pub async fn _message_add_default_recipients(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let customers_value = ret_value(
            recs.call("_mail_get_partners", &[], &Object::new()).await?,
            "Base._mail_get_partners",
        )?;
        let customers = customers_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("Base._mail_get_partners did not return an object"))?;
        let primary_emails_value = ret_value(
            recs.call("_mail_get_primary_email", &[], &Object::new()).await?,
            "Base._mail_get_primary_email",
        )?;
        let primary_emails = primary_emails_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("Base._mail_get_primary_email did not return an object"))?;

        let mut res = Object::new();
        for record in recs.iter() {
            let key = value_key_of_id(record.id()?)?;
            let mut email_cc_lst: Vec<String> = Vec::new();
            let mut email_to_lst: Vec<String> = Vec::new();
            // consider caller is going to filter / handle so don't filter anything
            let recipients_all = customers.get(&key).cloned().unwrap_or(Value::Null);
            // to computation
            let mut email_to = primary_emails.get(&key).cloned().unwrap_or(Value::Bool(false));
            if !email_to.is_truthy() {
                email_to = Value::Bool(false);
                for fname in
                    ["email_from", "x_email_from", "email", "x_email", "partner_email", "email_normalized"]
                {
                    if record.contains_field(fname) {
                        let value = record.get(fname).await?;
                        if value.is_truthy() {
                            email_to = value;
                            break;
                        }
                    }
                }
            }
            if email_to.is_truthy() {
                // keep value to ease debug / trace update if cannot normalize
                let mut split = odoo_tools::mail::email_split_and_format_normalize(&email_to.to_string());
                if split.is_empty() {
                    split = vec![email_to.to_string()];
                }
                email_to_lst = split;
            }
            // cc computation
            let mut cc_fn: Option<String> = None;
            for fname in ["email_cc", "partner_email_cc", "x_email_cc"] {
                if record.contains_field(fname) && record.get(fname).await?.is_truthy() {
                    cc_fn = Some(fname.to_string());
                    break;
                }
            }
            if let Some(cc_fname) = cc_fn {
                let cc_value = record.get(&cc_fname).await?;
                let mut split = odoo_tools::mail::email_split_and_format_normalize(&cc_value.to_string());
                if split.is_empty() {
                    split = vec![cc_value.to_string()];
                }
                email_cc_lst = split;
            }

            res.insert(
                key,
                Value::Object(vals! {
                    "email_cc_lst": Value::from_vec(email_cc_lst),
                    "email_to_lst": Value::from_vec(email_to_lst),
                    "partners": recipients_all,
                }),
            );
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_message_get_default_recipients(self, with_cc=False, all_tos=False)`
    /// (models.py:288): compute and filter default recipients to mail on a
    /// recordset. Heuristics is to find a customer (res.partner record)
    /// holding a email. Then we fallback on email fields, beginning with field
    /// optionally defined using `_primary_email` attribute. Email can be
    /// prioritized compared to partner if `_mail_defaults_to_email` class
    /// parameter is set.
    ///
    /// :param with_cc: take into account CC-like field. By default those are
    ///   not considered as valid for 'default recipients' e.g. in mailings,
    ///   automated actions, ...
    /// :param all_tos: DEPRECATED
    pub async fn _message_get_default_recipients(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let with_cc: bool = p.get("with_cc", false)?;
        let all_tos: bool = p.get("all_tos", false)?;
        p.done()?;
        let _ = all_tos; // deprecated, unused

        // prioritize_email = getattr(self, '_mail_defaults_to_email', False)
        let prioritize_email = super::base::mail_class_attr(recs, "_mail_defaults_to_email", Value::Bool(false))?
            .is_truthy();
        let found_value = ret_value(
            recs.call("_message_add_default_recipients", &[], &Object::new()).await?,
            "Base._message_add_default_recipients",
        )?;
        let found = found_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("Base._message_add_default_recipients did not return an object"))?;

        // ban emails: never propose aliases
        let mut all_emails: Vec<String> = Vec::new();
        for defaults in found.values() {
            let defaults = suggested_of_value(defaults, "_message_add_default_recipients")?;
            all_emails.extend(defaults.email_to_lst.iter().cloned());
            if with_cc {
                all_emails.extend(defaults.email_cc_lst.iter().cloned());
            }
            // defaults['partners'].mapped('email_normalized')
            let partners =
                recs.model("res.partner").browse(defaults.partners.iter().copied().map(Id::Db).collect::<Vec<_>>());
            for email in partners.mapped("email_normalized").await? {
                if email.is_truthy() {
                    all_emails.push(email.to_string());
                }
            }
        }
        let mut ban_emails: Vec<String> = Vec::new();
        // ban emails: don't propose odoobot unless another active partner has the same email
        let root_email = recs
            .env()
            .ref_("base.partner_root", true)
            .await?
            .ok_or_else(|| OdooError::internal("ref base.partner_root did not return a record"))?
            .get("email_normalized")
            .await?
            .to_string();
        let root_in_all_emails = all_emails.iter().any(|email| email == &root_email);
        let root_domain = v!([v!(["email_normalized", "=", root_email.clone()])]);
        if root_in_all_emails && recs.model("res.partner").search_count(&root_domain, Some(1)).await? == 0 {
            ban_emails.push(root_email);
        }
        // ban_emails += self.env['mail.alias.domain'].sudo()._find_aliases(
        //     [email_key(e) for e in all_emails if e and e.strip()])
        let alias_keys: Vec<Value> = all_emails
            .iter()
            .filter(|email| !email.is_empty() && !email.trim().is_empty())
            .map(|email| Value::from(email_key(email)))
            .collect();
        let aliases_value = ret_value(
            recs.model("mail.alias.domain")
                .sudo(true)
                .call("_find_aliases", &[Value::from_vec(alias_keys)], &Object::new())
                .await?,
            "mail.alias.domain._find_aliases",
        )?;
        if let Some(aliases) = aliases_value.as_slice() {
            ban_emails.extend(aliases.iter().filter_map(Value::as_str).map(str::to_string));
        }

        // fetch default recipients for each record
        let mut res = Object::new();
        for record in recs.iter() {
            let key = value_key_of_id(record.id()?)?;
            let defaults = suggested_of_value(
                found
                    .get(&key)
                    .ok_or_else(|| OdooError::internal("_message_get_default_recipients: no defaults for the record"))?,
                "_message_add_default_recipients",
            )?;
            let customers =
                recs.model("res.partner").browse(defaults.partners.iter().copied().map(Id::Db).collect::<Vec<_>>());
            let email_cc_lst: Vec<String> = if with_cc { defaults.email_cc_lst.clone() } else { Vec::new() };
            let email_to_lst = defaults.email_to_lst.clone();

            // pure default recipients, skip public and banned emails
            let ban = ban_emails.clone();
            let recipients_all = customers
                .filtered(|partner| {
                    let ban = ban.clone();
                    Box::pin(async move {
                        let is_public = partner.get("is_public").await?;
                        let email_normalized = partner.get("email_normalized").await?;
                        Ok(!is_public.is_truthy()
                            && (!email_normalized.is_truthy()
                                || !ban.contains(&email_normalized.to_string())))
                    })
                })
                .await?;
            let recipients = customers
                .filtered(|partner| {
                    let ban = ban.clone();
                    Box::pin(async move {
                        let is_public = partner.get("is_public").await?;
                        let email_normalized = partner.get("email_normalized").await?;
                        Ok(!is_public.is_truthy()
                            && email_normalized.is_truthy()
                            && !ban.contains(&email_normalized.to_string()))
                    })
                })
                .await?;
            // filter emails, skip banned mails
            let email_cc_lst: Vec<String> = email_cc_lst
                .into_iter()
                .filter(|email| !ban_emails.contains(email))
                .collect();
            let email_to_lst: Vec<String> = email_to_lst
                .into_iter()
                .filter(|email| !ban_emails.contains(email))
                .collect();

            // prioritize recipients: default unless asked through '_mail_defaults_to_email',
            // or when no email_to
            let partner_ids: Vec<i64>;
            let email_to: String;
            if !prioritize_email || email_to_lst.is_empty() {
                // if no valid recipients nor emails, fallback on recipients even
                // invalid to have at least some information
                if !recipients.is_empty() {
                    partner_ids = recipients.int_ids()?;
                    email_to = String::new();
                } else {
                    let recipients_emails = recipients_all.mapped("email").await?;
                    let all_match = !recipients_all.is_empty()
                        && recipients_all.len() == email_to_lst.len()
                        && email_to_lst
                            .iter()
                            .all(|email| recipients_emails.contains(&Value::from(email.as_str())));
                    if all_match {
                        // here we just have partners with invalid emails, same as email fields
                        partner_ids = recipients_all.int_ids()?;
                        email_to = String::new();
                    } else {
                        partner_ids =
                            if email_to_lst.is_empty() { recipients_all.int_ids()? } else { Vec::new() };
                        email_to = email_to_lst.join(",");
                    }
                }
            } else {
                // if emails match partners, use partners to have more information
                let recipients_normalized = recipients.mapped("email_normalized").await?;
                let mut all_match = recipients.len() == email_to_lst.len();
                for email in &email_to_lst {
                    let normalized = odoo_tools::mail::email_normalize(email, true);
                    match normalized {
                        Some(normalized) => {
                            if !recipients_normalized.contains(&Value::from(normalized.as_str())) {
                                all_match = false;
                                break;
                            }
                        }
                        // Python: `None in [...]` is False
                        None => {
                            all_match = false;
                            break;
                        }
                    }
                }
                if all_match {
                    partner_ids = recipients.int_ids()?;
                    email_to = String::new();
                } else {
                    partner_ids = Vec::new();
                    email_to = email_to_lst.join(",");
                }
            }
            res.insert(
                key,
                Value::Object(vals! {
                    "email_cc": email_cc_lst.join(","),
                    "email_to": email_to,
                    "partner_ids": Value::from_vec(partner_ids),
                }),
            );
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_message_add_suggested_recipients(self, force_primary_email=False)`
    /// (models.py:369): generic implementation for finding suggested recipient
    /// to mail on a recordset. The `partners` entries travel as ids (contract
    /// §14).
    pub async fn _message_add_suggested_recipients(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force_primary_email: Value = p.get("force_primary_email", Value::Bool(false))?;
        p.done()?;

        // suggested = {record.id: {'email_to_lst': [], 'partners': self.env['res.partner']}}
        let mut suggested = SuggestedBook::new();
        for record in recs.iter() {
            suggested.insert(value_key_of_id(record.id()?)?, Suggested::default());
        }
        let defaults_value = ret_value(
            recs.call("_message_add_default_recipients", &[], &Object::new()).await?,
            "Base._message_add_default_recipients",
        )?;
        let defaults = defaults_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("Base._message_add_default_recipients did not return an object"))?;

        // add responsible
        let user_field = recs.class().field("user_id");
        if let Some(user_field) = user_field {
            if user_field.ty == odoo_orm::fields::FieldType::Many2one
                && user_field.comodel() == Some("res.users")
            {
                // SUPERUSER because of a read on res.users that would crash otherwise
                let env_partner = recs.env().user().recs("partner_id").await?;
                for record_su in recs.sudo(true).iter() {
                    let responsible = record_su.recs("user_id").await?.recs("partner_id").await?;
                    // if record_su.user_id.partner_id == self.env.user.partner_id
                    if responsible == env_partner {
                        continue;
                    }
                    for id in responsible.ids() {
                        if let Some(pid) = id.as_i64() {
                            suggested.key_of(&value_key_of_id(record_su.id()?)?)?.partners.push(pid);
                        }
                    }
                }
            }
        }

        // add customers
        for (record_id, values) in &defaults {
            let values = suggested_of_value(values, "_message_add_default_recipients")?;
            if let Ok(entry) = suggested.key_of(record_id) {
                // suggested[record_id]['partners'] |= values['partners'] — the union
                for pid in values.partners {
                    if !entry.partners.contains(&pid) {
                        entry.partners.push(pid);
                    }
                }
            }
        }

        // add email
        for record in recs.iter() {
            let key = value_key_of_id(record.id()?)?;
            if force_primary_email.is_truthy() {
                let emails =
                    odoo_tools::mail::email_split_and_format_normalize(&force_primary_email.to_string());
                suggested.key_of(&key)?.email_to_lst.extend(emails);
            } else {
                let defaults_entry = defaults
                    .get(&key)
                    .map(|values| suggested_of_value(values, "_message_add_default_recipients"))
                    .transpose()?
                    .unwrap_or_default();
                suggested.key_of(&key)?.email_to_lst.extend(defaults_entry.email_to_lst);
            }
        }

        let mut res = Object::new();
        for (key, entry) in &suggested.entries {
            res.insert(key.clone(), suggested_to_value(entry));
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_message_get_suggested_recipients_batch(self, reply_discussion=False,
    /// reply_message=None, no_create=True, primary_email=False,
    /// additional_partners=None)` (models.py:400): get suggested recipients,
    /// contextualized depending on discussion. This method automatically
    /// filters out emails and partners linked to aliases or alias domains.
    ///
    /// :param bool reply_discussion: consider user replies to the discussion.
    ///   Last relevant message is fetched and used to search for additional
    ///   'To' and 'Cc' to propose;
    /// :param <mail.message> reply_message: specific message user is
    ///   replying-to (it travels as its ids). Bypasses 'reply_discussion';
    /// :param bool no_create: do not create partners when emails are not
    ///   linked to existing partners, see '_partner_find_from_emails';
    /// :param bool primary_email: new primary_email that isn't stored inside DB;
    /// :param bool additional_partners: partners that needs to be added to the
    ///   suggested recipients (they travel as ids);
    ///
    /// :returns: list of dictionaries (per suggested recipient) containing:
    ///   * create_values:         dict: data to populate new partner, if not found
    ///   * email:                 str: email of recipient
    ///   * name:                  str: name of the recipient
    ///   * partner_id:            int: recipient partner id
    pub async fn _message_get_suggested_recipients_batch(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reply_discussion: bool = p.get("reply_discussion", false)?;
        let reply_message_ids: Vec<i64> = p.opt("reply_message")?.unwrap_or_default();
        let no_create: bool = p.get("no_create", true)?;
        let primary_email: Value = p.get("primary_email", Value::Bool(false))?;
        let additional_partner_ids: Vec<i64> = p.opt("additional_partners")?.unwrap_or_default();
        p.done()?;

        let is_mail_thread = recs.contains_field("message_partner_ids");
        let suggested_record_value = ret_value(
            recs.call(
                "_message_add_suggested_recipients",
                &[],
                &vals! {"force_primary_email": primary_email.clone()},
            )
            .await?,
            "Base._message_add_suggested_recipients",
        )?;
        let suggested_record = suggested_record_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("Base._message_add_suggested_recipients did not return an object"))?;
        let decode_suggested =
            |value: Option<&Value>| -> OdooResult<Suggested> {
                value
                    .map(|value| suggested_of_value(value, "_message_add_suggested_recipients"))
                    .transpose()
                    .map(|entry| entry.unwrap_or_default())
            };

        // copy suggested based on records, then add those from context
        let mut suggested = SuggestedBook::new();
        for record in recs.iter() {
            let key = value_key_of_id(record.id()?)?;
            let mut entry = decode_suggested(suggested_record.get(&key))?;
            entry.email_cc_lst = Vec::new();
            entry.cc_partners = Vec::new();
            // partners + (additional_partners or self.env['res.partner'])
            for pid in &additional_partner_ids {
                if !entry.partners.contains(pid) {
                    entry.partners.push(*pid);
                }
            }
            suggested.insert(key, entry);
        }

        // find last relevant message
        let mut messages = recs.model("mail.message");
        if reply_discussion && recs.contains_field("message_ids") {
            let thread_messages = recs.recs("message_ids").await?;
            messages = match recs
                .call("_sort_suggested_messages", &[Value::from_vec(thread_messages.int_ids()?)], &Object::new())
                .await?
            {
                Ret::Records(sorted) => sorted,
                _ => return Err(OdooError::internal("_sort_suggested_messages did not return records")),
            };
        }
        // fetch answer-based recipients as well as author
        if !reply_message_ids.is_empty() || !messages.is_empty() {
            for record in recs.iter() {
                let record_id = record.id()?.as_i64().unwrap_or(0);
                // reply_message or next((msg for msg in messages if ...),
                //     self.env['mail.message'])
                let mut record_msg = recs.model("mail.message");
                if !reply_message_ids.is_empty() {
                    record_msg =
                        recs.model("mail.message").browse(reply_message_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
                } else {
                    for msg in messages.iter() {
                        let res_id = msg.get("res_id").await?;
                        let message_type = msg.get("message_type").await?.to_string();
                        if res_id.as_i64() == Some(record_id)
                            && (message_type == "comment" || message_type == "email")
                        {
                            record_msg = msg;
                            break;
                        }
                    }
                }
                if record_msg.is_empty() {
                    continue;
                }
                let key = value_key_of_id(record.id()?)?;
                let entry = suggested.key_of(&key)?;
                // direct recipients, and author if not archived / root
                let partners = record_msg
                    .recs("partner_ids")
                    .await?
                    .union_one(&record_msg.recs("author_id").await?)?;
                let partners = partners
                    .filtered(|partner| Box::pin(async move { Ok(partner.get("active").await?.is_truthy()) }))
                    .await?;
                entry.partners.extend(partners.int_ids()?);
                let cc_partners = record_msg
                    .recs("partner_cc_ids")
                    .await?
                    .filtered(|partner| Box::pin(async move { Ok(partner.get("active").await?.is_truthy()) }))
                    .await?;
                entry.cc_partners.extend(cc_partners.int_ids()?);
                // To and Cc emails (mainly for incoming email), and email_from
                // if not linked to hereabove author
                let incoming_email_to = record_msg.get("incoming_email_to").await?;
                let mut email_to_lst: Vec<String> =
                    odoo_tools::mail::email_split_and_format(&incoming_email_to.to_string());
                let email_from = record_msg.get("email_from").await?;
                if email_from.is_truthy() {
                    email_to_lst.push(email_from.to_string());
                }
                entry.email_to_lst.extend(email_to_lst);
                let incoming_email_cc = record_msg.get("incoming_email_cc").await?;
                let cc_text = if incoming_email_cc.is_truthy() {
                    incoming_email_cc.to_string()
                } else {
                    String::new()
                };
                entry.email_cc_lst.extend(odoo_tools::mail::email_split_and_format(&cc_text));
                let from_normalized = odoo_tools::mail::email_normalize(&email_from.to_string(), true);
                let author_email_normalized = record_msg.recs("author_id").await?.get("email_normalized").await?;
                if let Some(from_normalized) = from_normalized {
                    if from_normalized != author_email_normalized.to_string() {
                        entry.email_to_lst.push(email_from.to_string());
                    }
                }
            }
        }

        // make a record-based list of emails to give to '_partner_find_from_emails'
        let mut records_emails = Object::new();
        let mut all_emails: Vec<String> = Vec::new();
        for record in recs.iter() {
            let key = value_key_of_id(record.id()?)?;
            let entry = suggested.get(&key)?;
            let partners = recs.model("res.partner").browse(entry.partners.iter().copied().map(Id::Db).collect::<Vec<_>>());
            let cc_partners =
                recs.model("res.partner").browse(entry.cc_partners.iter().copied().map(Id::Db).collect::<Vec<_>>());
            // organize and deduplicate partners, exclude followers, keep ordering
            let followers =
                if is_mail_thread { record.recs("message_partner_ids").await? } else { recs.model("res.partner") };
            // sanitize email inputs, exclude followers and aliases, add some
            // banned emails, keep ordering, then link to partners
            let all_three = followers.concat_one(&partners)?.union_one(&cc_partners)?;
            let mut skip_emails_normalized: Vec<String> = Vec::new();
            for value in all_three.mapped("email_normalized").await?.into_iter().chain(all_three.mapped("email").await?) {
                if value.is_truthy() {
                    skip_emails_normalized.push(value.to_string());
                }
            }
            let email_lst: Vec<String> =
                entry.email_to_lst.iter().chain(entry.email_cc_lst.iter()).cloned().collect();
            let mut record_emails: Vec<String> = Vec::new();
            for email_input in &email_lst {
                for email in odoo_tools::mail::email_split_and_format(email_input) {
                    if !email.is_empty()
                        && !email.trim().is_empty()
                        && !skip_emails_normalized.contains(&email_key(&email))
                        && !record_emails.contains(&email)
                    {
                        record_emails.push(email);
                    }
                }
            }
            for email in &record_emails {
                if !all_emails.contains(email) {
                    all_emails.push(email.clone());
                }
            }
            for value in partners
                .mapped("email_normalized")
                .await?
                .into_iter()
                .chain(cc_partners.mapped("email_normalized").await?)
            {
                if value.is_truthy() {
                    let email = value.to_string();
                    if !all_emails.contains(&email) {
                        all_emails.push(email);
                    }
                }
            }
            records_emails.insert(key, Value::from_vec(record_emails));
        }
        // ban emails: never propose odoobot nor aliases
        let mut ban_emails: Vec<String> = vec![
            recs.env()
                .ref_("base.partner_root", true)
                .await?
                .ok_or_else(|| OdooError::internal("ref base.partner_root did not return a record"))?
                .get("email_normalized")
                .await?
                .to_string(),
        ];
        let alias_keys: Vec<Value> = all_emails
            .iter()
            .filter(|email| !email.is_empty() && !email.trim().is_empty())
            .map(|email| Value::from(email_key(email)))
            .collect();
        let aliases_value = ret_value(
            recs.model("mail.alias.domain")
                .sudo(true)
                .call("_find_aliases", &[Value::from_vec(alias_keys)], &Object::new())
                .await?,
            "mail.alias.domain._find_aliases",
        )?;
        if let Some(aliases) = aliases_value.as_slice() {
            ban_emails.extend(aliases.iter().filter_map(Value::as_str).map(str::to_string));
        }
        // thread_recs._partner_find_from_emails(records_emails, avoid_alias=False,
        //     ban_emails=ban_emails, no_create=no_create)
        let thread_recs = if is_mail_thread { recs.clone() } else { recs.env().model("mail.thread") };
        let records_partners_value = ret_value(
            thread_recs
                .call(
                    "_partner_find_from_emails",
                    &[Value::Object(records_emails)],
                    &vals! {
                        "avoid_alias": false,
                        "ban_emails": Value::from_vec(
                            ban_emails.iter().cloned().map(Value::from).collect::<Vec<_>>(),
                        ),
                        "no_create": no_create,
                    },
                )
                .await?,
            "mail.thread._partner_find_from_emails",
        )?;
        let records_partners = records_partners_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("mail.thread._partner_find_from_emails did not return an object"))?;

        // final filtering, and fetch model-related additional information for create values
        let emails_normalized_info = if is_mail_thread {
            ret_value(
                recs.call("_get_customer_information", &[], &Object::new()).await?,
                "mail.thread._get_customer_information",
            )?
            .as_object()
            .cloned()
            .unwrap_or_default()
        } else {
            Object::new()
        };
        let mut suggested_recipients = Object::new();
        for record in recs.iter() {
            let key = value_key_of_id(record.id()?)?;
            let entry = suggested.get(&key)?;
            let followers =
                if is_mail_thread { record.recs("message_partner_ids").await? } else { recs.model("res.partner") };
            let suggested_entry = decode_suggested(suggested_record.get(&key))?;
            let found_entry = records_partners.get(&key).cloned().unwrap_or(Value::Array(Vec::new()));
            let found_ids: Vec<i64> = found_entry
                .as_slice()
                .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            // organize and deduplicate partners, exclude followers, keep ordering
            let mut candidate_ids: Vec<i64> = Vec::new();
            candidate_ids.extend(&entry.partners);
            candidate_ids.extend(&entry.cc_partners);
            candidate_ids.extend(&found_ids);
            let mut partner_ids: Vec<i64> = Vec::new();
            for pid in unique(candidate_ids) {
                let partner = recs.model("res.partner").browse(vec![Id::Db(pid)]);
                let in_followers = followers.ids().contains(&Id::Db(pid));
                let is_suggested_customer = suggested_entry.partners.contains(&pid);
                let partner_share = partner.get("partner_share").await?.is_truthy();
                // skip followers, unless being a customer suggested by record
                // (mostly defaults)
                let partner_email_normalized = partner.get("email_normalized").await?.to_string();
                let keep = (!in_followers || (is_suggested_customer && partner_share))
                    && !ban_emails.contains(&partner_email_normalized)
                    && !partner.get("is_public").await?.is_truthy();
                if keep {
                    partner_ids.push(pid);
                }
            }
            let partners =
                recs.model("res.partner").browse(partner_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());

            // Add partner to cc_partners_filter if it was always sent in "cc"
            // and not in "to"
            let mut cc_partners_filter: Vec<i64> = entry.cc_partners.clone();
            let mut partner_by_email: Vec<(String, i64)> = Vec::new();
            for partner in partners.iter() {
                let email = partner.get("email").await?;
                if email.is_truthy() {
                    partner_by_email
                        .push((email_key(&email.to_string()), partner.id()?.as_i64().unwrap_or(0)));
                }
            }
            // {email_key(e) for e in suggested[email_cc_lst]} - {email_key(e) for
            //  e in suggested[partners].mapped('email') if e} - {email_key(e) for
            //  e in suggested[email_to_lst]} — the iteration order of the Python
            // set difference is not significant: every candidate key is probed
            let partners_email_keys: Vec<String> = partners
                .mapped("email")
                .await?
                .iter()
                .filter(|email| email.is_truthy())
                .map(|email| email_key(&email.to_string()))
                .collect();
            let mut cc_keys: Vec<String> =
                entry.email_cc_lst.iter().map(|email| email_key(email)).collect();
            let to_keys: Vec<String> = entry.email_to_lst.iter().map(|email| email_key(email)).collect();
            cc_keys.sort();
            cc_keys.dedup();
            for key in &cc_keys {
                if to_keys.contains(key) || partners_email_keys.contains(key) {
                    continue;
                }
                if let Some(pid) =
                    odoo_tools::mail::email_normalize(key, false).and_then(|normalized| {
                        partner_by_email.iter().find(|(email_key, _)| email_key == &normalized).map(|(_, pid)| *pid)
                    })
                {
                    if !cc_partners_filter.contains(&pid) {
                        cc_partners_filter.push(pid);
                    }
                }
            }

            let mut existing_mails: Vec<String> = Vec::new();
            for rec in followers.concat_one(&partners)?.iter() {
                let email_normalized = rec.get("email_normalized").await?;
                if email_normalized.is_truthy() {
                    existing_mails.push(email_key(&email_normalized.to_string()));
                }
                let email = rec.get("email").await?;
                let email_text =
                    if email.is_truthy() { email.to_string() } else { String::new() };
                for email in odoo_tools::mail::email_split_and_format(&email_text) {
                    existing_mails.push(email_key(&email));
                }
            }
            let mut recipients: Vec<Value> = Vec::new();
            for partner in partners.iter() {
                let name = partner.get("name").await?;
                let partner_id = partner.id()?.as_i64().unwrap_or(0);
                let mut recipient = Object::new();
                if !name.is_truthy() {
                    recipient.insert("display_name".to_string(), partner.get("display_name").await?);
                }
                recipient.insert("email".to_string(), partner.get("email_normalized").await?);
                recipient.insert("name".to_string(), name);
                recipient.insert("partner_id".to_string(), Value::Int(partner_id));
                recipient.insert("create_values".to_string(), v!({}));
                recipient.insert(
                    "recipient_type".to_string(),
                    if cc_partners_filter.contains(&partner_id) { v!("cc") } else { v!("to") },
                );
                recipients.push(Value::Object(recipient));
            }
            for (lst_field, recipient_type) in [("email_to_lst", "to"), ("email_cc_lst", "cc")] {
                let mut email_lst: Vec<String> = Vec::new();
                for email_input in &entry_fields(entry, lst_field) {
                    for email in odoo_tools::mail::email_split_and_format(email_input) {
                        if !email.trim().is_empty()
                            && !ban_emails.contains(&email_key(&email))
                            && !existing_mails.contains(&email_key(&email))
                            && !email_lst.contains(&email)
                        {
                            email_lst.push(email);
                        }
                    }
                }
                for email_input in &email_lst {
                    let (name, email_normalized) = odoo_tools::mail::parse_contact_from_email(Some(email_input));
                    existing_mails.push(email_key(email_input));
                    // emails_normalized_info.get(email_normalized, {}).pop('name',
                    // False) or name — the pop removes the key from the dict the
                    // create_values carry below
                    let mut create_values = emails_normalized_info
                        .get(&email_normalized)
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    // `dict.pop('name', False)` keeps the key order (shift_remove)
                    let info_name = create_values.shift_remove("name").unwrap_or(Value::Bool(false));
                    let mut recipient = Object::new();
                    recipient.insert("email".to_string(), Value::from(email_normalized.clone()));
                    recipient.insert(
                        "name".to_string(),
                        if info_name.is_truthy() { info_name } else { Value::from(name) },
                    );
                    recipient.insert("partner_id".to_string(), Value::Bool(false));
                    recipient.insert("create_values".to_string(), Value::Object(create_values));
                    recipient.insert("recipient_type".to_string(), Value::from(recipient_type));
                    recipients.push(Value::Object(recipient));
                }
            }
            suggested_recipients.insert(key, Value::from_vec(recipients));
        }
        Ok(Ret::Value(Value::Object(suggested_recipients)))
    }
}

method! {
    /// `_sort_suggested_messages(self, messages)` (models.py:555): sort
    /// messages for suggestion. Keep only discussions: incoming email or user
    /// comments, with subtype being 'comment' to exclude notes, logs,
    /// trackings, ... then take the most recent one. If no matching message is
    /// found, no suggested message is given, as other messages should not
    /// trigger a 'reply-all' behavior.
    ///
    /// Dedicated method to ease override and csutom behavior for filtering and
    /// sorting messages in '_message_get_suggested_recipients'. The `messages`
    /// recordset travels as its ids (contract §14).
    pub async fn _sort_suggested_messages(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_ids: Vec<i64> = p.opt("messages")?.unwrap_or_default();
        p.done()?;
        let messages = recs.model("mail.message").browse(message_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
        // subtype_ids = self._creation_subtype().ids if hasattr(self, '_creation_subtype') else []
        let mut subtype_ids: Vec<i64> = Vec::new();
        if recs.class().method_chain("_creation_subtype").is_some() {
            subtype_ids = match recs.call("_creation_subtype", &[], &Object::new()).await? {
                Ret::Records(subtype) => subtype.int_ids()?,
                _ => return Err(OdooError::internal("_creation_subtype did not return records")),
            };
        }
        // subtype_ids.append(self.env['ir.model.data']._xmlid_to_res_id('mail.mt_comment'))
        subtype_ids.push(
            ret_value(
                recs.model("ir.model.data")
                    .call("_xmlid_to_res_id", &[v!("mail.mt_comment")], &Object::new())
                    .await?,
                "ir.model.data._xmlid_to_res_id",
            )?
            .as_i64()
            .ok_or_else(|| OdooError::internal("_xmlid_to_res_id did not return an id"))?,
        );
        let subtype_ids = subtype_ids;
        let messages = messages
            .filtered(|msg| {
                let subtype_ids = subtype_ids.clone();
                Box::pin(async move {
                    let message_type = msg.get("message_type").await?.to_string();
                    let subtype_id = msg.recs("subtype_id").await?.id()?.as_i64().unwrap_or(0);
                    Ok((message_type == "email" || message_type == "comment")
                        && subtype_ids.contains(&subtype_id))
                })
            })
            .await?;
        // .sorted(lambda msg: (msg.date, msg.id), reverse=True)
        let messages = messages
            .sorted_by(
                |msg| {
                    Box::pin(async move {
                        Ok(Value::Tuple(vec![
                            msg.get("date").await?,
                            Value::Int(msg.id()?.as_i64().unwrap_or(0)),
                        ]))
                    })
                },
                true,
            )
            .await?;
        Ok(Ret::Records(messages))
    }
}

method! {
    /// `_message_get_suggested_recipients(self, reply_discussion=False,
    /// reply_message=None, no_create=True, primary_email=False,
    /// additional_partners=None)` (models.py:573).
    pub async fn _message_get_suggested_recipients(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reply_discussion: bool = p.get("reply_discussion", false)?;
        let reply_message_ids: Vec<i64> = p.opt("reply_message")?.unwrap_or_default();
        let no_create: bool = p.get("no_create", true)?;
        let primary_email: Value = p.get("primary_email", Value::Bool(false))?;
        let additional_partner_ids: Vec<i64> = p.opt("additional_partners")?.unwrap_or_default();
        p.done()?;
        recs.ensure_one()?;
        let batch_value = ret_value(
            recs.call(
                "_message_get_suggested_recipients_batch",
                &[],
                &vals! {
                    "reply_discussion": reply_discussion,
                    "reply_message": Value::from_vec(reply_message_ids),
                    "no_create": no_create,
                    "primary_email": primary_email,
                    "additional_partners": Value::from_vec(additional_partner_ids),
                },
            )
            .await?,
            "Base._message_get_suggested_recipients_batch",
        )?;
        let batch = batch_value.as_object().ok_or_else(|| {
            OdooError::internal("Base._message_get_suggested_recipients_batch did not return an object")
        })?;
        let key = value_key_of_id(recs.id()?)?;
        let recipients = batch.get(&key).cloned().ok_or_else(|| {
            OdooError::internal("_message_get_suggested_recipients_batch: no entry for the record")
        })?;
        Ok(Ret::Value(recipients))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_email_key_normalizes_or_trims() {
        // `email_normalize(email, strict=False) or email.strip()`
        assert_eq!(email_key("John Doe <John@Example.Com>"), "john@example.com");
        assert_eq!(email_key("  not-an-email  "), "not-an-email");
        assert_eq!(email_key("   "), "");
    }

    #[test]
    fn test_unique_keeps_the_first_seen_order() {
        assert_eq!(unique(vec![3, 1, 3, 2, 1]), vec![3, 1, 2]);
        assert!(unique(Vec::new()).is_empty());
    }

    #[test]
    fn test_suggested_value_round_trip() {
        let suggested = Suggested {
            email_to_lst: vec!["a@example.com".to_string()],
            email_cc_lst: vec![],
            partners: vec![4, 2],
            cc_partners: vec![9],
        };
        let value = suggested_to_value(&suggested);
        let decoded = suggested_of_value(&value, "test").unwrap();
        assert_eq!(decoded.email_to_lst, vec!["a@example.com".to_string()]);
        assert!(decoded.email_cc_lst.is_empty());
        assert_eq!(decoded.partners, vec![4, 2]);
        assert_eq!(decoded.cc_partners, vec![9]);
        // not a dict
        assert!(suggested_of_value(&v!([]), "test").is_err());
    }

    #[test]
    fn test_suggested_book_keys_entries_by_record() {
        let mut book = SuggestedBook::new();
        book.insert("1".to_string(), Suggested { partners: vec![4], ..Suggested::default() });
        book.insert("2".to_string(), Suggested { partners: vec![5], ..Suggested::default() });
        assert_eq!(book.get("2").unwrap().partners, vec![5]);
        assert_eq!(book.key_of("1").unwrap().partners, vec![4]);
        book.key_of("1").unwrap().partners.push(6);
        assert_eq!(book.get("1").unwrap().partners, vec![4, 6]);
        assert!(book.get("3").is_err());
    }
}
