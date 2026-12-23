//! The recipients management tools of `mail.thread` (`mail_thread.py:2081-2278`):
//! `_partner_find_from_emails` and its shortcut, the gateway user lookup and
//! the `_mail_find_partner_from_emails` utility.
//!
//! The `records_emails` dict Python keys by recordset crosses the `Value`
//! boundary as an object keyed by record id (`"False"` standing for the
//! `None` key of the tool usage on an empty recordset), with the list of
//! emails as value; the returned `{res_id: partners}` dict crosses back the
//! same way with lists of partner ids. The `filter_found` callable Python
//! passes around crosses as a *field path* (`"user_ids"`, the only in-tree
//! use): found partners are kept when that field is truthy.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, db_ids_of_value, extends_mail_thread, falsy_id_key, has_method, rec_ids_value, ret_value};

method! {
    /// `_partner_find_from_emails_single(self, emails, avoid_alias=True,
    /// ban_emails=None, filter_found=None, additional_values=None,
    /// no_create=False)` (mail_thread.py:2085): shortcut version of
    /// '_partner_find_from_emails', two usages.
    ///
    /// Either 'record._partner_find_from_emails_single([..])' on a singleton
    /// recordset to skip dictionaries manipulation. Either
    /// 'MailThread._partner_find_from_emails_single([..])' to use as a generic
    /// tool method, without any record-based context values propagation.
    pub async fn _partner_find_from_emails_single(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let emails: Value = p.get("emails", Value::Null)?;
        let avoid_alias: bool = p.get("avoid_alias", true)?;
        let ban_emails: Value = p.get("ban_emails", Value::Null)?;
        let filter_found: Value = p.get("filter_found", Value::Null)?;
        let additional_values: Value = p.get("additional_values", Value::Null)?;
        let no_create: bool = p.get("no_create", false)?;
        p.done()?;
        if !recs.is_empty() {
            // void recordset allowed as tool mixin method
            recs.ensure_one()?;
        }
        // `{self: emails}` — the self key crosses as its id, or `False` for
        // the empty recordset of the tool usage (Python keys it by `None`)
        let self_key = if recs.is_empty() {
            falsy_id_key()
        } else {
            db_id(&recs.id()?)?.to_string()
        };
        let mut records_emails = Object::new();
        records_emails.insert(self_key.clone(), emails.clone());
        let found = ret_value(
            recs
                .call(
                    "_partner_find_from_emails",
                    &[Value::Object(records_emails)],
                    &vals! {
                        "avoid_alias": avoid_alias,
                        "ban_emails": ban_emails,
                        "filter_found": filter_found,
                        "additional_values": additional_values,
                        "no_create": no_create,
                    },
                )
                .await?,
            "_partner_find_from_emails",
        )?;
        // `... [self.id]` — the partners found for this record
        let partners_ids = Object::from_value(&found)?
            .get(&self_key)
            .cloned()
            .unwrap_or(Value::Bool(false));
        let partners = recs.env().model("res.partner").browse(
            db_ids_of_value(&partners_ids).into_iter().map(Id::Db).collect::<Vec<_>>(),
        );
        Ok(Ret::Records(partners))
    }
}

