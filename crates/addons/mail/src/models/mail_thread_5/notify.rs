//! The notification recipients machinery of `mail.thread`
//! (`mail_thread.py:4521-4795`): the recipients groups
//! (`_notify_get_recipients_groups_fillup`, `_notify_get_recipients_classify`,
//! `_notify_get_recipients_for_extra_notifications`), the action links
//! (`_notify_get_action_link`, `_encode_link`, `_get_action_link_params`) and
//! the out-of-office answers (`_notify_thread_with_out_of_office` and its
//! additional-users helper).
//!
//! The recipients groups of `_notify_get_recipients_groups`
//! (mail_thread.py:4442, unit mail-mdl-mail_thread_4) are
//! `(group_name, group_func, group_data)` triples whose `group_func` is a
//! Python callable. A callable cannot cross the `Value` boundary of a dynamic
//! call: the port carries the four default predicates as their own name
//! (`"user"`, `"portal"`, `"follower"`, `"customer"`, see [`GroupFunc`]), and
//! recordsets inside the dicts travel as ids (contract §13/§14).

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{
    db_id, domain_value, id_or_false, message_of, or_value, py_records_eq, rec_ids_value, ret_records, ret_value,
    url_encode_sorted, value_in,
};

method! {
    /// `_notify_get_recipients_groups_fillup(self, groups, message,
    /// model_description)` (mail_thread.py:4521): iterate on recipients
    /// groups (see '_notify_get_recipients_groups') and fill up the result
    /// with default values, allowing to compute links or titles once.
    ///
    /// :param list groups: recipients groups;
    /// :param str model_description: description of current model, given to
    ///   avoid fetching it and easing translation support;
    ///
    /// :return: updated groups;
    pub async fn _notify_get_recipients_groups_fillup(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let groups_value: Value = p.get("groups", Value::Null)?;
        let message_value: Value = p.get("message", Value::Null)?;
        let model_description: Option<String> = p.opt("model_description")?;
        p.done()?;
        let mut groups = groups_of_value(&groups_value)?;
        let message = message_of(recs, &message_value);

        let access_link_value = ret_value(
            recs
                .call(
                    "_notify_get_action_link",
                    &[v!("view")],
                    &vals! {
                        "model": message.get("model").await?,
                        "res_id": message.get("res_id").await?,
                    },
                )
                .await?,
            "_notify_get_action_link",
        )?;
        let view_title = match &model_description {
            Some(description) => format!("View {description}"),
            None => "View".to_string(),
        };
        let is_thread_message = ret_value(
            message
                .call("_is_thread_message", &[], &vals! {"thread": rec_ids_value(recs)?})
                .await?,
            "mail.message._is_thread_message",
        )?;

        // fill group_data with default_values if they are not complete
        for group in groups.iter_mut() {
            setdefault(&mut group.data, "active", v!(true));
            setdefault(&mut group.data, "has_button_access", is_thread_message.clone());
            setdefault(&mut group.data, "notification_group_name", Value::from(group.name.as_str()));
            setdefault(&mut group.data, "recipients_data", v!([]));
            setdefault(&mut group.data, "recipients_emails", v!([]));
            setdefault(&mut group.data, "recipients_ids", v!([]));
            setdefault(&mut group.data, "recipients_cc_ids", v!([]));
            // `group_button_access = group_data.setdefault('button_access', {})`
            let mut button_access = match group.data.get_mut("button_access") {
                Some(value @ Value::Object(_)) => Object::from_value(value)?,
                _ => Object::new(),
            };
            setdefault(&mut button_access, "url", access_link_value.clone());
            setdefault(&mut button_access, "title", Value::from(view_title.as_str()));
            group.data.insert("button_access".to_string(), Value::Object(button_access));
        }

        Ok(Ret::Value(groups_to_value(&groups)))
    }
}

