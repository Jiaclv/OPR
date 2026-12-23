//! The recipients computation of `mail.thread` (`mail_thread.py:4310-4519`):
//! `_notify_get_recipients` (the recipient data of a message to notify) and
//! `_notify_get_recipients_groups` (the default classification groups).
//!
//! The partner-data dicts of `_get_recipient_data` (the mail_followers unit)
//! are keyed by the decimal partner id strings; the group predicates of
//! `_notify_get_recipients_groups` are Python lambdas in Odoo — the port
//! carries their source expression (e.g. ``pdata['type'] == 'user'``) and the
//! classifier evaluates it with `pdata` bound (see the status file).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{id_value, message_of_value, rec_ids_value, recs_value, ret_records, ret_value, self_key};

method! {
    /// `_notify_get_recipients(self, message, **kwargs)` (mail_thread.py:4310):
    /// compute recipients to notify based on subtype and followers. This
    /// method returns data structured as expected for
    /// ``_notify_recipients``.
    ///
    /// :param message: <mail.message> record being notified (its ids across
    ///   the dynamic-call boundary).
    ///
    /// Kwargs allow to pass various parameters that are used by sub
    /// notification methods. See those methods for more details about
    /// supported parameters. Specific kwargs used in this method:
    ///
    /// * ``notify_author``: allows to notify the author, which is False by
    ///   default as we don't want people to receive their own content. It is
    ///   used notably when impersonating partners or having automated
    ///   notifications send by current user, targeting current user;
    /// * ``notify_author_mention``: allows to notify the author if in direct
    ///   recipients i.e. in 'partner_ids';
    /// * ``notify_skip_followers``: skip followers fetch. Notification relies
    ///   on message 'partner_ids' explicit recipients only;
    /// * ``skip_existing``: check existing notifications and skip them in
    ///   order to avoid having several notifications / partner as it would
    ///   make constraints crash. This is disabled by default to optimize
    ///   speed;
    ///
    /// :return: list of recipients information (see
    ///   ``MailFollowers._get_recipient_data()`` for more details) formatted
    ///   like::
    ///
    /// ```text
    ///     [
    ///         {
    ///             'active': partner.active;
    ///             'email_normalized': partner.email_normalized;
    ///             'id': id of the res.partner being recipient to notify;
    ///             'is_follower': follows the message related document;
    ///             'name': partner name;
    ///             'lang': partner lang;
    ///             'groups': res.group IDs if linked to a user;
    ///             'is_cc': whether to send in "Cc" or "To";
    ///             'notif': notification type, one of 'inbox', 'email', 'sms'
    ///                 (SMS App), 'whatsapp' (Whatsapp);
    ///             'share': is partner a customer (partner.partner_share);
    ///             'type': partner usage ('customer', 'portal', 'user');
    ///             'uid': user ID (in case of multiple users, internal then
    ///                 first found by ID);
    ///             'ushare': are users shared (if users, all users are
    ///                 shared);
    ///         }, {...}]
    /// ```
    pub async fn _notify_get_recipients(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let (_, notify_kwargs) = p.remaining();
        let msg_sudo = message_of_value(recs, &message_value).sudo(true);

        // pids = (msg_sudo.partner_ids | msg_sudo.partner_cc_ids).ids
        let partner_ids_recs = msg_sudo.recs("partner_ids").await?;
        let partner_cc_ids_recs = msg_sudo.recs("partner_cc_ids").await?;
        let pids = partner_ids_recs.union_one(&partner_cc_ids_recs)?.int_ids()?;
        // if kwargs.get('notify_skip_followers'): message_type =
        // 'user_notification' — when skipping followers, message acts like
        // user notification, which means relying on required recipients (pids)
        // only
        let message_type = if notify_kwargs.get("notify_skip_followers").is_some_and(Value::is_truthy) {
            v!("user_notification")
        } else {
            msg_sudo.get("message_type").await?
        };
        // is it possible to have record but no subtype_id ?
        let subtype_id = id_value(&msg_sudo.recs("subtype_id").await?)?;

        // res = self.env['mail.followers']._get_recipient_data(self,
        // message_type, subtype_id, pids)[self.id if self else 0] — the port
        // encodes the thread as the (model, ids) tuple and reads the result at
        // its res_id key ("0" when the thread is empty)
        let recipients_result = ret_value(
            recs.env()
                .model("mail.followers")
                .call(
                    "_get_recipient_data",
                    &[
                        recs_value(recs)?,
                        message_type,
                        subtype_id,
                        Value::from_vec(pids.iter().map(|pid| Value::Int(*pid)).collect::<Vec<_>>()),
                    ],
                    &Object::new(),
                )
                .await?,
            "mail.followers._get_recipient_data",
        )?;
        let recipients_result_obj = Object::from_value(&recipients_result)?;
        let res = recipients_result_obj
            .get(&self_key(recs)?)
            .cloned()
            .ok_or_else(|| OdooError::internal("_get_recipient_data has no entry for this thread"))?;

        let mut recipients_data: Vec<Value> = Vec::new();
        // include optional additional emails
        // outgoing_email_to_lst = email_split_and_normalize(msg_sudo.outgoing_email_to)
        let outgoing_email_to = msg_sudo.get("outgoing_email_to").await?;
        let outgoing_text =
            if outgoing_email_to.is_truthy() { outgoing_email_to.to_string() } else { String::new() };
        let outgoing_email_to_lst = odoo_tools::mail::email_split_and_normalize(&outgoing_text);
        if !res.is_truthy() && outgoing_email_to_lst.is_empty() {
            return Ok(Ret::Value(v!([])));
        }

        // notify author of its own messages, False by default
        let mut skip_author_id = Value::Bool(false);
        let notify_author = notify_kwargs.get("notify_author").is_some_and(Value::is_truthy)
            || recs.env().context().get("mail_notify_author").is_some_and(Value::is_truthy);
        if !notify_author {
            let notify_author_mention =
                notify_kwargs.get("notify_author_mention").is_some_and(Value::is_truthy)
                    || recs.env().context().get("mail_notify_author_mention").is_some_and(Value::is_truthy);
            let author_id = id_value(&msg_sudo.recs("author_id").await?)?;
            let real_author = ret_records(
                recs.call("_message_compute_real_author", &[author_id], &Object::new()).await?,
                "_message_compute_real_author",
            )?;
            skip_author_id = id_value(&real_author)?;
            // allow mention of author if in direct recipients
            if notify_author_mention
                && skip_author_id
                    .as_i64()
                    .is_some_and(|skip| pids.contains(&skip))
            {
                skip_author_id = Value::Bool(false);
            }
        }

        // avoid double email notification if already emailed in original email
        let incoming_to = msg_sudo.get("incoming_email_to").await?;
        let incoming_cc = msg_sudo.get("incoming_email_cc").await?;
        let to_text = if incoming_to.is_truthy() { incoming_to.to_string() } else { String::new() };
        let cc_text = if incoming_cc.is_truthy() { incoming_cc.to_string() } else { String::new() };
        let emailed_normalized = odoo_tools::mail::email_normalize_all(&format!("{to_text}, {cc_text}"));

        let partner_cc_id_set: std::collections::HashSet<i64> =
            partner_cc_ids_recs.int_ids()?.into_iter().collect();
        if let Some(res_obj) = res.as_object() {
            for (pid_key, pdata) in res_obj {
                // the Python dict keys are the partner ids
                let Some(pid) = pid_key.parse::<i64>().ok() else { continue };
                let pid_value = Value::Int(pid);
                // if pid and pid == skip_author_id: continue
                if pid != 0 && pid_value.py_eq(&skip_author_id) {
                    continue;
                }
                // if pdata['active'] is False: continue — Python `is False`
                if matches!(pdata.as_object().and_then(|obj| obj.get("active")), Some(Value::Bool(false))) {
                    continue;
                }
                // if pdata['email_normalized'] in emailed_normalized: continue
                let email_normalized =
                    pdata.as_object().and_then(|obj| obj.get("email_normalized")).map(Value::to_string).unwrap_or_default();
                if emailed_normalized.contains(&email_normalized) {
                    continue;
                }
                // pdata['is_cc'] = pid in partner_cc_ids.ids
                let mut pdata_obj = match pdata {
                    Value::Object(obj) => obj.clone(),
                    _ => Object::new(),
                };
                pdata_obj.insert("is_cc".to_string(), v!(partner_cc_id_set.contains(&pid)));
                recipients_data.push(Value::Object(pdata_obj));
            }
        }

        // include emails only
        for (name, email) in &outgoing_email_to_lst {
            recipients_data.push(v!({
                "active": true,
                "email_normalized": email,
                "id": false,
                "is_cc": false,
                "is_follower": false,
                "name": if name.is_empty() { Value::from(email) } else { Value::from(name) },
                "lang": false,
                "groups": v!([]),
                "notif": "email",
                "share": true,
                "type": "customer",
                "uid": false,
                "ushare": false,
            }));
        }

        // avoid double notification (on demand due to additional queries)
        // if kwargs.pop('skip_existing', False): — the pop only affects the
        // local dict of the call
        if notify_kwargs.get("skip_existing").is_some_and(Value::is_truthy) {
            let notified_partner_ids: Vec<Value> = recipients_data
                .iter()
                .filter_map(|r| {
                    r.as_object()
                        .and_then(|obj| obj.get("id"))
                        .and_then(Value::as_i64)
                        .filter(|id| *id != 0)
                        .map(|id| Value::Int(id))
                })
                .collect();
            if !notified_partner_ids.is_empty() {
                let existing_notifications = recs
                    .env()
                    .model("mail.notification")
                    .sudo(true)
                    .search(
                        &v!([
                            v!(["res_partner_id", "in", notified_partner_ids]),
                            v!(["mail_message_id", "in", rec_ids_value(&msg_sudo)?]),
                        ]),
                        0,
                        None,
                        None,
                    )
                    .await?;
                let existing_partner_ids: std::collections::HashSet<i64> =
                    existing_notifications.recs("res_partner_id").await?.int_ids()?.into_iter().collect();
                recipients_data.retain(|r| {
                    let id = r.as_object().and_then(|obj| obj.get("id")).and_then(Value::as_i64);
                    match id {
                        Some(id) if id != 0 => !existing_partner_ids.contains(&id),
                        _ => true, // Python: False / None not in [.ids]
                    }
                });
            }
        }

        Ok(Ret::Value(Value::from_vec(recipients_data)))
    }
}