method! {
    /// `_partner_find_from_emails(self, records_emails, avoid_alias=True,
    /// ban_emails=None, filter_found=None, additional_values=None,
    /// no_create=False)` (mail_thread.py:2099): find or create partners based
    /// on emails. Result is contextualized based on records, calling
    /// 'Model._get_customer_information()' to populate new partners data. It
    /// relies on 'ResPartner._find_or_create_from_emails()' for name / email
    /// parsing and record creation.
    ///
    /// :param dict records_emails: for each record in self, list of emails
    ///   linked to this record e.g. {<crm.lead, 4>:
    ///   ['"Customer" <customer@test.example.com>']}; crosses the `Value`
    ///   boundary as an object keyed by record id;
    /// :return: for each record ID, the res.partner recordset containing found
    ///   (or created) partners based on given emails, as an object keyed by
    ///   record id with lists of partner ids.
    pub async fn _partner_find_from_emails(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let records_emails_value: Value = p.get("records_emails", Value::Null)?;
        let avoid_alias: bool = p.get("avoid_alias", true)?;
        let ban_emails_value: Value = p.get("ban_emails", Value::Null)?;
        let filter_found: Value = p.get("filter_found", Value::Null)?;
        let additional_values: Value = p.get("additional_values", Value::Null)?;
        let no_create: bool = p.get("no_create", false)?;
        p.done()?;
        let records_emails = Object::from_value(&records_emails_value)?;
        if !recs.is_empty() && recs.len() != records_emails.len() {
            return Err(OdooError::internal(
                "Invoke with either self maching records_emails, either on a void recordset.",
            ));
        }
        // when invoked through MailThread, ids may come from records_emails (not recommended tool usage)
        // `res_ids = self.ids or [record.id for record in records_emails]`
        let res_id_keys: Vec<String> = if !recs.is_empty() {
            let mut keys = Vec::with_capacity(recs.len());
            for id in recs.ids() {
                keys.push(db_id(id)?.to_string());
            }
            keys
        } else {
            records_emails.keys().cloned().collect()
        };
        let mut found_results: Vec<(String, Vec<i64>)> =
            res_id_keys.iter().map(|key| (key.clone(), Vec::new())).collect();

        // email_key is email_normalized, unless email is wrong and cannot be normalized
        // in which case the raw input is used instead, to distinguish various wrong
        // inputs
        let mut emails_all: Vec<String> = Vec::new();
        let mut emails_key_all: Vec<String> = Vec::new();
        let mut emails_key_company_id: std::collections::HashMap<String, i64> =
            std::collections::HashMap::new();
        let mut emails_key_res_ids: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();

        // fetch company information (as sudo, as we should not crash for that)
        // `_mail_get_companies` returns `{record.id: company recordset}` — the
        // recordsets cross as ids
        let records_company = ret_value(
            recs.sudo(true).call("_mail_get_companies", &[], &Object::new()).await?,
            "_mail_get_companies",
        )?;
        let records_company = Object::from_value(&records_company)?;
        // fetch model-related additional information
        let emails_normalized_info_value = ret_value(
            recs.call("_get_customer_information", &[], &Object::new()).await?,
            "_get_customer_information",
        )?;
        let mut emails_normalized_info = Object::from_value(&emails_normalized_info_value)?;
        for (email_key, update) in match &additional_values {
            Value::Object(values) => values.clone(),
            _ => Object::new(),
        } {
            let entry = emails_normalized_info
                .entry(email_key)
                .or_insert_with(|| Value::Object(Object::new()));
            let update = Object::from_value(&update)?;
            for (key, value) in update {
                entry.insert(key, value);
            }
        }

        // classify email / company and email / record IDs
        for (record_key, mails_value) in &records_emails {
            let mails = match mails_value.as_slice() {
                Some(items) => items.iter().map(Value::to_string).collect::<Vec<_>>(),
                None => Vec::new(),
            };
            let record_company_id = record_key
                .parse::<i64>()
                .ok()
                .and_then(|id| records_company.get(&id.to_string()))
                .and_then(Value::as_i64);
            for mail in mails {
                let mail_normalized = odoo_tools::mail::email_normalize(&mail, false);
                let email_key = mail_normalized.clone().unwrap_or_else(|| mail.clone());
                emails_key_res_ids.entry(email_key.clone()).or_default().push(record_key.clone());
                if let Some(company_id) = record_company_id {
                    if !email_key.is_empty() {
                        // False is not interesting anyway
                        emails_key_company_id.insert(email_key.clone(), company_id);
                    }
                }
                emails_all.push(mail);
                emails_key_all.push(email_key);
            }
        }
        if emails_all.is_empty() {
            // early skip, no need to do searches / ...
            return Ok(Ret::Value(found_results_to_value(&found_results)));
        }

        // fetch information used to find existing partners, beware portal/public who
        // cannot read followers — `followers` is read by the `sort_key` closure
        // of the `_find_or_create_from_emails` call, behind the seam below
        let _followers = if recs.contains_field("message_partner_ids") {
            recs.sudo(true).recs("message_partner_ids").await?
        } else {
            recs.env().model("res.partner")
        };
        let mut ban_emails: Vec<String> = match &ban_emails_value {
            Value::Array(_) | Value::Tuple(_) => ban_emails_value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(Value::to_string)
                .collect(),
            email if email.is_truthy() => vec![email.to_string()],
            _ => Vec::new(),
        };
        if avoid_alias {
            let alias_emails = ret_value(
                recs
                    .env()
                    .model("mail.alias.domain")
                    .sudo(true)
                    .call("_find_aliases", &[Value::from_vec(emails_key_all.clone())], &Object::new())
                    .await?,
                "mail.alias.domain._find_aliases",
            )?;
            ban_emails.extend(
                alias_emails
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .map(Value::to_string),
            );
        }

        let _emails_set: std::collections::HashSet<String> =
            emails_all.iter().cloned().collect();

        // inspired notably from odoo/odoo@80a0b45df806ffecfb068b5ef05ae1931d655810; final
        // ordering is search order defined in '_find_or_create_from_emails', which is id ASC.
        // The Python `sort_key(p)` ranks partners by (being the env user, being a
        // follower, being internal, having users, matching the record company, exact
        // email match, being company-agnostic); the call below cannot pass the
        // callable through a dynamic `recs.call`, see the seam.
        let additional_values_per_email = {
            let mut values = Object::new();
            for mail_key in &emails_key_all {
                let mut entry = Object::new();
                entry.insert(
                    "company_id".to_string(),
                    match emails_key_company_id.get(mail_key) {
                        Some(company_id) => Value::Int(*company_id),
                        None => Value::Bool(false),
                    },
                );
                if let Some(Value::Object(extra)) = emails_normalized_info.get(mail_key) {
                    for (key, value) in extra {
                        entry.insert(key.clone(), value.clone());
                    }
                }
                values.insert(mail_key.clone(), Value::Object(entry));
            }
            values
        };
        let partners: Vec<Vec<i64>> = find_or_create_from_emails_seam(
            &emails_all,
            &additional_values_per_email,
            &ban_emails,
            &filter_found,
            no_create,
        )
        .await;

        for (mail, partner_ids) in emails_all.iter().zip(partners) {
            let mail_key = odoo_tools::mail::email_normalize(mail, false).unwrap_or_else(|| mail.clone());
            for res_id in emails_key_res_ids.get(&mail_key).cloned().unwrap_or_default() {
                // use an "OR" to avoid duplicates in returned recordset
                let entry = found_results_entry(&mut found_results, &res_id);
                for partner_id in partner_ids.iter() {
                    if !entry.contains(partner_id) {
                        entry.push(*partner_id);
                    }
                }
            }
        }
        Ok(Ret::Value(found_results_to_value(&found_results)))
    }
}