method! {
    /// `_notify_get_recipients_classify(self, message, recipients_data,
    /// model_description)` (mail_thread.py:4556): classify recipients to be
    /// notified of a message in groups to have specific rendering depending
    /// on their group. For example users could have access to buttons
    /// customers should not have in their emails. Module-specific grouping
    /// should be done by overriding ``_notify_get_recipients_groups`` method
    /// defined here-under.
    ///
    /// :param record message: <mail.message> record being notified;
    /// :param list recipients_data: list of recipients data based on
    ///   <res.partner> records formatted like a list of dicts containing
    ///   information. See ``MailThread._notify_get_recipients()``;
    /// :param str model_description: description of current model, given to
    ///   avoid fetching it and easing translation support;
    ///
    /// :return: list of groups (see '_notify_get_recipients_groups') with
    ///   'recipients' key filled with matching partners.
    pub async fn _notify_get_recipients_classify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let model_description: Value = p.get("model_description", Value::Bool(false))?;
        p.done()?;
        let groups_value = ret_value(
            recs
                .call("_notify_get_recipients_groups", &[message_value.clone(), model_description.clone()], &Object::new())
                .await?,
            "_notify_get_recipients_groups",
        )?;
        let groups_value = ret_value(
            recs
                .call(
                    "_notify_get_recipients_groups_fillup",
                    &[groups_value, message_value, model_description],
                    &Object::new(),
                )
                .await?,
            "_notify_get_recipients_groups_fillup",
        )?;
        let mut groups = groups_of_value(&groups_value)?;

        // sanitize groups
        for group in &groups {
            if group.data.contains_key("actions") {
                log::warn!(target: "odoo.addons.mail.models.mail_thread", "Invalid usage of actions in notification groups");
            }
        }

        // classify recipients in each group
        for recipient_value in recipients_data.as_slice().unwrap_or_default().to_vec() {
            let recipient = Object::from_value(&recipient_value)?;
            for group in groups.iter_mut() {
                let func = GroupFunc::of_value(&group.func)?;
                let active = group.data.get("active").is_some_and(Value::is_truthy);
                if active && func.matches(&recipient) {
                    push_to_key(&mut group.data, "recipients_data", recipient_value.clone());
                    // Python: `if recipient_data['id']:`
                    let id = recipient.get("id").cloned().unwrap_or(Value::Bool(false));
                    if id.is_truthy() {
                        // Python: `if recipient_data.get('is_cc'):`
                        if recipient.get("is_cc").is_some_and(Value::is_truthy) {
                            push_to_key(&mut group.data, "recipients_cc_ids", id);
                        } else {
                            push_to_key(&mut group.data, "recipients_ids", id);
                        }
                    } else if recipient.get("email_normalized").is_some_and(Value::is_truthy) {
                        push_to_key(
                            &mut group.data,
                            "recipients_emails",
                            recipient.get("email_normalized").cloned().unwrap_or(Value::Bool(false)),
                        );
                    }
                    break;
                }
            }
        }

        // filter out groups without recipients
        let classified = groups
            .into_iter()
            .filter(|group| {
                group.data.get("recipients_data").and_then(Value::as_slice).is_some_and(|items| !items.is_empty())
            })
            .map(|group| Value::Object(group.data))
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(classified)))
    }
}

/// One of the four default recipients-group predicates of
/// `_notify_get_recipients_groups` (mail_thread.py:4489-4518). The Python
/// lambdas travel as their own group name through the `Value` boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupFunc {
    /// `lambda pdata: pdata['type'] == 'user'`
    UserType,
    /// `lambda pdata: pdata['type'] == 'portal'`
    PortalType,
    /// `lambda pdata: pdata['is_follower']`
    IsFollower,
    /// `lambda pdata: True`
    Any,
}

impl GroupFunc {
    /// Read the predicate token a group carries.
    pub(crate) fn of_value(value: &Value) -> OdooResult<GroupFunc> {
        match value.as_str() {
            Some("user") => Ok(GroupFunc::UserType),
            Some("portal") => Ok(GroupFunc::PortalType),
            Some("follower") => Ok(GroupFunc::IsFollower),
            Some("customer") => Ok(GroupFunc::Any),
            _ => Err(OdooError::internal(format!(
                "the group func {} cannot cross the dynamic-call boundary: the four default predicates travel as their group name (user/portal/follower/customer)",
                value.py_repr()
            ))),
        }
    }

