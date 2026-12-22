//! The computed message fields and their search methods of `mail.thread`
//! (`mail_thread.py:186-340`): the followers mirrors, the needaction /
//! delivery-error counters and the attachment count.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, ids_value_list, rec_ids_value, ret_value};

/// The `mail.followers` of the current user's partner on the threads, as a
/// superuser recordset.
async fn followers_of(recs: &Records) -> OdooResult<Records> {
    let partner_id = db_id(&recs.env().user().recs("partner_id").await?.id()?)?;
    let domain = v!([
        v!(["res_model", "=", recs.model_name()]),
        v!(["res_id", "in", ids_value_list(recs)?]),
        v!(["partner_id", "=", partner_id]),
    ]);
    recs.env()
        .model("mail.followers")
        .sudo(true)
        .search_fetch(&domain, Some(&["res_id"]), 0, None, None)
        .await
}

method! {
    /// `_compute_message_partner_ids(self)` (mail_thread.py:186): the partners
    /// following the thread, through their followers.
    pub async fn _compute_message_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let is_internal = recs.env().su()
            || ret_value(
                recs.env().user().call("has_group", &[v!("base.group_user")], &Object::new()).await?,
                "res.users.has_group",
            )?
            .is_truthy();
        if is_internal {
            for thread in recs.iter() {
                let partners = thread.recs("message_follower_ids").await?.mapped_recs("partner_id").await?;
                thread.set("message_partner_ids", rec_ids_value(&partners)?).await?;
            }
        } else {
            // see only partners that can be searched
            let user_partner = recs.env().user().recs("partner_id").await?;
            let commercial_partner = user_partner.recs("commercial_partner_id").await?;
            let allow: HashSet<Id> =
                user_partner.union_one(&commercial_partner)?.ids().iter().cloned().collect();
            for thread in recs.iter() {
                let partners = thread
                    .sudo(true)
                    .recs("message_follower_ids")
                    .await?
                    .mapped_recs("partner_id")
                    .await?;
                let visible = partners
                    .filtered(|partner| {
                        let allow = allow.clone();
                        Box::pin(async move {
                            Ok(partner.id().map(|id| allow.contains(&id)).unwrap_or(false))
                        })
                    })
                    .await?;
                thread.set("message_partner_ids", rec_ids_value(&visible)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_message_partner_ids(self)` (mail_thread.py:199): subscribe and
    /// unsubscribe the partners written on `message_partner_ids`.
    pub async fn _inverse_message_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let is_internal = recs.env().su()
            || ret_value(
                recs.env().user().call("has_group", &[v!("base.group_user")], &Object::new()).await?,
                "res.users.has_group",
            )?
            .is_truthy();
        if !is_internal {
            return Err(OdooError::access("Cannot write on message partners"));
        }

        // The unsubscription is postponed until the end of the method because the
        // message_unsubscribe() unlinks records that invalidates all the cache including
        // `message_partner_ids` in `self`.
        let mut to_unsubscribe: Vec<(Records, Value)> = Vec::new();

        for thread in recs.iter() {
            let new_partners = thread.recs("message_partner_ids").await?;
            let previous_partners = thread.recs("message_follower_ids").await?.mapped_recs("partner_id").await?;
            let removed_partners = previous_partners.difference(&new_partners)?;
            let added_partners = new_partners.difference(&previous_partners)?;
            if !added_partners.is_empty() {
                thread.call("message_subscribe", &[rec_ids_value(&added_partners)?], &Object::new()).await?;
            }
            if !removed_partners.is_empty() {
                to_unsubscribe.push((thread, rec_ids_value(&removed_partners)?));
            }
        }

        for (thread, partner_ids) in to_unsubscribe {
            thread.call("message_unsubscribe", &[partner_ids], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_message_partner_ids(self, operator, operand)` (mail_thread.py:223):
    /// search function for message_follower_ids.
    pub async fn _search_message_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        use odoo_orm::domains::operators::NEGATIVE_CONDITION_OPERATORS;
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Ok(Ret::None); // Python: NotImplemented
        }
        let is_internal = recs.env().su()
            || ret_value(
                recs.env().user().call("has_group", &[v!("base.group_user")], &Object::new()).await?,
                "res.users.has_group",
            )?
            .is_truthy();
        if !is_internal {
            let user_partner = recs.env().user().recs("partner_id").await?;
            let commercial_partner = user_partner.recs("commercial_partner_id").await?;
            let allow: Vec<Value> = user_partner
                .union_one(&commercial_partner)?
                .ids()
                .iter()
                .filter_map(|id| id.as_i64().map(Value::Int))
                .collect();
            let operand_values: Vec<Value> = match operand.as_slice() {
                // an iterable operand that is not a string
                Some(items) => items.to_vec(),
                None => vec![operand.clone()],
            };
            for value in &operand_values {
                if !allow.iter().any(|allowed| allowed.py_eq(value)) {
                    return Err(OdooError::access(
                        "Portal users can only filter threads by themselves as followers.",
                    ));
                }
            }
        }
        let domain = v!([
            v!(["res_model", "=", recs.model_name()]),
            v!(["partner_id", operator, operand]),
        ]);
        let token = ret_value(
            recs.env().model("mail.followers").sudo(true).call("_search", &[domain], &Object::new()).await?,
            "mail.followers._search",
        )?;
        let query = odoo_orm::query::Query::from_token(&token)
            .ok_or_else(|| OdooError::internal("mail.followers._search did not return its query"))?;
        // use `in` query to avoid reading thousands of potentially followed objects
        // (Python: `followers.subselect(SQL('res_id'))`; the port carries the query
        // as its token)
        Ok(Ret::Value(Value::from_vec([Value::from_vec([
            v!("id"),
            v!("in"),
            query.to_token(),
        ])])))
    }
}

method! {
    /// `_compute_message_is_follower(self)` (mail_thread.py:243): whether the
    /// current user's partner follows the thread.
    pub async fn _compute_message_is_follower(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let followers = followers_of(recs).await?;
        let following_ids: HashSet<i64> = followers
            .mapped("res_id")
            .await?
            .into_iter()
            .filter_map(|value| value.as_i64())
            .collect();
        for record in recs.iter() {
            let following = match record.id() {
                Ok(Id::Db(id)) => following_ids.contains(&id),
                _ => false,
            };
            record.set("message_is_follower", following).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_message_is_follower(self, operator, operand)` (mail_thread.py:253):
    /// search on the followers of the current user.
    pub async fn _search_message_is_follower(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        if operator != "in" {
            return Ok(Ret::None); // Python: NotImplemented
        }
        let partner_ids = recs.env().user().recs("partner_id").await?;
        let domain = v!([
            v!(["res_model", "=", recs.model_name()]),
            v!(["partner_id", "in", rec_ids_value(&partner_ids)?]),
        ]);
        let token = ret_value(
            recs.env().model("mail.followers").sudo(true).call("_search", &[domain], &Object::new()).await?,
            "mail.followers._search",
        )?;
        let query = odoo_orm::query::Query::from_token(&token)
            .ok_or_else(|| OdooError::internal("mail.followers._search did not return its query"))?;
        // use `in` query to avoid reading thousands of potentially followed objects
        Ok(Ret::Value(Value::from_vec([Value::from_vec([
            v!("id"),
            v!("in"),
            query.to_token(),
        ])])))
    }
}

method! {
    /// `_compute_has_message(self)` (mail_thread.py:263): whether the thread has
    /// at least one message.
    pub async fn _compute_has_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.env().model("mail.message").call("flush_model", &[], &Object::new()).await?;
        let cr = recs.env().cr();
        cr.execute(
            "SELECT distinct res_id
               FROM mail_message mm
              WHERE res_id = any(%s)
                AND mm.model=%s",
            &[Value::from_vec(ids_value_list(recs)?), v!(recs.model_name())],
        )
        .await?;
        let rows = cr.fetchall().await?;
        let channel_ids: HashSet<i64> =
            rows.iter().filter_map(|row| row.first().and_then(Value::as_i64)).collect();
        for record in recs.iter() {
            let has = match record.id() {
                Ok(Id::Db(id)) => channel_ids.contains(&id),
                _ => false,
            };
            record.set("has_message", has).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_has_message(self, operator, value)` (mail_thread.py:275).
    pub async fn _search_has_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" {
            return Ok(Ret::None); // Python: NotImplemented
        }
        // Python: `('id', 'in', SQL("(SELECT res_id FROM mail_message WHERE
        // model = %s)", self._name))` — the port carries the equivalent query
        // over mail.message as its token.
        let query = odoo_orm::query::Query::from_table(
            "mail_message",
            odoo_tools::sql::SQL::identifier("mail_message")?,
        )?;
        query.add_where(odoo_tools::sql::SQL::format(
            "(SELECT res_id FROM mail_message WHERE model = %s)",
            [odoo_tools::sql::SqlArg::Value(v!(recs.model_name()))],
        )?)?;
        Ok(Ret::Value(Value::from_vec([Value::from_vec([
            v!("id"),
            v!("in"),
            query.to_token(),
        ])])))
    }
}

method! {
    /// `_compute_message_needaction(self)` (mail_thread.py:280): the number of
    /// unread messages of the current user on the thread.
    pub async fn _compute_message_needaction(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut res: std::collections::HashMap<i64, i64> =
            recs.int_ids()?.into_iter().map(|id| (id, 0i64)).collect();
        if !res.is_empty() {
            // search for unread messages, directly in SQL to improve performances
            let partner_id =
                db_id(&recs.env().user().recs("partner_id").await?.id()?)?;
            let cr = recs.env().cr();
            cr.execute(
                "SELECT msg.res_id FROM mail_message msg
                     RIGHT JOIN mail_notification rel
                     ON rel.mail_message_id = msg.id AND rel.res_partner_id = %s AND (rel.is_read = false OR rel.is_read IS NULL)
                     WHERE msg.model = %s AND msg.res_id in %s AND msg.message_type != 'user_notification'",
                &[v!(partner_id), v!(recs.model_name()), Value::Tuple(ids_value_list(recs)?)],
            )
            .await?;
            for result in cr.fetchall().await? {
                if let Some(id) = result.first().and_then(Value::as_i64) {
                    *res.entry(id).or_insert(0) += 1;
                }
            }
        }
        for record in recs.iter() {
            let origin_id = record.origin().id().ok().and_then(|id| db_id(&id).ok()).unwrap_or(0);
            let counter = res.get(&origin_id).copied().unwrap_or(0);
            record.set("message_needaction_counter", counter).await?;
            record.set("message_needaction", counter != 0).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_message_needaction(self, operator, operand)` (mail_thread.py:297).
    pub async fn _search_message_needaction(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        use odoo_orm::domains::operators::NEGATIVE_CONDITION_OPERATORS;
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Ok(Ret::None); // Python: NotImplemented
        }
        use odoo_orm::domains::Domain;
        let mut domain = Domain::condition("message_ids.needaction", operator.as_str(), operand.clone());
        if operator == "in"
            && operand
                .as_slice()
                .is_some_and(|items| items.iter().any(|item| !item.is_truthy()))
        {
            // relation may be falsy
            domain = domain.or_(Domain::condition("message_ids", "=", Value::Bool(false)));
        }
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_compute_message_has_error(self)` (mail_thread.py:305): the number of
    /// messages with a delivery error of the current user.
    pub async fn _compute_message_has_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut res: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        if !recs.is_empty() {
            let partner_id =
                db_id(&recs.env().user().recs("partner_id").await?.id()?)?;
            let cr = recs.env().cr();
            cr.execute_named(
                "SELECT msg.res_id, COUNT(msg.res_id)
                       FROM mail_message msg
                 INNER JOIN mail_notification notif
                         ON notif.mail_message_id = msg.id
                      WHERE notif.notification_status in ('exception', 'bounce')
                        AND notif.author_id = %(author_id)s
                        AND msg.model = %(model_name)s
                        AND msg.res_id in %(res_ids)s
                        AND msg.message_type != 'user_notification'
                   GROUP BY msg.res_id",
                &vals! {
                    "author_id": partner_id,
                    "model_name": recs.model_name(),
                    "res_ids": Value::Tuple(ids_value_list(recs)?),
                },
            )
            .await?;
            for row in cr.fetchall().await? {
                if let (Some(id), Some(count)) = (row.first().and_then(Value::as_i64), row.get(1).and_then(Value::as_i64)) {
                    res.insert(id, count);
                }
            }
        }
        for record in recs.iter() {
            let origin_id = record.origin().id().ok().and_then(|id| db_id(&id).ok()).unwrap_or(0);
            let counter = res.get(&origin_id).copied().unwrap_or(0);
            record.set("message_has_error_counter", counter).await?;
            record.set("message_has_error", counter != 0).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_message_has_error(self, operator, operand)` (mail_thread.py:327).
    pub async fn _search_message_has_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        if operator != "in" {
            return Ok(Ret::None); // Python: NotImplemented
        }
        let author_id = db_id(&recs.env().user().recs("partner_id").await?.id()?)?;
        let message_domain = v!([
            v!(["has_error", "=", true]),
            v!(["author_id", "=", author_id]),
        ]);
        Ok(Ret::Value(Value::from_vec([Value::from_vec([
            v!("message_ids"),
            v!("any"),
            message_domain,
        ])])))
    }
}

method! {
    /// `_compute_message_attachment_count(self)` (mail_thread.py:333): the
    /// number of attachments attached to the thread.
    pub async fn _compute_message_attachment_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = v!([
            v!(["res_id", "in", ids_value_list(recs)?]),
            v!(["res_model", "=", recs.model_name()]),
        ]);
        let read_group_var = ret_value(
            recs.env()
                .model("ir.attachment")
                .call("_read_group", &[domain], &vals! {"groupby": v!(["res_id"]), "aggregates": v!(["__count"])})
                .await?,
            "ir.attachment._read_group",
        )?;
        // a list of `(res_id, count)` groups
        let groups = read_group_var.as_slice().unwrap_or_default().to_vec();
        for record in recs.iter() {
            let id = match record.id() {
                Ok(Id::Db(id)) => id,
                _ => i64::MIN,
            };
            let count = groups
                .iter()
                .find_map(|group| {
                    let items = group.as_slice()?;
                    if items.first().and_then(Value::as_i64) == Some(id) {
                        items.get(1).and_then(Value::as_i64)
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            record.set("message_attachment_count", count).await?;
        }
        Ok(Ret::None)
    }
}
