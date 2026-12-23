//! The notification side of `discuss.channel` (`discuss_channel.py:1245-1440`):
//! the recipient computation (the channel is not a standard mail.thread
//! document — it has members instead of followers), the recipients groups, the
//! web-push payload shaping and the bounce unsubscription.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{ids_value_list, rec_ids_value, records_of_value, ret_value};

/// `MAX_BOUNCE_LIMIT` (discuss_channel.py:93) — the class attribute of the
/// defining unit. INTEGRATION: use
/// `crate::models::discuss_discuss_channel::DiscussChannel::MAX_BOUNCE_LIMIT`.
const MAX_BOUNCE_LIMIT: i64 = 10;

method! {
    /// `_notify_get_recipients(self, message, **kwargs)` (discuss_channel.py:1245):
    /// override recipients computation as channel is not a standard mail.thread
    /// document. Indeed there are no followers on a channel. Instead of
    /// followers it has members that should be notified.
    pub async fn _notify_get_recipients(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let _ = p.remaining(); // Python: **kwargs
        let message = match records_of_value(recs.env(), &message_value)? {
            Some(message) => message,
            None => recs.env().model("mail.message"),
        };
        // notify only user input (comment, whatsapp messages or incoming /
        // outgoing emails)
        let message_type = message.get("message_type").await?;
        let important_notification = ret_value(
            recs.env()
                .model("ir.model.data")
                .call("_xmlid_to_res_id", &[v!("mail.mt_important_notification")], &Object::new())
                .await?,
            "ir.model.data._xmlid_to_res_id",
        )?;
        let is_important_notification = message_type.as_str() == Some("notification") && {
            let subtype = message.recs("subtype_id").await?;
            !subtype.is_empty() && subtype.id()?.to_value().py_eq(&important_notification)
        };
        if !matches!(
            message_type.as_str(),
            Some("comment") | Some("email") | Some("email_outgoing") | Some("whatsapp_message")
        ) && !is_important_notification
        {
            return Ok(Ret::Value(v!([])));
        }

        let mut recipients_data: Vec<Value> = Vec::new();
        let author_id = message.recs("author_id").await?.id().map(|id| id.to_value()).unwrap_or(Value::Bool(false));
        let pids = message
            .recs("partner_ids")
            .await?
            .union_one(&message.recs("partner_cc_ids").await?)?;
        if !pids.is_empty() {
            let email_from = message
                .get("email_from")
                .await?
                .as_str()
                .and_then(|email_from| odoo_tools::mail::email_normalize(email_from, false))
                .unwrap_or_default();
            recs.env().model("res.partner").flush_model(Some(&["active", "email", "partner_share"])).await?;
            recs.env().model("res.users").flush_model(Some(&["active", "partner_id", "share"])).await?;
            let sql_query = odoo_tools::sql::SQL::format_named(
                "
                SELECT partner.id,
                       partner.email_normalized,
                       partner.lang,
                       partner.name,
                       partner.partner_share,
                       sub_user.uid as uid,
                       COALESCE(sub_user.share, FALSE) as ushare
                  FROM res_partner partner
     LEFT JOIN LATERAL (
                        SELECT users.id AS uid,
                               users.share AS share
                          FROM res_users users
                         WHERE users.partner_id = partner.id AND users.active
                      ORDER BY users.share ASC NULLS FIRST, users.id ASC
                         FETCH FIRST ROW ONLY
                       ) sub_user ON TRUE
                 WHERE partner.active IS TRUE
                       AND partner.email != %(email)s
                       AND partner.id IN %(partner_ids)s AND partner.id != %(author_id)s
                ",
                &vals! {
                    "email": v!(email_from),
                    "partner_ids": Value::Tuple(ids_value_list(&pids)?),
                    "author_id": author_id.to_i64().unwrap_or(0),
                },
            )?;
            let cr = recs.env().cr();
            use odoo_tools::sql::CursorSqlExt as _;
            let rows = cr.fetchall_sql(&sql_query).await?;
            for row in rows {
                let partner_id = row.first().cloned().unwrap_or(Value::Bool(false));
                let email_normalized = row.get(1).cloned().unwrap_or(Value::Bool(false));
                let lang = row.get(2).cloned().unwrap_or(Value::Bool(false));
                let name = row.get(3).cloned().unwrap_or(Value::Bool(false));
                let partner_share = row.get(4).cloned().unwrap_or(Value::Bool(false));
                let uid = row.get(5).cloned().unwrap_or(Value::Bool(false));
                let ushare = row.get(6).cloned().unwrap_or(Value::Bool(false));
                let is_share = partner_share.is_truthy();
                // ocn_client: will add partners to recipient recipient_data. more
                // ocn notifications. We neeed to filter them maybe
                recipients_data.push(vals! {
                    "active": v!(true),
                    "email_normalized": email_normalized,
                    "id": partner_id,
                    "is_cc": v!(false),
                    "is_follower": v!(false),
                    "groups": v!([]),
                    "lang": lang,
                    "name": name,
                    "notif": if is_share { v!("email") } else { v!("inbox") },
                    "share": partner_share,
                    "type": if !is_share { v!("user") } else { v!("customer") },
                    "uid": uid,
                    "ushare": ushare,
                }
                .into());
            }
        }

        use odoo_orm::domains::{CondValue, Domain};
        let pids_value = rec_ids_value(&pids)?;
        let author_id_value = author_id.clone();
        let domain = Domain::and_all([
            Domain::condition("channel_id", "=", CondValue::from_value(recs.id()?.to_value())),
            Domain::condition("partner_id", "!=", CondValue::from_value(author_id_value.clone())),
            Domain::condition("partner_id.active", "=", CondValue::from_value(v!(true))),
            Domain::condition(
                "partner_id.user_ids.manual_im_status",
                "!=",
                CondValue::from_value(v!("busy")),
            ),
            Domain::or_all([
                Domain::condition("mute_until_dt", "=", CondValue::from_value(Value::Bool(false))),
                Domain::condition("partner_id", "in", CondValue::from_value(pids_value.clone())),
            ]),
            Domain::or_all([
                Domain::condition("channel_id.channel_type", "!=", CondValue::from_value(v!("channel"))),
                Domain::and_all([
                    Domain::condition("channel_id.channel_type", "=", CondValue::from_value(v!("channel"))),
                    Domain::or_all([
                        Domain::condition("custom_notifications", "=", CondValue::from_value(v!("all"))),
                        Domain::and_all([
                            Domain::condition("custom_notifications", "=", CondValue::from_value(Value::Bool(false))),
                            Domain::condition(
                                "partner_id.user_ids.res_users_settings_ids.channel_notifications",
                                "=",
                                CondValue::from_value(v!("all")),
                            ),
                        ]),
                        Domain::and_all([
                            Domain::condition("custom_notifications", "=", CondValue::from_value(v!("mentions"))),
                            Domain::condition("partner_id", "in", CondValue::from_value(pids_value.clone())),
                        ]),
                        Domain::and_all([
                            Domain::condition("custom_notifications", "=", CondValue::from_value(Value::Bool(false))),
                            Domain::condition(
                                "partner_id.user_ids.res_users_settings_ids.channel_notifications",
                                "=",
                                CondValue::from_value(Value::Bool(false)),
                            ),
                            Domain::condition("partner_id", "in", CondValue::from_value(pids_value)),
                        ]),
                    ]),
                ]),
            ]),
        ]);
        // sudo: discuss.channel.member - read to get the members of the channel
        // and res.users.settings of the partners
        let members = recs
            .env()
            .model("discuss.channel.member")
            .sudo(true)
            .search(&Value::from_vec(domain.iter_legacy()), 0, None, None)
            .await?;
        for member in members.iter() {
            let partner = member.recs("partner_id").await?;
            let partner_id = if partner.is_empty() {
                Value::Bool(false)
            } else {
                partner.id()?.to_value()
            };
            recipients_data.push(vals! {
                "active": v!(true),
                "id": partner_id,
                "is_cc": v!(false),
                "is_follower": v!(false),
                "groups": v!([]),
                "lang": partner.get("lang").await?,
                "notif": v!("web_push"),
                "share": partner.get("partner_share").await?,
                "type": v!("customer"),
                "uid": Value::Bool(false),
                "ushare": Value::Bool(false),
            }
            .into());
        }
        Ok(Ret::Value(Value::from_vec(recipients_data)))
    }
}