/// The entry of the `{res_id: partners}` result dict for a record key (an
/// insertion-ordered `Vec` of pairs stands for the Python dict).
fn found_results_entry<'a>(found_results: &'a mut Vec<(String, Vec<i64>)>, key: &str) -> &'a mut Vec<i64> {
    if let Some(position) = found_results.iter().position(|(existing, _)| existing == key) {
        &mut found_results[position].1
    } else {
        found_results.push((key.to_string(), Vec::new()));
        let last = found_results.len() - 1;
        &mut found_results[last].1
    }
}

/// The `{res_id: partners}` dict of `_partner_find_from_emails` as the `Value`
/// the registered method returns (ids as keys, lists of partner ids as
/// values).
fn found_results_to_value(found_results: &[(String, Vec<i64>)]) -> Value {
    let mut values = Object::new();
    for (key, ids) in found_results {
        values.insert(key.clone(), Value::from_vec(ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()));
    }
    Value::Object(values)
}

/// The `res.partner._find_or_create_from_emails` call of
/// `_partner_find_from_emails` (mail_thread.py:2183): the Python passes the
/// `sort_key` / `filter_found` *callables* — `sort_key` always, `filter_found`
/// when given — which cannot cross a dynamic `recs.call`. The res.partner port
/// needs a `Value`-representable sort/filter convention before this seam can
/// be filled (see the status file).
///
/// - `emails_all`: the input emails, in order;
/// - `additional_values_per_email`: the per-email creation values
///   (company + customer information);
/// - `ban_emails`: the merged ban list;
/// - `filter_found`: the field-path convention of this unit (`Value::Null`
///   when unset);
/// - `no_create`: skip the create part;
///
/// returns the per-email partners, as lists of `res.partner` ids following the
/// input order.
async fn find_or_create_from_emails_seam(
    _emails_all: &[String],
    _additional_values_per_email: &Object,
    _ban_emails: &[String],
    _filter_found: &Value,
    _no_create: bool,
) -> Vec<Vec<i64>> {
    todo!(
        "TODO(port): mail_thread.py:2183 calls res.partner._find_or_create_from_emails with the \
         sort_key / filter_found callables, which cannot cross a dynamic recs.call (needs a \
         Value-representable sort/filter convention in the res.partner port)"
    )
}

