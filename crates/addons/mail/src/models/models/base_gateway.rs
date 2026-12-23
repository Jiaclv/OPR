//! Port of the notification/alias side of
//! `odoo/addons/mail/models/models.py` (unit mail-mdl-models):
//! `_notify_get_reply_to`, `_notify_get_reply_to_batch`,
//! `_notify_get_reply_to_formatted_email`, `_alias_get_error`,
//! `_mail_get_message_subtypes`, `_store_model_name_fields` and
//! `_notify_by_email_get_headers`. They are registered on `Base` by the
//! sibling module `base`.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;

use super::base::value_key_of_id;
use super::ret_value;

/// The `Object` key of any element of the `_res_ids` list (a record id or the
/// falsy `False` of the `res_ids or [False]` idiom).
fn res_id_key(value: &Value) -> String {
    match value {
        Value::Int(id) => id.to_string(),
        _ => "False".to_string(),
    }
}

/// The `f"{self._name}-{self.id}"` label of one record (the Python f-string:
/// `5` for a database id, the NewId repr for an unsaved record).
fn model_id_label(recs: &Records) -> OdooResult<String> {
    let id = recs.id()?;
    let id = match &id {
        Id::Db(id) => id.to_string(),
        Id::New(new_id) => format!("{new_id}"),
    };
    Ok(format!("{}-{}", recs.model_name(), id))
}

method! {
    /// `_notify_get_reply_to(self, default=None, author_id=False)`
    /// (models.py:585): return the preferred reply-to email address when
    /// replying to a thread on documents. This method is a generic
    /// implementation available for all models as we could send an email
    /// through mail templates on models not inheriting from mail.thread.
    ///
    /// Reply-to is formatted like '"Author Name" <reply.to@domain>".
    /// Heuristic it the following:
    ///
    /// * search for specific aliases as they always have priority; it is
    ///   limited to aliases linked to documents (like project alias for task
    ///   for example);
    /// * use catchall address;
    /// * use default;
    ///
    /// This method can be used as a generic tools if self is a void recordset.
    ///
    /// :param default: default email if no alias or catchall is found;
    /// :param author_id: author to use in name part of formatted email;
    ///
    /// :return: dictionary. Keys are record IDs and value is formatted like an
    ///   email "Company_name Document_name <reply_to@email>"
    pub async fn _notify_get_reply_to(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Value = p.opt("default")?.unwrap_or(Value::Null);
        let author_id: Value = p.get("author_id", Value::Bool(false))?;
        p.done()?;
        // {res_id: default for res_id in (self.ids or [False])}
        let mut res_ids: Vec<Value> =
            recs.ids().iter().filter_map(|id| id.as_i64()).map(|id| Value::Int(id)).collect();
        if res_ids.is_empty() {
            res_ids = vec![Value::Bool(false)];
        }
        let mut defaults = Object::new();
        let mut author_ids = Object::new();
        for res_id in &res_ids {
            let key = res_id_key(res_id);
            defaults.insert(key.clone(), default.clone());
            author_ids.insert(key, author_id.clone());
        }
        let mut kwargs_batch = Object::new();
        kwargs_batch.insert("defaults".to_string(), Value::Object(defaults));
        kwargs_batch.insert("author_ids".to_string(), Value::Object(author_ids));
        recs.call("_notify_get_reply_to_batch", &[], &kwargs_batch).await
    }
}