method! {
    /// `_notify_get_recipients_groups(self, message, model_description)`
    /// (discuss_channel.py:1363): all recipients of a message on a channel are
    /// considered as partners. This means they will receive a minimal email,
    /// without a link to access in the backend. Mailing lists should indeed
    /// send minimal emails to avoid the noise.
    ///
    /// The group predicates travel as their Python source expressions (the
    /// convention of the mail_thread_4 port); the non-customer groups get the
    /// always-false predicate.
    pub async fn _notify_get_recipients_groups(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let groups_value = cx.call_super(recs, args, kwargs).await?;
        let groups = match groups_value {
            Ret::Value(groups) => groups.as_slice().unwrap_or_default().to_vec(),
            _ => return Err(OdooError::internal("_notify_get_recipients_groups did not return a list")),
        };
        let mut groups = groups;
        for index in 0..groups.len() {
            let parts = groups[index].as_slice().unwrap_or_default().to_vec();
            let Some(group_name) = parts.first().and_then(Value::as_str) else {
                return Err(OdooError::internal("KeyError: 0"));
            };
            if group_name != "customer" {
                // Python: `groups[index] = (group_name, lambda partner: False,
                //                           group_data)`
                groups[index] = Value::from_vec([
                    parts.first().cloned().unwrap_or(Value::Bool(false)),
                    v!("False"),
                    parts.get(2).cloned().unwrap_or(Value::Bool(false)),
                ]);
            }
        }
        Ok(Ret::Value(Value::from_vec(groups)))
    }
}

