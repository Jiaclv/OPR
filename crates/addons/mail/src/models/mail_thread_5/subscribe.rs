//! The followers API of `mail.thread` (`mail_thread.py:4882-5106`):
//! `message_update_siblings_subscription`, `message_subscribe`,
//! `_message_subscribe`, `message_unsubscribe` and the auto-subscription
//! machinery (`_message_auto_subscribe_followers`,
//! `_message_auto_subscribe_notify`, `_message_auto_subscribe`).
//!
//! The partner/subtype lists cross the dynamic calls as ids, and the dicts
//! Python keys by record id (the `subtypes` argument of
//! `mail.followers._insert_followers`, the partner sets of the auto
//! subscription) travel as `Value` objects with the decimal id strings as
//! keys (contract §13).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{
    db_id, ids_value_list, or_value, py_records_eq, push_unique, rec_ids_value, ret_records, ret_value, value_in,
};

method! {
    /// `message_update_siblings_subscription(self, partner_ids=None,
    /// subtype_ids=None)` (mail_thread.py:4882): update the subscription of
    /// the sibling threads of the parent record.
    pub async fn message_update_siblings_subscription(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Value = p.get("partner_ids", Value::Null)?;
        let subtype_ids: Value = p.get("subtype_ids", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let parent_subtype_id = recs
            .env()
            .model("mail.message.subtype")
            .search_fetch(
                &v!([v!(["parent_id.res_model", "=", recs.model_name()])]),
                Some(&["relation_field"]),
                0,
                Some(1),
                None,
            )
            .await?;
        let relation_field = parent_subtype_id.get("relation_field").await?.to_string();
        let parent_record = recs.recs(&relation_field).await?;
        let siblings = recs
            .search(
                &v!([v!([Value::from(relation_field.as_str()), v!("in"), ids_value_list(&parent_record)?])]),
                0,
                None,
                None,
            )
            .await?;
        if subtype_ids.is_truthy() {
            siblings.call("message_subscribe", &[partner_ids, subtype_ids], &Object::new()).await?;
        } else {
            siblings.call("message_unsubscribe", &[partner_ids], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `message_subscribe(self, partner_ids=None, subtype_ids=None)`
    /// (mail_thread.py:4893): main public API to add followers to a record
    /// set. Its main purpose is to perform access rights checks before
    /// calling ``_message_subscribe``.
    pub async fn message_subscribe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids_value: Value = p.get("partner_ids", Value::Null)?;
        let subtype_ids: Value = p.get("subtype_ids", Value::Null)?;
        p.done()?;
        if recs.is_empty() || !partner_ids_value.is_truthy() {
            return Ok(Ret::Value(v!(true)));
        }
        let partner_ids = or_value(&partner_ids_value, v!([]));
        let user = recs.env().user();
        let user_partner_id = id_or_false(&user.recs("partner_id").await?)?;
        // Python: `set(partner_ids) == set([self.env.user.partner_id.id])`
        let adding_current = match partner_ids.as_slice() {
            Some(items) => !items.is_empty() && items.iter().all(|pid| pid.py_eq(&user_partner_id)),
            None => false,
        };
        // Python: `customer_ids = [] if adding_current else None`
        let customer_ids = if adding_current { Value::from(v!([])) } else { Value::Null };
        if adding_current
            && ret_value(user.call("_is_public", &[], &Object::new()).await?, "res.users._is_public")?.is_truthy()
        {
            return Ok(Ret::Value(v!(false)));
        }
        if partner_ids.is_truthy() && adding_current {
            match recs.check_access("read").await {
                Err(OdooError::AccessError(_)) => return Ok(Ret::Value(v!(false))),
                result => result?,
            }
        } else {
            recs.check_access("write").await?;
        }

        // filter inactive and private addresses
        let partner_ids = if partner_ids.is_truthy() && !adding_current {
            let active_partners = recs
                .env()
                .model("res.partner")
                .sudo(true)
                .search(&v!([v!(["id", "in", ids_value(&partner_ids)]), v!(["active", "=", true])]), 0, None, None)
                .await?;
            Value::from_vec(ids_value_list(&active_partners)?)
        } else {
            partner_ids
        };
        let inserted = ret_value(
            recs.call("_message_subscribe", &[partner_ids, subtype_ids], &vals! {"customer_ids": customer_ids}).await?,
            "_message_subscribe",
        )?;
        Ok(Ret::Value(inserted))
    }
}

/// The ids a partner list `Value` stands for, kept as a plain list (Python's
/// `partner_ids` list, an empty list included — unlike `rec_ids_value`, which
/// gives `False` for an empty recordset).
fn ids_value(value: &Value) -> Value {
    match value.as_slice() {
        Some(items) => {
            Value::from_vec(items.iter().filter_map(|item| item.as_i64()).map(Value::Int).collect::<Vec<_>>())
        }
        None => v!([]),
    }
}

/// `record.id` as the `Value` a vals dict or a search leaf carries (`False`
/// for an empty recordset).
fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

method! {
    /// `_message_subscribe(self, partner_ids=None, subtype_ids=None,
    /// customer_ids=None)` (mail_thread.py:4919): main private API to add
    /// followers to a record set. This method adds partners and channels,
    /// given their IDs, as followers of all records contained in the record
    /// set.
    ///
    /// If subtypes are given existing followers are erased with new subtypes.
    /// If default one have to be computed only missing followers will be
    /// added with default subtypes matching the record set model.
    ///
    /// This private method does not specifically check for access right. Use
    /// ``message_subscribe`` public API when not sure about access rights.
    ///
    /// :param customer_ids: see ``_insert_followers``
    pub async fn _message_subscribe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Value = p.get("partner_ids", Value::Null)?;
        let subtype_ids: Value = p.get("subtype_ids", Value::Null)?;
        let customer_ids: Value = p.get("customer_ids", Value::Null)?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::Value(v!(true)));
        }
        // Python: `subtypes=dict((pid, subtype_ids) for pid in partner_ids)`;
        // the dict is keyed by record id, so the port keys it by the decimal
        // id strings
        let subtypes = if subtype_ids.is_truthy() {
            let mut subtypes = Object::new();
            for pid in partner_ids.as_slice().unwrap_or_default().to_vec() {
                subtypes.insert(pid.to_string(), subtype_ids.clone());
            }
            Value::Object(subtypes)
        } else {
            Value::Null
        };
        recs.env()
            .model("mail.followers")
            .call(
                "_insert_followers",
                &[v!(recs.model_name()), rec_ids_value(recs)?, partner_ids],
                &vals! {
                    "subtypes": subtypes.clone(),
                    "customer_ids": customer_ids,
                    "check_existing": true,
                    "existing_policy": if subtypes.is_null() { v!("skip") } else { v!("replace") },
                },
            )
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `message_unsubscribe(self, partner_ids=None)` (mail_thread.py:4948):
    /// remove partners from the records followers.
    pub async fn message_unsubscribe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Value = p.get("partner_ids", Value::Null)?;
        p.done()?;
        // not necessary for computation, but saves an access right check
        if !partner_ids.is_truthy() {
            return Ok(Ret::Value(v!(true)));
        }
        // To support unfollowing a document in the inbox no matter the current
        // company, we allow internal users to unsubscribe themselves without
        // checking any rights.
        let user = recs.env().user();
        let user_partner_id = id_or_false(&user.recs("partner_id").await?)?;
        let is_current_user_only = match partner_ids.as_slice() {
            Some(items) => !items.is_empty() && items.iter().all(|pid| pid.py_eq(&user_partner_id)),
            None => false,
        };
        if !is_current_user_only {
            recs.check_access("write").await?;
        } else if !ret_value(user.call("_is_internal", &[], &Object::new()).await?, "res.users._is_internal")?
            .is_truthy()
        {
            recs.check_access("read").await?;
        }
        recs.env()
            .model("mail.followers")
            .sudo(true)
            .search(
                &v!([
                    v!(["res_model", "=", recs.model_name()]),
                    v!(["res_id", "in", ids_value_list(recs)?]),
                    v!(["partner_id", "in", ids_value(&partner_ids)]),
                ]),
                0,
                None,
                None,
            )
            .await?
            .unlink()
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_message_auto_subscribe_followers(self, updated_values,
    /// default_subtype_ids)` (mail_thread.py:4966): optional method to
    /// override in addons inheriting from mail.thread.
    ///
    /// Return a list of tuples containing:
    ///
    /// * partner ID
    /// * subtype IDs (or ``False`` if model-based default subtypes)
    /// * QWeb template XML ID for notification (or ``False`` if no specific
    ///   notification is required);
    ///
    /// i.e. partners and their subtype and possible notification to send
    /// using the auto subscription mechanism linked to updated values.
    ///
    /// Default value of this method is to return the new responsible of
    /// documents. This is done using relational fields linking to res.users
    /// with tracking set. It is considered as being responsible for the
    /// document and therefore standard behavior is to subscribe the user and
    /// send them a notification.
    ///
    /// Override this method to change that behavior and/or to add people to
    /// notify, using possible custom notification.
    ///
    /// :param updated_values: see ``_message_auto_subscribe``
    /// :param default_subtype_ids: coming from ``_get_auto_subscription_subtypes``
    pub async fn _message_auto_subscribe_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let updated_values: Object = Object::from_value(&p.get("updated_values", Value::Null)?)?;
        let default_subtype_ids: Value = p.get("default_subtype_ids", Value::Null)?;
        p.done()?;
        let field = recs.class().field("user_id");
        let user_id = updated_values.get("user_id").cloned().unwrap_or(Value::Bool(false));
        if field.is_some()
            && user_id.is_truthy()
            && field.and_then(|field| field.comodel()) == Some("res.users")
            && field.is_some_and(|field| field.has_tracking())
        {
            let user = recs.env().model("res.users").sudo(true).browse(Id::Db(user_id.as_i64().unwrap_or(0)));
            // avoid to make an exists, lets be optimistic and try to read it.
            // (Python wraps the read in a bare `except: pass`)
            if let Ok(active) = user.get("active").await {
                if active.is_truthy() {
                    // Python: `'mail.message_user_assigned' if user != self.env.user else False`
                    // — the Python recordset comparison compares the envs too,
                    // and the port keeps that (the sudo'd user never equals
                    // the plain `self.env.user` recordset)
                    let template = if !py_records_eq(&user, &recs.env().user()) {
                        Value::from("mail.message_user_assigned")
                    } else {
                        Value::Bool(false)
                    };
                    return Ok(Ret::Value(v!([
                        v!([id_or_false(&user.recs("partner_id").await?)?, default_subtype_ids, template])
                    ])));
                }
            }
        }
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_message_auto_subscribe_notify(self, partner_ids, template)`
    /// (mail_thread.py:5003): notify new followers, using a template to
    /// render the content of the notification message. Notifications pushed
    /// are done using the standard notification mechanism in mail.thread. It
    /// is either inbox either email depending on the partner state: no user
    /// (email, customer), share user (email, customer) or classic user
    /// (notification_type)
    ///
    /// :param partner_ids: IDs of partner to notify;
    /// :param template: XML ID of template used for the notification;
    pub async fn _message_auto_subscribe_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Value = p.get("partner_ids", Value::Null)?;
        let template: String = p.get("template", String::new())?;
        p.done()?;
        if recs.is_empty() || recs.env().context().get("mail_auto_subscribe_no_notify").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }
        if !recs.env().registry().ready {
            // Don't send notification during install
            return Ok(Ret::None);
        }
        if recs.env().context().get("install_demo").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }

        for record in recs.iter() {
            let ir_model = ret_records(
                recs.env().model("ir.model").call("_get", &[v!(record.model_name())], &Object::new()).await?,
                &recs.env().model("ir.model"),
                "ir.model._get",
            )?;
            let model_description = ir_model.get("display_name").await?.to_string();
            // Python: `record.company_id.sudo() if 'company_id' in record else self.env.company`
            let company = if record.contains_field("company_id") {
                record.recs("company_id").await?.sudo(true)
            } else {
                recs.env().company().await?
            };
            // the recordsets of the rendering values (company, object) travel
            // as ids through the `Value` boundary (contract §14)
            let values = vals! {
                "access_link": ret_value(
                    record.call("_notify_get_action_link", &[v!("view")], &Object::new()).await?,
                    "_notify_get_action_link",
                )?,
                "company": id_or_false(&company)?,
                "model_description": Value::from(model_description.as_str()),
                "object": id_or_false(&record)?,
            };
            let assignation_msg = ret_value(
                recs
                    .env()
                    .model("ir.qweb")
                    .call("_render", &[v!(template.clone()), Value::Object(values)], &vals! {"minimal_qcontext": true})
                    .await?,
                "ir.qweb._render",
            )?;
            let assignation_msg = ret_value(
                recs
                    .env()
                    .model("mail.render.mixin")
                    .call("_replace_local_links", &[assignation_msg], &Object::new())
                    .await?,
                "mail.render.mixin._replace_local_links",
            )?;
            record
                .call(
                    "message_notify",
                    &[],
                    &vals! {
                        "subject": format!("You have been assigned to {model_description}"),
                        "body": assignation_msg,
                        "partner_ids": partner_ids.clone(),
                        "email_layout_xmlid": "mail.mail_notification_layout",
                        "model_description": Value::from(model_description.as_str()),
                    },
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_message_auto_subscribe(self, updated_values,
    /// followers_existing_policy='skip')` (mail_thread.py:5039): handle auto
    /// subscription. Auto subscription is done based on two main mechanisms
    ///
    ///  * using subtypes parent relationship. For example following a parent
    ///    record (i.e. project) with subtypes linked to child records (i.e.
    ///    task). See mail.message.subtype ``_get_auto_subscription_subtypes``;
    ///  * calling _message_auto_subscribe_notify that returns a list of
    ///    partner to subscribe, as well as data about the subtypes and
    ///    notification to send. Base behavior is to subscribe responsible and
    ///    notify them;
    ///
    /// Adding application-specific auto subscription should be done by
    /// overriding ``_message_auto_subscribe_followers``. It should return
    /// structured data for new partner to subscribe, with subtypes and
    /// eventual notification to perform. See that method for more details.
    ///
    /// :param updated_values: values modifying the record trigerring auto
    ///   subscription
    pub async fn _message_auto_subscribe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let updated_values: Object = Object::from_value(&p.get("updated_values", Value::Null)?)?;
        let followers_existing_policy: String = p.get("followers_existing_policy", "skip".to_string())?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::Value(v!(true)));
        }

        // Python: `new_partner_subtypes = dict()` — partner id -> set of sids,
        // keyed by the decimal id strings like every id-keyed dict
        let mut new_partner_subtypes: Object = Object::new();

        // return data related to auto subscription based on subtype matching (aka:
        // default task subtypes or subtypes from project triggering task subtypes)
        let subtypes_data = ret_value(
            recs
                .env()
                .model("mail.message.subtype")
                .call("_get_auto_subscription_subtypes", &[v!(recs.model_name())], &Object::new())
                .await?,
            "mail.message.subtype._get_auto_subscription_subtypes",
        )?;
        let subtypes_data = subtypes_data
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("_get_auto_subscription_subtypes should return a 5-tuple"))?;
        if subtypes_data.len() != 5 {
            return Err(OdooError::internal(
                "_get_auto_subscription_subtypes should return (child_ids, def_ids, all_int_ids, parent, relation)",
            ));
        }
        let child_ids = subtypes_data[0].as_slice().unwrap_or_default().to_vec();
        let def_ids = subtypes_data[1].clone();
        let all_int_ids = subtypes_data[2].as_slice().unwrap_or_default().to_vec();
        let parent = Object::from_value(&subtypes_data[3])?;
        let relation = Object::from_value(&subtypes_data[4])?;

        // check effectively modified relation field
        // Python: `updated_relation` — model -> set of modified field names
        let mut updated_relation: Vec<(String, Vec<String>)> = Vec::new();
        for (res_model, fnames) in &relation {
            let fnames = fnames.as_slice().unwrap_or_default().iter().filter_map(Value::as_str).map(str::to_string);
            for fname in fnames {
                // Python: `if updated_values.get(fname)` — only truthy updates
                if updated_values.get(fname.as_str()).is_some_and(Value::is_truthy) {
                    match updated_relation.iter_mut().find(|(model, _)| model == res_model) {
                        Some((_, fields)) => push_unique(fields, fname),
                        None => updated_relation.push((res_model.clone(), vec![fname])),
                    }
                }
            }
        }
        // Python: `udpated_fields = [fname for fnames in updated_relation.values()
        //          for fname in fnames if updated_values.get(fname)]` (the typo is
        // the Python one)
        let udpated_fields: Vec<&String> = updated_relation
            .iter()
            .flat_map(|(_model, fnames)| {
                fnames.iter().filter(|fname| updated_values.get(fname.as_str()).is_some_and(Value::is_truthy))
            })
            .collect();

        if !udpated_fields.is_empty() {
            // fetch "parent" subscription data (aka: subtypes on project to
            // propagate on task)
            // Python: `doc_data = [(model, [updated_values[fname] for fname in fnames])
            //          for model, fnames in updated_relation.items()]`
            let doc_data = Value::from_vec(
                updated_relation
                    .iter()
                    .map(|(model, fnames)| {
                        Value::from_vec([
                            Value::from(model.as_str()),
                            Value::from_vec(
                                fnames
                                    .iter()
                                    .map(|fname| {
                                        updated_values.get(fname.as_str()).cloned().unwrap_or(Value::Bool(false))
                                    })
                                    .collect::<Vec<_>>(),
                            ),
                        ])
                    })
                    .collect::<Vec<_>>(),
            );
            let subscription_data = ret_value(
                recs
                    .env()
                    .model("mail.followers")
                    .call(
                        "_get_subscription_data",
                        &[doc_data, Value::Null],
                        &vals! {"include_pshare": true, "include_active": true},
                    )
                    .await?,
                "mail.followers._get_subscription_data",
            )?;
            for row in subscription_data.as_slice().unwrap_or_default().to_vec() {
                let cells = row
                    .as_slice()
                    .map(<[Value]>::to_vec)
                    .ok_or_else(|| OdooError::internal("_get_subscription_data should return rows"))?;
                if cells.len() != 6 {
                    return Err(OdooError::internal(
                        "_get_subscription_data rows should be (fol_id, res_id, partner_id, subtype_ids, pshare, active)",
                    ));
                }
                let partner_id = cells[2].clone();
                let subtype_ids = cells[3].as_slice().unwrap_or_default().to_vec();
                let pshare = cells[4].is_truthy();
                let active = cells[5].is_truthy();
                // use project.task_new -> task.new link
                let mut sids: Vec<Value> = subtype_ids
                    .iter()
                    .filter(|sid| parent.contains_key(sid.to_string().as_str()))
                    .map(|sid| parent.get(sid.to_string().as_str()).cloned().unwrap_or(Value::Bool(false)))
                    .collect();
                // add checked subtypes matching model_name
                for sid in &subtype_ids {
                    if !parent.contains_key(sid.to_string().as_str()) && value_in(&child_ids, sid) {
                        push_unique(&mut sids, sid.clone());
                    }
                }
                if partner_id.is_truthy() && active {
                    // auto subscribe only active partners
                    let key = partner_id.to_string();
                    let mut partner_sids = match pshare {
                        // remove internal subtypes for customers
                        true => sids.into_iter().filter(|sid| !value_in(&all_int_ids, sid)).collect::<Vec<_>>(),
                        false => sids,
                    };
                    let mut merged = new_partner_subtypes
                        .get(&key)
                        .and_then(Value::as_slice)
                        .unwrap_or_default()
                        .to_vec();
                    for sid in partner_sids.drain(..) {
                        push_unique(&mut merged, sid);
                    }
                    new_partner_subtypes.insert(key, Value::from_vec(merged));
                }
            }
        }

        // Python: `notify_data = dict()` — (template, lang) -> list of pids
        let mut notify_data: Vec<(String, Value, Vec<Value>)> = Vec::new();
        let followers = ret_value(
            recs
                .call(
                    "_message_auto_subscribe_followers",
                    &[Value::Object(updated_values.clone()), def_ids.clone()],
                    &Object::new(),
                )
                .await?,
            "_message_auto_subscribe_followers",
        )?;
        for row in followers.as_slice().unwrap_or_default().to_vec() {
            let cells = row
                .as_slice()
                .map(<[Value]>::to_vec)
                .ok_or_else(|| OdooError::internal("_message_auto_subscribe_followers should return rows of 3-tuples"))?;
            if cells.len() != 3 {
                return Err(OdooError::internal(
                    "_message_auto_subscribe_followers rows should be (partner_id, sids, template)",
                ));
            }
            let partner_id = cells[0].clone();
            let sids = cells[1].clone();
            let template = cells[2].clone();
            // Python: `new_partner_subtypes.setdefault(partner_id, sids)`
            if !new_partner_subtypes.contains_key(partner_id.to_string().as_str()) {
                new_partner_subtypes.insert(partner_id.to_string(), sids);
            }
            if template.is_truthy() {
                let partner = recs.env().model("res.partner").browse(Id::Db(partner_id.as_i64().unwrap_or(0)));
                // Python: `lang = partner.lang if partner else None`
                let lang = if partner.is_empty() { Value::Null } else { partner.get("lang").await? };
                match notify_data
                    .iter_mut()
                    .find(|(entry_template, entry_lang, _)| *entry_template == template.to_string() && entry_lang.py_eq(&lang))
                {
                    Some((_, _, pids)) => pids.push(partner_id),
                    None => notify_data.push((template.to_string(), lang, vec![partner_id])),
                }
            }
        }

        recs.env()
            .model("mail.followers")
            .call(
                "_insert_followers",
                &[
                    v!(recs.model_name()),
                    rec_ids_value(recs)?,
                    Value::from_vec(
                        new_partner_subtypes
                            .keys()
                            .filter_map(|key| key.parse::<i64>().ok().map(Value::Int))
                            .collect::<Vec<_>>(),
                    ),
                ],
                &vals! {
                    "subtypes": Value::Object(new_partner_subtypes.clone()),
                    "check_existing": true,
                    "existing_policy": Value::from(followers_existing_policy.as_str()),
                },
            )
            .await?;

        // notify people from auto subscription, for example like assignation
        for (template, lang, pids) in &notify_data {
            recs
                .with_context(vals! {"lang": lang.clone()})
                .call(
                    "_message_auto_subscribe_notify",
                    &[Value::from_vec(pids.clone()), v!(template.clone())],
                    &Object::new(),
                )
                .await?;
        }

        Ok(Ret::Value(v!(true)))
    }
}