method! {
    /// `_mail_find_user_for_gateway(self, email_value, alias=None)`
    /// (mail_thread.py:2205): utility method to find user from email address
    /// that can create documents in the target model. Purpose is to link
    /// document creation to users whenever possible, for example when creating
    /// document through mailgateway.
    ///
    /// Look in parent document followers if a user match. Order is made by
    /// right company order. The optional ``alias`` crosses the `Value`
    /// boundary as its ids.
    ///
    /// :return: user matching email or void recordset if none found
    pub async fn _mail_find_user_for_gateway(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_value: String = p.get("email_value", String::new())?;
        let alias_value: Value = p.get("alias", Value::Null)?;
        p.done()?;
        // find normalized emails and exclude aliases (to avoid subscribing alias emails to records)
        let Some(_normalized_email) = odoo_tools::mail::email_normalize(&email_value, true) else {
            return Ok(Ret::Records(recs.env().model("res.users")));
        };

        let mut record_su = recs.env().model("mail.thread").sudo(true);
        let alias = recs.env().model("mail.alias").browse(
            db_ids_of_value(&alias_value).into_iter().map(Id::Db).collect::<Vec<_>>(),
        );
        if !alias.is_empty()
            && !alias.recs("alias_parent_model_id").await?.is_empty()
            && alias.get("alias_parent_thread_id").await?.as_i64().is_some()
        {
            record_su = recs
                .env()
                .model(&alias.sudo(true).recs("alias_parent_model_id").await?.get("model").await?.to_string())
                .browse(Id::Db(alias.get("alias_parent_thread_id").await?.as_i64().unwrap()))
                .sudo(true);
            record_su = if has_method(&record_su, "_partner_find_from_emails_single") {
                record_su
            } else {
                recs.env().model("mail.thread").sudo(true)
            };
        }

        // `filter_found=lambda p: p.user_ids` — the callable crosses as the
        // field-path convention of this unit
        let partner = match record_su
            .call(
                "_partner_find_from_emails_single",
                &[v!([v!(email_value.as_str())])],
                &vals! {"filter_found": "user_ids", "no_create": v!(true)},
            )
            .await?
        {
            Ret::Records(partner) => partner,
            _ => return Err(OdooError::internal("_partner_find_from_emails_single did not return records")),
        };
        Ok(Ret::Records(partner.recs("main_user_id").await?))
    }
}