method! {
    /// `_get_notify_valid_parameters(self)` (discuss_channel.py:1374).
    pub async fn _get_notify_valid_parameters(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let super_value = cx.call_super(recs, args, kwargs).await?;
        let mut valid = match super_value {
            Ret::Value(value) => value.as_slice().unwrap_or_default().to_vec(),
            _ => return Err(OdooError::internal("_get_notify_valid_parameters did not return a set")),
        };
        // Python: `... | {"silent"}`
        if !valid.iter().any(|item| item.as_str() == Some("silent")) {
            valid.push(v!("silent"));
        }
        Ok(Ret::Value(Value::from_vec(valid)))
    }
}

method! {
    /// `_notify_thread(self, message, **kwargs)` (discuss_channel.py:1377):
    /// link message to channel.
    pub async fn _notify_thread(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let notify_kwargs = p.remaining().1;
        // Python returns `rdata` after the Store part; the Store gap below makes
        // the binding unreachable (the port returns the super result through the
        // todo seam once the Store exists).
        let _rdata = cx.call_super(recs, args, kwargs).await?;
        let mut payload = Object::new();
        payload.insert("id".to_string(), recs.id()?.to_value());
        if let Some(temporary_id) = recs.env().context().get("temporary_id") {
            if temporary_id.is_truthy() {
                payload.insert("temporary_id".to_string(), temporary_id.clone());
            }
        }
        if notify_kwargs.get("silent").is_some_and(Value::is_truthy) {
            payload.insert("silent".to_string(), v!(true));
        }
        let _ = payload;
        // Python: `store = Store(self, notification_type="discuss.channel/new_message",
        //             notification_payload=payload).add(message, "_store_message_fields")
        //         if message.channel_id.parent_channel_id:
        //             store.add(message.channel_id, ["message_count"])` —
        // `mail.tools.discuss.Store` has no Rust port yet.
        let message = match records_of_value(recs.env(), &message_value)? {
            Some(message) => message,
            None => recs.env().model("mail.message"),
        };
        let _ = message.recs("channel_id").await?.recs("parent_channel_id").await?;
        recs.call("_bus_send_attachment_ownership", &[message_value], &Object::new()).await?;
        todo!(
            "TODO(port): discuss_channel.py:1385 needs mail.tools.discuss::Store \
             (mail/tools/discuss.py is not ported)"
        )
    }
}