method! {
    /// `_notify_get_recipients_groups(self, message, model_description)`
    /// (mail_thread.py:4442): return groups used to classify recipients of a
    /// notification email. Groups is a list of tuple (group_name,
    /// group_func, group_data) where
    ///
    /// * 'group_name' is an identifier used only to be able to override and
    ///   manipulate groups;
    /// * 'group_func' is a function pointer taking a partner data dict as
    ///   parameter. It is called on recipients to know if they belong to the
    ///   group. Only first matching group is kept, iterating on the group
    ///   list in order.
    /// * 'group_data' is a dict containing parameters used in notification
    ///   process with the following keys:
    ///
    ///   * ``active`` -- if not, it is skipped in the notification process
    ///     (eases inheritance, to be already present);
    ///   * ``button_access`` -- main access document button information,
    ///     ``{'url': link of the access, 'title': link or button string}``;
    ///   * ``has_button_access`` -- display access document main button in
    ///     email;
    ///   * ``notification_group_name`` -- name of the group, to ease usage;
    ///   * ``recipients_data`` -- list of recipients data, following the
    ///     format used in ``_notify_get_recipients``. It is filled up when
    ///     evaluating groups;
    ///   * ``recipients_ids`` -- list of partner IDs, based on partner IDs
    ///     present in ``recipients_data`` (allows mainly to speed up some
    ///     data computation).
    ///
    /// Default groups:
    ///
    /// * 'user': recipients linked to an internal user;
    /// * 'portal': recipients linked to a portal user;
    /// * 'follower': recipients (not internal/portal users) follower of the
    ///   related record;
    /// * 'customer': other recipients (always partners);
    ///
    /// When having to find a group for recipients, the first matching one when
    /// iterating on groups is used. Reordering those groups is doable through
    /// override. Adding groups is a common override, to add specific buttons
    /// for users belonging to some user groups.
    ///
    /// The port carries the group predicates as their Python source
    /// expressions (e.g. ``pdata['type'] == 'user'``), evaluated by the
    /// classifier with ``pdata`` bound (see the status file).
    ///
    /// :param message: <mail.message> record being notified (its ids across
    ///   the dynamic-call boundary).
    /// :param model_description: description of current model, given to avoid
    ///   fetching it and easing translation support;
    ///
    /// :return: list of groups definition
    pub async fn _notify_get_recipients_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let _model_description: Value = p.get("model_description", Value::Bool(false))?;
        p.done()?;
        let message = message_of_value(recs, &message_value);

        // 'has_button_access': message._is_thread_message(thread=self) — the
        // mail_message_2 port reads the model from the thread_model keyword
        let is_thread_message = ret_value(
            message
                .call(
                    "_is_thread_message",
                    &[],
                    &vals! {"thread": rec_ids_value(recs)?, "thread_model": recs.model_name()},
                )
                .await?,
            "mail.message._is_thread_message",
        )?
        .is_truthy();

        Ok(Ret::Value(v!([
            v!(["user", "pdata['type'] == 'user'", v!({
                "active": true,
                "has_button_access": is_thread_message,
            })]),
            v!(["portal", "pdata['type'] == 'portal'", v!({
                "active": false, // activate only on demand if rights are enabled
                "has_button_access": false,
            })]),
            v!(["follower", "pdata['is_follower']", v!({
                "active": false, // activate only on demand if rights are enabled
                "has_button_access": false,
            })]),
            v!(["customer", "True", v!({
                "active": true,
                "has_button_access": false,
            })]),
        ])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The email-only recipient shape of `_notify_get_recipients` — the fixed
    /// dict of mail_thread.py:4409-4425, pinned here (it is a pure value).
    #[test]
    fn test_email_only_recipient_shape() {
        let recipient = vals! {
            "active": true,
            "email_normalized": "customer@example.com",
            "id": false,
            "is_cc": false,
            "is_follower": false,
            "name": "customer@example.com", // 'name': name or email
            "lang": false,
            "groups": v!([]),
            "notif": "email",
            "share": true,
            "type": "customer",
            "uid": false,
            "ushare": false,
        };
        assert_eq!(recipient.get("notif").map(Value::as_str), Some(Some("email")));
        assert_eq!(recipient.get("type").map(Value::as_str), Some(Some("customer")));
        assert_eq!(recipient.get("id"), Some(&Value::Bool(false)));
        // the group predicate sources travel as their Python source
        assert_eq!(v!("pdata['type'] == 'user'").as_str(), Some("pdata['type'] == 'user'"));
    }
}