method! {
    /// `_mail_find_partner_from_emails(self, emails, records=None,
    /// force_create=False, extra_domain=False)` (mail_thread.py:2233):
    /// utility method to find partners from email addresses. See
    /// '_partner_find_from_emails' for more details. Main change is return
    /// type, which follows given input.
    ///
    /// :return: a list of partner records ordered as given emails. If no
    ///   partner has been found and/or created for a given emails its matching
    ///   partner is an empty record. The list of recordsets crosses the
    ///   `Value` boundary as a list of id lists.
    pub async fn _mail_find_partner_from_emails(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let emails: Value = p.get("emails", Value::Null)?;
        let records_value: Value = p.get("records", Value::Null)?;
        let force_create: bool = p.get("force_create", false)?;
        let _extra_domain: Value = p.get("extra_domain", Value::Bool(false))?;
        p.done()?;
        let email_list: Vec<String> = emails
            .as_slice()
            .unwrap_or_default()
            .iter()
            .map(Value::to_string)
            .collect();
        let records = recs.env().model("mail.thread").browse(
            db_ids_of_value(&records_value).into_iter().map(Id::Db).collect::<Vec<_>>(),
        );
        let all_partners = if !records.is_empty() && extends_mail_thread(&records) {
            // `dict.fromkeys(records, emails)` — keyed by record id
            let mut records_emails = Object::new();
            for id in records.ids() {
                records_emails.insert(db_id(id)?.to_string(), emails.clone());
            }
            let results = ret_value(
                records.call(
                    "_partner_find_from_emails",
                    &[Value::Object(records_emails)],
                    &vals! {"avoid_alias": v!(true), "no_create": !force_create},
                )
                .await?,
                "_partner_find_from_emails",
            )?;
            let mut partner_ids: Vec<i64> = Vec::new();
            for partners in Object::from_value(&results)?.values() {
                for partner_id in db_ids_of_value(partners) {
                    if partner_id != 0 && !partner_ids.contains(&partner_id) {
                        partner_ids.push(partner_id);
                    }
                }
            }
            recs.env().model("res.partner").browse(
                partner_ids.into_iter().map(Id::Db).collect::<Vec<_>>(),
            )
        } else {
            match recs
                .env()
                .model("mail.thread")
                .call(
                    "_partner_find_from_emails_single",
                    &[emails.clone()],
                    &vals! {"avoid_alias": v!(true), "no_create": !force_create},
                )
                .await?
            {
                Ret::Records(partners) => partners,
                _ => return Err(OdooError::internal("_partner_find_from_emails_single did not return records")),
            }
        };
        let mut results: Vec<Value> = Vec::new();
        for email_input in &email_list {
            let email_key = odoo_tools::mail::email_normalize(email_input, true)
                .unwrap_or_else(|| email_input.clone());
            if email_key.is_empty() {
                results.push(rec_ids_value(&recs.env().model("res.partner"))?);
                continue;
            }
            let mut found: Option<Value> = None;
            for partner in all_partners.iter() {
                let email_normalized = partner.get("email_normalized").await?.to_string();
                let email = partner.get("email").await?.to_string();
                if email_normalized == email_key || email == email_key {
                    found = Some(rec_ids_value(&partner)?);
                    break;
                }
            }
            results.push(match found {
                Some(value) => value,
                None => rec_ids_value(&recs.env().model("res.partner"))?,
            });
        }
        Ok(Ret::Value(Value::from_vec(results)))
    }
}

method! {
    /// `_get_customer_information(self)` (mail_thread.py:2267): get customer
    /// information that can be extracted from the records by normalized email.
    ///
    /// The goal of this method is to offer an extension point to subclasses
    /// for retrieving initial values from a record to populate related
    /// customers record (res_partner).
    ///
    /// :return: normalized email -> dict of initial res_partner values
    pub async fn _get_customer_information(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}