method! {
    /// `_bus_send_attachment_ownership(self, message)` (discuss_channel.py:1395).
    pub async fn _bus_send_attachment_ownership(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        p.done()?;
        let message = match records_of_value(recs.env(), &message_value)? {
            Some(message) => message,
            None => recs.env().model("mail.message"),
        };
        let attachment_ids = message.recs("attachment_ids").await?;
        if attachment_ids.is_empty() {
            return Ok(Ret::None);
        }
        let users = message.recs("author_id").await?.recs("user_ids").await?;
        let author_guest_id = message.recs("author_guest_id").await?;
        let mut any_internal = !author_guest_id.is_empty();
        for user in users.iter() {
            let is_public = ret_value(
                user.call("_is_public", &[], &Object::new()).await?,
                "res.users._is_public",
            )?
            .is_truthy();
            if !is_public {
                any_internal = true;
            }
        }
        if any_internal {
            // `for bus_channel in (message.author_guest_id or
            //                     message.author_id)._bus_channels():
            //         Store(bus_channel=bus_channel).add(message.attachment_ids,
            //                                            "_store_ownership_fields")`
            let persona = if !author_guest_id.is_empty() {
                author_guest_id
            } else {
                message.recs("author_id").await?
            };
            let _bus_channels = persona.call("_bus_channels", &[], &Object::new()).await?;
            todo!(
                "TODO(port): discuss_channel.py:1401 needs mail.tools.discuss::Store \
                 (mail/tools/discuss.py is not ported)"
            )
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_notify_by_web_push_prepare_payload(self, message,
    /// force_record_name=False)` (discuss_channel.py:1406).
    pub async fn _notify_by_web_push_prepare_payload(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let force_record_name: Value = p.get("force_record_name", Value::Bool(false))?;
        p.done()?;
        let payload_value = cx.call_super(recs, args, kwargs).await?;
        let Ret::Value(payload_value) = payload_value else {
            return Err(OdooError::internal(
                "_notify_by_web_push_prepare_payload did not return a payload dict",
            ));
        };
        let mut payload = Object::from_value(&payload_value)?;
        // `payload['options']['data']['action'] = 'mail.action_discuss'`
        let options = payload
            .entry("options".to_string())
            .or_insert_with(|| Value::Object(Object::new()));
        let Value::Object(options) = options else {
            return Err(OdooError::internal("KeyError: 'options' is not a dict"));
        };
        let data = options
            .entry("data".to_string())
            .or_insert_with(|| Value::Object(Object::new()));
        let Value::Object(data) = data else {
            return Err(OdooError::internal("KeyError: 'data' is not a dict"));
        };
        data.insert("action".to_string(), v!("mail.action_discuss"));
        let message = match records_of_value(recs.env(), &message_value)? {
            Some(message) => message,
            None => recs.env().model("mail.message"),
        };
        let mut record_name = if force_record_name.is_truthy() {
            force_record_name
        } else {
            message.get("record_name").await?
        };
        let author = message.recs("author_id").await?;
        let author = if author.is_empty() { message.recs("author_guest_id").await? } else { author };
        let author_name = author.get("name").await?;
        let channel_type = recs.get("channel_type").await?;
        if channel_type.as_str() == Some("chat") {
            payload.insert("title".to_string(), author_name);
        } else if channel_type.as_str() == Some("channel") {
            // Python: `payload['title'] = "#%s - %s" % (record_name, author.name)`
            payload.insert("title".to_string(), Value::from(format!("#{} - {}", record_name, author_name)));
        } else if channel_type.as_str() == Some("group") {
            if !record_name.is_truthy() {
                // `member_names = self.channel_member_ids.mapped(lambda m:
                //             m.partner_id.name if m.partner_id else m.guest_id.name)`
                let mut member_names: Vec<Value> = Vec::new();
                for member in recs.recs("channel_member_ids").await?.iter() {
                    let partner = member.recs("partner_id").await?;
                    let name = if partner.is_empty() {
                        member.recs("guest_id").await?.get("name").await?
                    } else {
                        partner.get("name").await?
                    };
                    member_names.push(name);
                }
                record_name = if member_names.len() > 1 {
                    let joined = member_names
                        .iter()
                        .take(member_names.len() - 1)
                        .map(Value::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    Value::from(format!("{} and {}", joined, member_names[member_names.len() - 1]))
                } else if let Some(first) = member_names.first() {
                    first.clone()
                } else {
                    v!("")
                };
            }
            // Python: `payload['title'] = "%s - %s" % (record_name, author.name)`
            payload.insert("title".to_string(), Value::from(format!("{} - {}", record_name, author_name)));
        } else {
            // Python: `payload['title'] = "#%s" % (record_name)`
            payload.insert("title".to_string(), Value::from(format!("#{}", record_name)));
        }
        Ok(Ret::Value(Value::Object(payload)))
    }
}

method! {
    /// `_notify_thread_by_web_push(self, message, recipients_data, **kwargs)`
    /// (discuss_channel.py:1424): only notify "web_push" recipients in discuss
    /// channels. exclude "inbox" recipients in discuss channels as inbox and
    /// web push can be mutually exclusive. the user can turn off the web push
    /// but receive notifs via inbox if they want to.
    pub async fn _notify_thread_by_web_push(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let _ = p.remaining(); // Python: **kwargs
        // `[r for r in recipients_data if r["notif"] == "web_push"]`
        let web_push_recipients: Vec<Value> = recipients_data
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter(|recipient| recipient.as_object().and_then(|r| r.get("notif")).map(|notif| notif.as_str() == Some("web_push")).unwrap_or(false))
            .cloned()
            .collect();
        let new_args = [message_value, Value::from_vec(web_push_recipients)];
        cx.call_super(recs, &new_args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_message_receive_bounce(self, email, partner)` (discuss_channel.py:1430):
    /// override bounce management to unsubscribe bouncing addresses.
    pub async fn _message_receive_bounce(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email: Value = p.get("email", Value::Null)?;
        let partner_value: Value = p.get("partner", Value::Null)?;
        p.done()?;
        let partner = match records_of_value(recs.env(), &partner_value)? {
            Some(partner) => partner,
            None => recs.env().model("res.partner"),
        };
        let limit = MAX_BOUNCE_LIMIT;
        let bouncing_partners = partner
            .filtered(|partner| {
                let partner = partner.clone();
                Box::pin(async move {
                    // `p.message_bounce >= self.MAX_BOUNCE_LIMIT`
                    let bounce = partner.get("message_bounce").await?.to_f64().unwrap_or(0.0);
                    Ok(bounce >= limit as f64)
                })
            })
            .await?;
        // `self._types_allowing_unfollow()` — the method of
        // discuss_channel.py:1882 (unit discuss_discuss_channel_3).
        let types = ret_value(
            recs.call("_types_allowing_unfollow", &[], &Object::new()).await?,
            "_types_allowing_unfollow",
        )?;
        recs.env()
            .model("discuss.channel.member")
            .search_fetch(
                &Value::from_vec([
                    Value::from_vec([v!("channel_id"), v!("in"), rec_ids_value(recs)?]),
                    Value::from_vec([v!("channel_id.channel_type"), v!("in"), types]),
                    Value::from_vec([v!("partner_id"), v!("in"), rec_ids_value(&bouncing_partners)?]),
                ]),
                None,
                0,
                None,
                None,
            )
            .await?
            .unlink()
            .await?;
        let new_args = [email, partner_value];
        cx.call_super(recs, &new_args, kwargs).await?;
        Ok(Ret::None)
    }
}