    /// `group_func(recipient_data)`: whether the recipient belongs to the group.
    pub(crate) fn matches(&self, recipient: &Object) -> bool {
        match self {
            GroupFunc::UserType => recipient.get("type").and_then(Value::as_str) == Some("user"),
            GroupFunc::PortalType => recipient.get("type").and_then(Value::as_str) == Some("portal"),
            GroupFunc::IsFollower => recipient.get("is_follower").is_some_and(Value::is_truthy),
            GroupFunc::Any => true,
        }
    }
}

/// One `(group_name, group_func, group_data)` recipients group.
#[derive(Debug, Clone)]
pub(crate) struct Group {
    pub name: String,
    /// The predicate token (see [`GroupFunc`]).
    pub func: Value,
    pub data: Object,
}

/// The groups a `Value` carries (a list of `[name, func, data]` triples).
pub(crate) fn groups_of_value(value: &Value) -> OdooResult<Vec<Group>> {
    let mut groups = Vec::new();
    for item in value.as_slice().unwrap_or_default().to_vec() {
        let items = item
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("a recipients group should be a [name, func, data] triple"))?;
        if items.len() != 3 {
            return Err(OdooError::internal(
                "a recipients group should contain 3 elements: group_name, group_func, group_data",
            ));
        }
        let name = items[0].to_string();
        groups.push(Group { name, func: items[1].clone(), data: Object::from_value(&items[2])? });
    }
    Ok(groups)
}

/// The groups as the `Value` a registered method returns.
pub(crate) fn groups_to_value(groups: &[Group]) -> Value {
    Value::from_vec(
        groups
            .iter()
            .map(|group| {
                Value::from_vec([
                    Value::from(group.name.as_str()),
                    group.func.clone(),
                    Value::Object(group.data.clone()),
                ])
            })
            .collect::<Vec<_>>(),
    )
}

/// `dict.setdefault(key, default)` on an `Object`.
pub(crate) fn setdefault(object: &mut Object, key: &str, default: Value) -> Value {
    if let Some(existing) = object.get(key) {
        return existing.clone();
    }
    object.insert(key.to_string(), default.clone());
    default
}

/// `a_list.append(value)` on a key of an `Object` (the list is created when
/// missing, like `setdefault(key, [])` + `append`).
pub(crate) fn push_to_key(object: &mut Object, key: &str, value: Value) {
    let mut items = object.get(key).and_then(Value::as_slice).unwrap_or_default().to_vec();
    items.push(value);
    object.insert(key.to_string(), Value::from_vec(items));
}