method! {
    /// `_notify_get_reply_to_batch(self, defaults=None, author_ids=None)`
    /// (models.py:612): batch-enabled version of '_notify_get_reply_to' where
    /// default and author_id may be different / record. This one exist mainly
    /// for batch intensive computation like composer in mass mode, where email
    /// configuration is different / record due to dynamic rendering.
    ///
    /// :param dict defaults: default / record ID (an object keyed by record
    ///   id, `False` for the void-recordset key);
    /// :param dict author_ids: author ID / record ID (same shape).
    pub async fn _notify_get_reply_to_batch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let defaults: Option<Object> = p.opt("defaults")?;
        let author_ids: Option<Object> = p.opt("author_ids")?;
        p.done()?;

        // model = _records._name if _records and _records._name != 'mail.thread' else False
        let model = if !recs.is_empty() && recs.model_name() != "mail.thread" {
            Some(recs.model_name().to_string())
        } else {
            None
        };
        // res_ids = _records.ids if _records and model else []
        let res_ids: Vec<Value> = if !recs.is_empty() && model.is_some() {
            recs.ids().iter().filter_map(|id| id.as_i64()).map(Value::Int).collect()
        } else {
            Vec::new()
        };
        // _res_ids = res_ids or [False]  # always have a default value located in False
        let res_ids_keyed: Vec<Value> =
            if res_ids.is_empty() { vec![Value::Bool(false)] } else { res_ids.clone() };
        let _res_ids: Vec<String> = res_ids_keyed.iter().map(res_id_key).collect();
        let records_sudo = recs.sudo(true);
        // if defaults is None: defaults = dict.fromkeys(_res_ids, False)
        let mut defaults = defaults.unwrap_or_else(|| {
            _res_ids.iter().map(|key| (key.clone(), Value::Bool(false))).collect::<Object>()
        });
        let author_ids = author_ids.unwrap_or_else(|| {
            _res_ids.iter().map(|key| (key.clone(), Value::Bool(false))).collect::<Object>()
        });

        // sanity check
        for (name, given) in [("defaults", &defaults), ("author_ids", &author_ids)] {
            let mut keys: Vec<&String> = given.keys().collect();
            keys.sort();
            keys.dedup();
            let mut expected = _res_ids.clone();
            expected.sort();
            expected.dedup();
            if keys.iter().map(|key| key.as_str()).collect::<Vec<_>>()
                != expected.iter().map(String::as_str).collect::<Vec<_>>()
            {
                return Err(OdooError::internal(format!(
                    "Invalid {name}, keys {:?} does not match recordset IDs {:?}",
                    given.keys().collect::<Vec<_>>(),
                    _res_ids
                )));
            }
        }

        // group ids per company: the Python dict is keyed by the company
        // recordset; the port keys by the joined company ids ("4" or "4,7")
        let mut company_to_res_ids: Vec<(String, Vec<String>)> = Vec::new();
        let mut record_ids_to_company: Vec<(String, Vec<i64>)> = Vec::new();
        if !res_ids.is_empty() {
            // record_ids_to_company = _records_sudo._mail_get_companies(default=self.env.company)
            let companies_value = ret_value(
                records_sudo
                    .call(
                        "_mail_get_companies",
                        &[Value::from_vec(recs.env().company().await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>())],
                        &Object::new(),
                    )
                    .await?,
                "Base._mail_get_companies",
            )?;
            let companies = companies_value
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("Base._mail_get_companies did not return an object"))?;
            for (res_id, company_ids_value) in &companies {
                let company_ids: Vec<i64> = company_ids_value
                    .as_slice()
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                let company_key = company_ids
                    .iter()
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                match company_to_res_ids.iter_mut().find(|(key, _)| *key == company_key) {
                    Some((_, res_ids)) => res_ids.push(res_id.clone()),
                    None => company_to_res_ids.push((company_key.clone(), vec![res_id.clone()])),
                }
                record_ids_to_company.push((res_id.clone(), company_ids));
            }
        } else {
            let env_company_ids = recs.env().company().await?.int_ids()?;
            let company_key =
                env_company_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(",");
            company_to_res_ids.push((company_key, _res_ids.clone()));
            for res_id in &_res_ids {
                record_ids_to_company.push((res_id.clone(), env_company_ids.clone()));
            }
        }

        // begin with aliases (independent from company, alias_domain_id on alias wins)
        let mut reply_to_email: Vec<(String, String)> = Vec::new(); // res_id key -> reply-to
        if model.is_some() && !res_ids.is_empty() {
            // mail_aliases = self.env['mail.alias'].sudo().search([...])
            let mail_aliases = recs
                .model("mail.alias")
                .sudo(true)
                .search(
                    &v!([
                        v!(["alias_domain_id", "!=", false]),
                        v!(["alias_parent_model_id.model", "=", model.clone().unwrap()]),
                        v!(["alias_parent_thread_id", "in", Value::from_vec(res_ids.clone())]),
                        v!(["alias_name", "!=", false]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
            // take only first found alias for each thread_id, to match order
            // (1 found -> limit=1 for each res_id)
            for alias in mail_aliases.iter() {
                let thread_id = alias.get("alias_parent_thread_id").await?;
                let key = thread_id.as_i64().map(|id| id.to_string()).unwrap_or_else(|| "False".to_string());
                if reply_to_email.iter().any(|(existing, _)| existing == &key) {
                    continue;
                }
                let full_name = alias.get("alias_full_name").await?.to_string();
                reply_to_email.push((key, full_name));
            }
        }

        // continue with company alias
        // left_ids = set(_res_ids) - set(reply_to_email)
        let mut left_ids: Vec<String> = _res_ids
            .iter()
            .filter(|key| !reply_to_email.iter().any(|(existing, _)| existing == *key))
            .cloned()
            .collect();
        if !left_ids.is_empty() {
            for (company_key, record_ids) in &company_to_res_ids {
                // left ids: use catchall defined on company alias domain
                let company_ids: Vec<i64> =
                    company_key.split(',').filter_map(|id| id.parse::<i64>().ok()).collect();
                let company =
                    recs.model("res.company").browse(company_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
                let catchall_email = company.get("catchall_email").await?;
                if catchall_email.is_truthy() {
                    // left_ids = set(record_ids) - set(reply_to_email)
                    let mut left_for_company: Vec<String> = record_ids
                        .iter()
                        .filter(|key| !reply_to_email.iter().any(|(existing, _)| existing == *key))
                        .cloned()
                        .collect();
                    left_for_company.sort();
                    left_for_company.dedup();
                    if !left_for_company.is_empty() {
                        for rec_id in left_for_company {
                            reply_to_email.push((rec_id.clone(), catchall_email.to_string()));
                            left_ids.retain(|key| key != &rec_id);
                        }
                    }
                }
            }
        }

        // compute name of reply-to ("Company Document" <alias@domain>)
        // reply_to_formatted = dict(defaults)
        let mut reply_to_formatted = defaults.clone();
        for (res_id, record_reply_to) in &reply_to_email {
            let author_id =
                author_ids.get(res_id).cloned().ok_or_else(|| {
                    OdooError::internal("_notify_get_reply_to_batch: no author for the record")
                })?;
            let formatted = ret_value(
                recs.call(
                    "_notify_get_reply_to_formatted_email",
                    &[Value::from(record_reply_to.clone())],
                    &vals! {"author_id": author_id},
                )
                .await?,
                "Base._notify_get_reply_to_formatted_email",
            )?;
            reply_to_formatted.insert(res_id.clone(), formatted);
        }
        let _ = &mut defaults;
        Ok(Ret::Value(Value::Object(reply_to_formatted)))
    }
}

method! {
    /// `_notify_get_reply_to_formatted_email(self, record_email,
    /// author_id=False)` (models.py:680): compute formatted email for reply_to
    /// and try to avoid refold issue with python that splits the reply-to over
    /// multiple lines. It is due to a bad management of quotes (missing quotes
    /// after refold). This appears therefore only when having quotes (aka not
    /// simple names, and not when being unicode encoded).
    /// Another edge-case produces a linebreak (CRLF) immediately after the
    /// colon character separating the header name from the header value.
    /// This creates an issue in certain DKIM tech stacks that will
    /// incorrectly read the reply-to value as empty and fail the verification.
    ///
    /// To avoid that issue when formataddr would return more than 68 chars we
    /// return a simplified name/email to try to stay under 68 chars. If not
    /// possible we return only the email and skip the formataddr which causes
    /// the issue in python. We do not use hacks like crop the name part as
    /// encoding and quoting would be error prone.
    pub async fn _notify_get_reply_to_formatted_email(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_email: String = p.get("record_email", String::new())?;
        let author_id: Value = p.get("author_id", Value::Bool(false))?;
        p.done()?;
        let length_limit: usize = 68; // 78 - len('Reply-To: '), 78 per RFC
        // address itself is too long : return only email and log warning
        if record_email.chars().count() >= length_limit {
            log::warn!(
                target: "odoo.addons.mail.models.models",
                "Notification email address for reply-to is longer than 68 characters. \
                 This might create non-compliant folding in the email header in certain DKIM \
                 verification tech stacks. It is advised to shorten it if possible. \
                 Reply-To: {} ",
                record_email
            );
            return Ok(Ret::Value(Value::from(record_email)));
        }

        // author_name = self.env['res.partner'].browse(author_id).name if author_id
        // else self.env.user.name
        let author_name = if author_id.is_truthy() {
            let author = recs
                .model("res.partner")
                .browse(author_id.as_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default());
            author.get("name").await?.to_string()
        } else {
            recs.env().user().get("name").await?.to_string()
        };

        // try user.name alone, then company.name alone
        let mut formatted_email = odoo_tools::mail::formataddr((&author_name, &record_email), "utf-8")?;
        if formatted_email.chars().count() > length_limit {
            let user_name = recs.env().user().get("name").await?.to_string();
            formatted_email = odoo_tools::mail::formataddr((&user_name, &record_email), "utf-8")?;
        }
        if formatted_email.chars().count() > length_limit {
            formatted_email = record_email;
        }
        Ok(Ret::Value(Value::from(formatted_email)))
    }
}

method! {
    /// `_alias_get_error(self, message, message_dict, alias)` (models.py:723):
    /// generic method that takes a record not necessarily inheriting from
    /// mail.alias.mixin.
    ///
    /// :return: error if any, False otherwise. The Python `AliasError`
    ///   dataclass crosses the dynamic-call boundary as an object with the
    ///   `code`, `message` and `is_config_error` keys (contract §14; see the
    ///   unit status file).
    pub async fn _alias_get_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _message_ids: Vec<i64> = p.opt("message")?.unwrap_or_default();
        let message_dict: Object = p.get("message_dict", Object::new())?;
        let alias_ids: Vec<i64> = p.opt("alias")?.unwrap_or_default();
        p.done()?;
        // author = self.env['res.partner'].browse(message_dict.get('author_id', False))
        let author_ids = message_dict
            .get("author_id")
            .map(|value| match value {
                Value::Int(id) => vec![*id],
                items @ (Value::Array(_) | Value::Tuple(_)) => items
                    .as_slice()
                    .map(|items| items.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default(),
                _ => Vec::new(),
            })
            .unwrap_or_default();
        let author = recs
            .model("res.partner")
            .browse(author_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
        let alias = recs
            .model("mail.alias")
            .browse(alias_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
        let alias_contact = if alias.is_empty() { Value::Bool(false) } else { alias.get("alias_contact").await? };
        if alias_contact.as_str() == Some("followers") {
            if recs.ids().is_empty() {
                // AliasError('config_follower_no_record', ..., is_config_error=True)
                return Ok(Ret::Value(Value::Object(vals! {
                    "code": "config_follower_no_record",
                    "message": "incorrectly configured alias (unknown reference record)",
                    "is_config_error": true,
                })));
            }
            if !recs.contains_field("message_partner_ids") {
                // AliasError('config_follower_no_partners', ..., True)
                return Ok(Ret::Value(Value::Object(vals! {
                    "code": "config_follower_no_partners",
                    "message": "incorrectly configured alias",
                    "is_config_error": true,
                })));
            }
            let followers = recs.recs("message_partner_ids").await?;
            let author_in_followers = !author.is_empty() && followers.contains(&author)?;
            if author.is_empty() || !author_in_followers {
                // AliasError('error_follower_not_following', _('restricted to followers'))
                return Ok(Ret::Value(Value::Object(vals! {
                    "code": "error_follower_not_following",
                    "message": "restricted to followers",
                    "is_config_error": false,
                })));
            }
        } else if alias_contact.as_str() == Some("partners") && author.is_empty() {
            // AliasError('error_partners_no_partner', _('restricted to known authors'))
            return Ok(Ret::Value(Value::Object(vals! {
                "code": "error_partners_no_partner",
                "message": "restricted to known authors",
                "is_config_error": false,
            })));
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_mail_get_message_subtypes(self)` (models.py:764).
    pub async fn _mail_get_message_subtypes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let subtypes = recs
            .model("mail.message.subtype")
            .search(
                &v!([
                    "&",
                    v!(["hidden", "=", false]),
                    "|",
                    v!(["res_model", "=", recs.model_name()]),
                    v!(["res_model", "=", false]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        Ok(Ret::Records(subtypes))
    }
}

method! {
    /// `_store_model_name_fields(self, res)` (models.py:769): the fields the
    /// discuss `Store` reads on a record of any model.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList` (the
    // discuss Store tool, mail/tools/discuss.py, is not ported yet — the mail
    // tools unit); the `res` parameter will then carry the field list.
    pub async fn _store_model_name_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): models.py:769 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_notify_by_email_get_headers(self, headers=None)` (models.py:780):
    /// generate the email headers based on record. Each header not already
    /// present in 'headers' will be added in it.
    pub async fn _notify_by_email_get_headers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let headers_value: Option<Object> = p.opt("headers")?;
        p.done()?;
        // headers = headers or {}
        let mut headers =
            headers_value.filter(|headers| !headers.is_empty()).unwrap_or_else(Object::new);
        if recs.is_empty() {
            return Ok(Ret::Value(Value::Object(headers)));
        }
        recs.ensure_one()?;
        headers.insert("X-Odoo-Objects".to_string(), Value::from(model_id_label(recs)?));
        if !headers.contains_key("Return-Path") {
            // company = self._mail_get_companies(default=self.env.company)[self.id]
            let companies_value = ret_value(
                recs.call(
                    "_mail_get_companies",
                    &[Value::from_vec(recs.env().company().await?.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>())],
                    &Object::new(),
                )
                .await?,
                "Base._mail_get_companies",
            )?;
            let key = value_key_of_id(recs.id()?)?;
            let company_ids: Vec<i64> = companies_value
                .as_object()
                .and_then(|companies| companies.get(&key))
                .and_then(Value::as_slice)
                .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            let company =
                recs.model("res.company").browse(company_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
            let bounce_email = company.get("bounce_email").await?;
            if bounce_email.is_truthy() {
                headers.insert("Return-Path".to_string(), bounce_email);
            }
        }
        Ok(Ret::Value(Value::Object(headers)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_res_id_key_shapes() {
        // the record ids are the keys; the falsy key of `res_ids or [False]`
        assert_eq!(res_id_key(&Value::Int(42)), "42");
        assert_eq!(res_id_key(&Value::Bool(false)), "False");
        assert_eq!(res_id_key(&Value::Null), "False");
    }
}