method! {
    /// `_notify_get_recipients_for_extra_notifications(self, message,
    /// recipients_data)` (mail_thread.py:4614): never send to author and to
    /// people outside Odoo (email) except comments.
    pub async fn _notify_get_recipients_for_extra_notifications(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        p.done()?;
        let message = message_of(recs, &message_value);
        let subtype_id = id_or_false(&message.recs("subtype_id").await?)?;
        let important_notification = ret_value(
            recs
                .env()
                .model("ir.model.data")
                .call("_xmlid_to_res_id", &[v!("mail.mt_important_notification")], &Object::new())
                .await?,
            "ir.model.data._xmlid_to_res_id",
        )?;

        let mut notif_pids: Vec<Value> = Vec::new();
        let mut notif_pids_notinbox: Vec<Value> = Vec::new();
        for recipient_value in recipients_data.as_slice().unwrap_or_default().to_vec() {
            let recipient = Object::from_value(&recipient_value)?;
            // Python: `for recipient in (r for r in recipients_data if r['active'] and r['id'])`
            let active = recipient.get("active").is_some_and(Value::is_truthy);
            let id = recipient.get("id").cloned().unwrap_or(Value::Bool(false));
            if !active || !id.is_truthy() {
                continue;
            }
            notif_pids.push(id.clone());
            // `recipient["notif"] != "inbox" and message.subtype_id.id != _xmlid_to_res_id(...)`
            let not_inbox = recipient.get("notif").map(|notif| !notif.py_eq(&v!("inbox"))).unwrap_or(true);
            let not_important = !subtype_id.py_eq(&important_notification);
            if not_inbox && not_important {
                notif_pids_notinbox.push(id);
            }
        }
        if notif_pids.is_empty() {
            return Ok(Ret::Value(v!([])));
        }

        let message_sudo = message.sudo(true);
        let msg_type = message_sudo.get("message_type").await?.to_string();
        let author_ids = vec![id_or_false(&message_sudo.recs("author_id").await?)?];
        if msg_type == "comment" || msg_type == "whatsapp_message" {
            // Python: `set(notif_pids) - set(author_ids)` (the port keeps the
            // insertion order, Python sets are unordered)
            return Ok(Ret::Value(Value::from_vec(
                notif_pids.into_iter().filter(|pid| !value_in(&author_ids, pid)).collect::<Vec<_>>(),
            )));
        } else if ["notification", "user_notification", "email", "tracking"].contains(&msg_type.as_str()) {
            return Ok(Ret::Value(Value::from_vec(
                notif_pids
                    .into_iter()
                    .filter(|pid| !value_in(&author_ids, pid) && !value_in(&notif_pids_notinbox, pid))
                    .collect::<Vec<_>>(),
            )));
        }
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_notify_get_action_link(self, link_type, model=False, res_id=False,
    /// **kwargs)` (mail_thread.py:4635): prepare link to an action: view
    /// document, follow document, ...
    pub async fn _notify_get_action_link(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let link_type: String = p.get("link_type", String::new())?;
        let model: Value = p.get("model", Value::Bool(false))?;
        let res_id: Value = p.get("res_id", Value::Bool(false))?;
        let (_rest_args, rest_kwargs) = p.remaining();
        // the kwargs of `_get_action_link_params`: the named parameters of this
        // call plus the forwarded `**kwargs`
        let mut call_kwargs = rest_kwargs.clone();
        call_kwargs.insert("model".to_string(), model.clone());
        call_kwargs.insert("res_id".to_string(), res_id.clone());
        let params_value = ret_value(
            recs.call("_get_action_link_params", &[v!(link_type.clone())], &call_kwargs).await?,
            "_get_action_link_params",
        )?;
        let mut params = Object::from_value(&params_value)?;

        let base_link = match link_type.as_str() {
            "view" | "unfollow" => format!("/mail/{link_type}"),
            // Python: `'%s' % kwargs.get('controller')`
            "controller" => rest_kwargs.get("controller").map(Value::to_string).unwrap_or_else(|| "None".to_string()),
            other => {
                return Err(OdooError::internal(format!("Invalid notification link type {other}")));
            }
        };

        if link_type != "view" {
            let token = ret_value(
                recs
                    .call("_encode_link", &[v!(base_link.clone()), Value::Object(params.clone())], &Object::new())
                    .await?,
                "_encode_link",
            )?;
            params.insert("token".to_string(), token);
        }

        let mut link = format!("{base_link}?{}", url_encode_sorted(&params));
        if !recs.is_empty() {
            link = format!("{}{link}", recs.at(0)?.get_base_url().await?);
        }
        Ok(Ret::Value(Value::from(link)))
    }
}

method! {
    /// `_encode_link(self, base_link, params)` (mail_thread.py:4768),
    /// `@api.model`: the HMAC token of a notification link.
    pub async fn _encode_link(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_link: String = p.get("base_link", String::new())?;
        let params: Object = Object::from_value(&p.get("params", Value::Null)?)?;
        p.done()?;
        let secret = ret_value(
            recs
                .env()
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("database.secret")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?
        .to_string();
        // Python: `' '.join('%s=%s' % (key, params[key]) for key in sorted(params))`
        let mut keys: Vec<&String> = params.keys().collect();
        keys.sort();
        let token = format!(
            "{base_link}?{}",
            keys.iter()
                .map(|key| format!("{}={}", key, params.get(key.as_str()).map(Value::to_string).unwrap_or_default()))
                .collect::<Vec<_>>()
                .join(" ")
        );
        Ok(Ret::Value(Value::from(hmac_sha1_hex(&secret, &token)?)))
    }
}

/// `hmac.new(secret.encode('utf-8'), token.encode('utf-8'), hashlib.sha1)
/// .hexdigest()` (mail_thread.py:4772). Neither `sha1` nor `hmac` is in this
/// unit's dependency list (`odoo-tools` uses them transitively but exposes no
/// raw HMAC), so the token computation is an honest gap until the
/// integrator adds the two crates to the mail addon.
fn hmac_sha1_hex(secret: &str, token: &str) -> OdooResult<String> {
    let _ = (secret, token);
    todo!("TODO(port): mail_thread.py:4772 needs hmac.new(secret, token, hashlib.sha1).hexdigest() (add the sha1+hmac crates to the mail addon dependencies)")
}

method! {
    /// `_get_action_link_params(self, link_type, model=False, res_id=False,
    /// **kwargs)` (mail_thread.py:4775): parameters management for
    /// '_notify_get_action_link'.
    pub async fn _get_action_link_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let link_type: String = p.get("link_type", String::new())?;
        let model: Value = p.get("model", Value::Bool(false))?;
        let res_id: Value = p.get("res_id", Value::Bool(false))?;
        let (_rest_args, rest_kwargs) = p.remaining();
        p.done()?;

        let mut params = vals! {
            "model": or_value(&model, if recs.is_empty() { Value::Bool(false) } else { v!(recs.model_name()) }),
            "res_id": or_value(
                &res_id,
                match recs.ids().first() {
                    Some(id) => Value::Int(db_id(id)?),
                    None => Value::Bool(false),
                },
            ),
        };
        // keep only accepted parameters:
        // - action (deprecated), token (assign), access_token (view)
        // - auth_signup: auth_signup_token and auth_login
        // - portal: pid, hash
        const ACCEPTED: [&str; 7] =
            ["action", "token", "access_token", "auth_signup_token", "auth_login", "pid", "hash"];
        for (key, value) in &rest_kwargs {
            if ACCEPTED.contains(&key.as_str()) {
                params.insert(key.clone(), value.clone());
            }
        }
        if link_type == "controller" {
            params.shift_remove("model");
        } else if !["view", "assign", "follow", "unfollow"].contains(&link_type.as_str()) {
            return Ok(Ret::Value(Value::Object(Object::new())));
        }
        Ok(Ret::Value(Value::Object(params)))
    }
}

method! {
    /// `_notify_thread_with_out_of_office(self, message, recipients_data,
    /// **kwargs)` (mail_thread.py:4657): out-of-office automated answer at
    /// posting time.
    pub async fn _notify_thread_with_out_of_office(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let _ = p.remaining();
        p.done()?;
        let message = message_of(recs, &message_value);
        let mut ooo_messages = recs.env().model("mail.message");
        // limit OOO generation to incoming emails on valid threads
        if recs.is_empty() || recs.class().meta.transient {
            return Ok(Ret::Records(ooo_messages));
        }
        let message_type = message.get("message_type").await?.to_string();
        if message_type != "comment" && message_type != "email" {
            return Ok(Ret::Records(ooo_messages));
        }

        // message author to notify is either a valid partner, either an email
        // only (e.g. mail gateway, portal with token)
        let author_id = id_or_false(&message.recs("author_id").await?)?;
        let recipient = ret_records(
            recs.call("_message_compute_real_author", &[author_id], &Object::new()).await?,
            recs,
            "_message_compute_real_author",
        )?
        .sudo(true);
        let email_to = if recipient.is_empty() { message.get("email_from").await? } else { Value::Bool(false) };
        if recipient.is_empty() && !email_to.is_truthy() {
            return Ok(Ret::Records(ooo_messages));
        }

        // extract internal users being notified to check their OOO status
        // done manually (not when computing recipients data) as it would be costly
        // and difficult with potential inheritance (calendar, ...)
        let pids = message
            .recs("partner_ids")
            .await?
            .union_one(&message.recs("partner_cc_ids").await?)?
            .ids()
            .iter()
            .filter_map(|id| id.as_i64())
            .collect::<Vec<_>>();
        let recipient_ids = recipient.ids().iter().filter_map(|id| id.as_i64()).collect::<Vec<_>>();
        let mut internal_uids: Vec<i64> = Vec::new();
        for recipient_value in recipients_data.as_slice().unwrap_or_default().to_vec() {
            let data = Object::from_value(&recipient_value)?;
            let id = data.get("id").and_then(Value::as_i64);
            let uid = data.get("uid").and_then(Value::as_i64);
            let internal = data.get("active").is_some_and(Value::is_truthy)
                && id.is_some_and(|id| pids.contains(&id))
                && id.is_some_and(|id| !recipient_ids.contains(&id)) // don't OOO myself
                && uid.is_some_and(|uid| uid != 0)
                && !data.get("share").is_some_and(Value::is_truthy);
            if internal {
                internal_uids.push(uid.expect("checked above"));
            }
        }
        let additional_users_su = ret_records(
            recs
                .call(
                    "_notify_thread_with_out_of_office_get_additional_users",
                    &[message_value.clone(), recipients_data.clone(), rec_ids_value(&recipient)?],
                    &Object::new(),
                )
                .await?,
            &recs.env().model("res.users"),
            "_notify_thread_with_out_of_office_get_additional_users",
        )?;
        let users_to_check = recs
            .env()
            .model("res.users")
            .sudo(true)
            .browse(internal_uids.into_iter().map(Id::Db).collect::<Vec<_>>())
            .union_one(&additional_users_su)?;
        let mut ooo_users = recs.env().model("res.users").sudo(true);
        if !users_to_check.is_empty() {
            users_to_check.fetch(Some(&["is_out_of_office", "out_of_office_message"])).await?;
            ooo_users = users_to_check
                .filtered(|user| {
                    Box::pin(async move {
                        Ok(user.get("is_out_of_office").await?.is_truthy()
                            && !odoo_tools::mail::is_html_empty(user.get("out_of_office_message").await?.as_str()))
                    })
                })
                .await?;
        }
        if ooo_users.is_empty() {
            return Ok(Ret::Records(ooo_messages));
        }

        // limit number of real author / recipient exchanges to 1 every 4 days
        let base_domain = Domain::condition(
            "author_id",
            "in",
            CondValue::from_value(rec_ids_value(&ooo_users.mapped_recs("partner_id").await?)?),
        )
        .and_(Domain::condition("message_type", "=", CondValue::from_value("out_of_office")))
        .and_(Domain::condition("date", ">=", CondValue::from_value("-4d")));

        let partner_domain = if recipient.is_empty() {
            Domain::false_()
        } else {
            Domain::condition("partner_ids", "in", CondValue::from_value(rec_ids_value(&recipient)?))
        };
        let email_domain = if email_to.is_truthy() {
            Domain::condition("outgoing_email_to", "=", CondValue::from_value(email_to.clone()))
        } else {
            Domain::false_()
        };
        let final_domain = base_domain.and_(partner_domain.or_(email_domain));
        let sent_su =
            recs.env().model("mail.message").sudo(true).search(&domain_value(&final_domain), 0, None, None).await?;
        let already_mailed = sent_su.mapped_recs("author_id").await?;

        // finally send OOO messages
        let original_subject = message.get("subject").await?;
        let mt_comment = recs
            .env()
            .ref_("mail.mt_comment", true)
            .await?
            .ok_or_else(|| OdooError::internal("External ID not found in the system: mail.mt_comment"))?;
        let subtype_id = id_or_false(&mt_comment)?; // TDE check: note ? but what about portal / internal ?
        for user in ooo_users
            .filtered(|user| {
                let already_mailed = already_mailed.clone();
                Box::pin(async move { Ok(!id_in(&already_mailed, &user.recs("partner_id").await?)) })
            })
            .await?
            .iter()
        {
            // Python: `'is_html_empty': is_html_empty` passes the function
            // into the qweb context; a callable cannot cross the `Value`
            // boundary and the shipped template does not read it, so the key
            // stays out.
            let values = vals! {
                "out_of_office_message": user.get("out_of_office_message").await?,
                "replied_body": message.get("body").await?,
                "signature": user.get("signature").await?,
            };
            let body = ret_value(
                recs
                    .env()
                    .model("ir.qweb")
                    .call(
                        "_render",
                        &[v!("mail.message_notification_out_of_office"), Value::Object(values)],
                        &vals! {"minimal_qcontext": true, "raise_if_not_found": false},
                    )
                    .await?,
                "ir.qweb._render",
            )?;
            // Python: `_('Auto: %(subject)s', subject=(original_subject or self.display_name))`
            let subject = format!("Auto: {}", or_value(&original_subject, recs.get("display_name").await?));
            let posted = ret_records(
                recs
                    .call(
                        "message_post",
                        &[],
                        &vals! {
                            "author_id": id_or_false(&user.recs("partner_id").await?)?,
                            "body": body,
                            "email_from": user.get("email_formatted").await?,
                            "mail_headers": vals! {
                                "Auto-Submitted": "auto-replied",
                                // avoid out-of-office (and other automated) replies from MS Exchange
                                "X-Auto-Response-Suppress": "All",
                            },
                            // do not use 'auto_comment', like acknowledgements, notably to ease finding them / avoid repetitions
                            "message_type": "out_of_office",
                            // as current user could be the one receiving the OOO message
                            "notify_author": true,
                            "notify_skip_followers": true,
                            "outgoing_email_to": email_to.clone(),
                            "partner_ids": Value::from_vec(recipient.ids().iter().filter_map(|id| id.as_i64()).map(Value::Int).collect::<Vec<_>>()),
                            "subject": subject,
                            "subtype_id": subtype_id.clone(),
                        },
                    )
                    .await?,
                &ooo_messages,
                "message_post",
            )?;
            ooo_messages = ooo_messages.concat_one(&posted)?;
        }
        Ok(Ret::Records(ooo_messages))
    }
}

/// `record in recordset`: whether the record's id is in the recordset.
fn id_in(recordset: &Records, record: &Records) -> bool {
    let Some(id) = record.ids().first().and_then(|id| id.as_i64()) else {
        return false;
    };
    recordset.ids().iter().any(|other| other.as_i64() == Some(id))
}

method! {
    /// `_notify_thread_with_out_of_office_get_additional_users(self, message,
    /// recipients_data, ooo_author)` (mail_thread.py:4746): fetch additional
    /// users which should send their OOO message. This includes users that
    /// are not directly pinged by message but are important for functional
    /// flows:
    ///
    ///   - record responsible
    ///   - parent message author (if internal user)
    pub async fn _notify_thread_with_out_of_office_get_additional_users(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let recipients_data: Value = p.get("recipients_data", Value::Null)?;
        let ooo_author_value: Value = p.get("ooo_author", Value::Null)?;
        p.done()?;
        let message = message_of(recs, &message_value).sudo(true);
        let partner_model = recs.env().model("res.partner").sudo(true);
        let ooo_author = partner_model.browse(super::shared::db_ids_of_value(&ooo_author_value));
        let pids: Vec<i64> = recipients_data
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|value| value.get("id").and_then(Value::as_i64))
            .collect();
        let mut additional_users_su = recs.env().model("res.users").sudo(true);
        if !recs.is_empty() && recs.contains_field("user_id") {
            let filtered = recs
                .recs("user_id")
                .await?
                .sudo(true)
                .filtered(|user| {
                    let ooo_author = ooo_author.clone();
                    Box::pin(async move { Ok(!py_records_eq(&user.recs("partner_id").await?, &ooo_author)) })
                })
                .await?;
            additional_users_su = additional_users_su.concat_one(&filtered)?;
        }

        // sudo: parent access not always granted e.g. portal
        let parent_msg = message.recs("parent_id").await?;
        let parent_msg_author = parent_msg.recs("author_id").await?;
        let parent_author = if parent_msg_author.get("active").await?.is_truthy() {
            parent_msg_author.clone()
        } else {
            partner_model.clone()
        };
        if !parent_author.is_empty()
            && !parent_author.ids().iter().filter_map(|id| id.as_i64()).any(|id| pids.contains(&id))
            && !py_records_eq(&parent_author, &ooo_author)
            && !parent_msg_author.get("partner_share").await?.is_truthy()
        {
            additional_users_su = additional_users_su.union_one(&parent_msg_author.recs("main_user_id").await?)?;
        }
        Ok(Ret::Records(additional_users_su))
    }
}

method! {
    /// `_get_model_description(self, model_name)` (mail_thread.py:4797),
    /// `@api.model`: the display name of the model, translated in the context
    /// lang (one query for the display name).
    pub async fn _get_model_description(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: Value = p.get("model_name", Value::Bool(false))?;
        p.done()?;
        if !model_name.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        if !recs.env().context().contains_key("lang") {
            return Err(OdooError::internal("At this point lang should be correctly set"));
        }
        let ir_model = ret_records(
            recs.env().model("ir.model").call("_get", &[model_name], &Object::new()).await?,
            &recs.env().model("ir.model"),
            "ir.model._get",
        )?;
        Ok(Ret::Value(ir_model.get("display_name").await?))
    }
}
