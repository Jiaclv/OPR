//! The message helpers of `mail.thread` (`mail_thread.py:3043-3273`): the
//! batch note logging (`_message_log_batch`), the pinning of messages, and
//! the low-level author / parent / subject / message-creation computations
//! the posting flows use.
//!
//! The conventions of the mail-mdl-mail_thread_2 unit apply: the recordsets
//! Python passes through the dynamic calls travel as ids (`message` is
//! `mail.message`, the partner ids as ints) and the dict reads keyed by
//! record id use the decimal id strings.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

use super::shared::{db_id, db_ids_of_value, dict_get, id_value, ret_records, ret_value};
use super::textwrap::shorten;

/// `datetime.datetime.min` (mail_thread.py:3220): the fallback of the parent
/// ordering key.
fn datetime_min() -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(1, 1, 1)
        .expect("datetime.min year")
        .and_hms_opt(0, 0, 0)
        .expect("datetime.min time")
}

method! {
    /// `_message_log_batch(self, bodies, subject=False, author_id=None,
    /// email_from=None, message_type='notification', partner_ids=False,
    /// attachment_ids=False, tracking_values=False, **kwargs)`
    /// (mail_thread.py:3043): shortcut allowing to post notes on a batch of
    /// documents. It does not perform any notification and pre-computes some
    /// values to have a short code as optimized as possible. This method is
    /// private as it does not check access rights and perform the message
    /// creation as sudo to speedup the log process. This method should be
    /// called within methods where access rights are already granted to avoid
    /// privilege escalation.
    ///
    /// :param bodies: dict {record_id: body}
    /// :param dict partner_ids: a per-record dict of optional partners, not
    ///   used in any notification mechanism. This is mainly used to link a
    ///   log to a specific customer like SMS or WhatsApp log;
    /// :param dict attachment_ids: a per-record dict of valid
    ///   'attachment_ids' command;
    /// :param dict tracking_values: a per-record dict of well formed
    ///   tracking_values;
    /// :return: created messages (as sudo)
    pub async fn _message_log_batch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(bodies_value): Option<Value> = p.opt("bodies")? else {
            return Err(OdooError::internal(
                "_message_log_batch() missing 1 required positional argument: 'bodies'",
            ));
        };
        let subject: Value = p.get("subject", Value::Bool(false))?;
        let author_id: Option<Value> = p.opt("author_id")?;
        let email_from: Option<Value> = p.opt("email_from")?;
        let message_type: String = p.get("message_type", "notification".to_string())?;
        let partner_ids: Value = p.get("partner_ids", Value::Bool(false))?;
        let attachment_ids: Value = p.get("attachment_ids", Value::Bool(false))?;
        let tracking_values: Value = p.get("tracking_values", Value::Bool(false))?;
        // **kwargs
        let (_, extra_kwargs) = p.remaining();
        let bodies = Object::from_value(&bodies_value)?;

        // protect against side-effect prone usage
        if attachment_ids.is_truthy() && !matches!(attachment_ids, Value::Object(_)) {
            return Err(OdooError::internal(
                "Batch log cannot support attachments that is not a per-document dict",
            ));
        }
        if partner_ids.is_truthy() && !matches!(partner_ids, Value::Object(_)) {
            return Err(OdooError::internal(
                "Batch log cannot support recipients that is not a per-document dict",
            ));
        }
        if tracking_values.is_truthy() && !matches!(tracking_values, Value::Object(_)) {
            return Err(OdooError::internal(
                "Batch log cannot support tracking values that is not a per-document dict",
            ));
        }
        if message_type != "tracking" && tracking_values.is_truthy() {
            let tracking_obj = Object::from_value(&tracking_values)?;
            if tracking_obj.values().any(Value::is_truthy) {
                return Err(OdooError::internal(
                    "Posting with tracking should be done using tracking message type",
                ));
            }
        }
        // protect against undesired values from kwargs
        let valid_names = ret_value(
            recs.call("_get_log_valid_parameters", &[], &Object::new()).await?,
            "_get_log_valid_parameters",
        )?;
        let kwarg_names: Vec<Value> =
            extra_kwargs.keys().map(|key| Value::from(key.as_str())).collect();
        recs
            .call(
                "_raise_for_invalid_parameters",
                &[Value::from_vec(kwarg_names)],
                &vals! {"restricting_names": valid_names},
            )
            .await?;

        // author_id, email_from = self._message_compute_author(author_id, email_from)
        let computed = ret_value(
            recs.call(
                "_message_compute_author",
                &[author_id.unwrap_or(Value::Null), email_from.unwrap_or(Value::Null)],
                &Object::new(),
            )
            .await?,
            "_message_compute_author",
        )?;
        let computed_items =
            computed.as_slice().ok_or_else(|| {
                OdooError::internal("_message_compute_author did not return an (author, email_from) pair")
            })?;
        let author_id = computed_items.first().cloned().unwrap_or(Value::Null);
        let email_from = computed_items.get(1).cloned().unwrap_or(Value::Null);

        let subtype_id = ret_value(
            recs.env()
                .model("ir.model.data")
                .call("_xmlid_to_res_id", &[v!("mail.mt_note")], &Object::new())
                .await?,
            "ir.model.data._xmlid_to_res_id",
        )?;
        // generate_tracking_message_id('message-notify') — why? this is all but a notify
        let message_id = odoo_tools::mail::generate_tracking_message_id("message-notify");
        // self.env['mail.thread']._notify_get_reply_to(default=email_from,
        // author_id=author_id)[False] — the no-record entry of the result
        // (the port keys it "false", "0" accepted — see the status file)
        let reply_to_value = ret_value(
            recs.env()
                .model("mail.thread")
                .call(
                    "_notify_get_reply_to",
                    &[],
                    &vals! {"default": email_from.clone(), "author_id": author_id.clone()},
                )
                .await?,
            "mail.thread._notify_get_reply_to",
        )?;
        let reply_to = Object::from_value(&reply_to_value)?;
        let reply_to = super::shared::falsy_key_value(&reply_to).unwrap_or(Value::Bool(false));

        let mut base_message_values = vals! {
            // author
            "author_id": author_id,
            "email_from": email_from,
            // document
            "model": recs.model_name(),
            "record_alias_domain_id": false,
            "record_company_id": false,
            // content
            "message_type": message_type,
            "is_internal": true,
            "subject": subject,
            "subtype_id": subtype_id,
            // recipients
            // False as no notification -> no need to compute signature
            "email_add_signature": false,
            "message_id": message_id,
            "reply_to": reply_to,
        };
        // `**kwargs`: the extra keyword arguments override the base values
        for (key, value) in extra_kwargs {
            base_message_values.insert(key, value);
        }

        let mut values_list: Vec<Value> = Vec::with_capacity(recs.len());
        for record in recs.iter() {
            let record_id = record.id()?;
            let id_key = db_id(&record_id)?.to_string();
            let mut values = base_message_values.clone();
            values.insert("res_id".to_string(), Value::Int(db_id(&record_id)?));
            values.insert(
                "attachment_ids".to_string(),
                dict_get(&attachment_ids, &id_key, Value::Bool(false))?,
            );
            // body=escape(bodies.get(record.id, '')) — markupsafe escape, a
            // plain string in the port
            let body = bodies.get(&id_key).cloned().unwrap_or(Value::from(""));
            values.insert(
                "body".to_string(),
                Value::from(odoo_tools::misc::html_escape(&body)),
            );
            values.insert(
                "partner_ids".to_string(),
                dict_get(&partner_ids, &id_key, Value::Bool(false))?,
            );
            values.insert(
                "tracking_values".to_string(),
                dict_get(&tracking_values, &id_key, Value::Bool(false))?,
            );
            values_list.push(Value::Object(values));
        }
        // generate trackings in body so that 'body' is reliable in msg_vals
        for values in &mut values_list {
            let Value::Object(values_obj) = values else {
                continue;
            };
            let record_tracking_values =
                values_obj.get("tracking_values").cloned().unwrap_or(Value::Bool(false));
            if record_tracking_values.is_truthy() {
                let body = values_obj.get("body").cloned().unwrap_or(Value::Null);
                let new_body = ret_value(
                    recs.call(
                        "_message_compute_body_with_trackings",
                        &[body, record_tracking_values],
                        &Object::new(),
                    )
                    .await?,
                    "_message_compute_body_with_trackings",
                )?;
                values_obj.insert("body".to_string(), new_body);
            }
        }
        // return self.sudo()._message_create(values_list)
        recs.sudo(true).call("_message_create", &[Value::from_vec(values_list)], &Object::new()).await
    }
}

method! {
    /// `set_message_pin(self, message_id, pinned)` (mail_thread.py:3116):
    /// (un)pin a message on the thread. The message must belong to the thread
    /// on which it is called.
    ///
    /// :param message_id: id of the message to be pinned.
    /// :param pinned: whether the message should be pinned or unpinned.
    pub async fn set_message_pin(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_id: Value = p.get("message_id", Value::Null)?;
        let pinned: bool = p.get("pinned", false)?;
        p.done()?;
        recs.ensure_one()?;
        let pinned_op = if pinned { "=" } else { "!=" };
        let message = recs
            .env()
            .model("mail.message")
            .search_fetch(
                &v!([
                    v!(["id", "=", message_id]),
                    v!(["model", "=", recs.model_name()]),
                    v!(["pinned_at", pinned_op, false]),
                    v!(["res_id", "=", db_id(&recs.id()?)?]),
                ]),
                None,
                0,
                None,
                None,
            )
            .await?;
        if message.is_empty() {
            return Ok(Ret::Value(v!(false)));
        }
        message.invalidate_recordset(Some(&["pinned_at"]), true).await?;
        // Use SQL because by calling write method, write_date is going to be
        // updated, but we don't want pin/unpin a message to change the
        // write_date.
        recs.env().cr().execute_named(
            "UPDATE mail_message SET pinned_at=%(pinned_at)s WHERE id=%(id)s",
            &vals! {
                "pinned_at": if pinned {
                    Value::Datetime(odoo_orm::fields_temporal::datetime_now())
                } else {
                    Value::Null
                },
                "id": Value::Int(db_id(&message.id()?)?),
            },
        )
        .await?;
        // Store(bus_channel=message).add(message, ["pinned_at"]) — the
        // discuss Store tool has no Rust port yet
        todo!("TODO(port): mail_thread.py:3141 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

method! {
    /// `_message_compute_author(self, author_id=None, email_from=None)`
    /// (mail_thread.py:3148): tool method computing author information for
    /// messages. Purpose is to ensure maximum coherence between author /
    /// current user / email_from when sending emails.
    ///
    /// :return: a 2-values tuple with res.partner ID (may be False or None),
    ///     and email_from — the port returns it as the `[author_id,
    ///     email_from]` tuple `Value` of the dynamic-call boundary (Python
    ///     `None` is `null`).
    pub async fn _message_compute_author(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let author_id: Option<Value> = p.opt("author_id")?;
        let email_from: Option<Value> = p.opt("email_from")?;
        p.done()?;
        let mut author_id = author_id.unwrap_or(Value::Null);
        let mut email_from = email_from.unwrap_or(Value::Null);
        if author_id.is_null() {
            let author = if email_from.is_truthy() {
                ret_records(
                    recs
                        .call(
                            "_partner_find_from_emails_single",
                            &[v!([email_from.clone()])],
                            &vals! {"no_create": true},
                        )
                        .await?,
                    "_partner_find_from_emails_single",
                )?
            } else {
                let author = recs.env().user().recs("partner_id").await?;
                email_from = author.get("email_formatted").await?;
                author
            };
            author_id = id_value(&author)?;
        }
        if email_from.is_null() && author_id.is_truthy() {
            let author_id = author_id
                .as_i64()
                .ok_or_else(|| OdooError::internal("_message_compute_author expects an author id"))?;
            let author = recs.env().model("res.partner").browse(Id::Db(author_id));
            email_from = author.get("email_formatted").await?;
        }
        Ok(Ret::Value(Value::Tuple(vec![author_id, email_from])))
    }
}

method! {
    /// `_message_compute_body_with_trackings(self, body, tracking_values)`
    /// (mail_thread.py:3172): append generated tracking HTML to body. Add
    /// html after body (as tracking is always displayed after content). Also
    /// note that tracking values are given in a reversed ordering, as DB
    /// model reads them by id DESC -> most important one is given last to be
    /// inserted last (see 'mail_tracking' module). HTML therefore needs to
    /// reverse ordering.
    pub async fn _message_compute_body_with_trackings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let body: String = p.get("body", String::new())?;
        let tracking_values: Value = p.get("tracking_values", Value::Null)?;
        p.done()?;
        let reversed: Vec<Value> =
            tracking_values.as_slice().unwrap_or_default().iter().rev().cloned().collect();
        let tracking_html = ret_value(
            recs.env()
                .model("ir.qweb")
                .call(
                    "_render",
                    &[v!("mail.mail_tracking_template"), v!({"trackingValues": Value::from_vec(reversed)})],
                    &Object::new(),
                )
                .await?,
            "ir.qweb._render",
        )?
        .to_string();
        let tracking_html = tracking_html.trim().to_string();
        Ok(Ret::Value(v!(odoo_tools::mail::append_content_to_html(
            &body, &tracking_html, false, false, None, false
        ))))
    }
}

method! {
    /// `_message_compute_real_author(self, author_id)` (mail_thread.py:3187):
    /// the partner the notification answers should go to. If the current user
    /// is active, they are the one doing the action and should be notified of
    /// answers. If they are inactive they are posting on behalf of someone
    /// else (a customer, mailgateway, ...) and the real author is the message
    /// author. In any case avoid odoobot.
    pub async fn _message_compute_real_author(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let author_id: Value = p.get("author_id", Value::Null)?;
        p.done()?;
        let mut real_author = recs.env().model("res.partner");
        // note that odoobot is always inactive, there is a python check
        let user = recs.env().user();
        if user.get("active").await?.is_truthy() {
            real_author = user.recs("partner_id").await?;
        } else if author_id.is_truthy() {
            let author_id = author_id
                .as_i64()
                .ok_or_else(|| OdooError::internal("_message_compute_real_author expects an author id"))?;
            let author = recs.env().model("res.partner").browse(Id::Db(author_id));
            // `author != self.env.ref('base.partner_root')` — that happened :(
            let partner_root = recs
                .env()
                .ref_("base.partner_root", false)
                .await?
                .unwrap_or_else(|| recs.env().model("res.partner"));
            if author.get("active").await?.is_truthy() && author != partner_root {
                real_author = author;
            }
        }
        Ok(Ret::Records(real_author))
    }
}

method! {
    /// `_message_compute_parent_id(self, parent_id)` (mail_thread.py:3201):
    /// parent management, depending on ``_mail_flat_thread``. If "flat" and
    /// no parent is given, link to ancestor. Otherwise just check it is a
    /// valid parent for the thread, otherwise link to last comment or email,
    /// or if none last message, considering people reply to a thread.
    ///
    /// The port reads `_mail_flat_thread` from the local `MAIL_FLAT_THREAD`
    /// constant (the class attributes have no `ModelMeta` slot yet — see the
    /// status file).
    ///
    /// :return: the parent message id (`null` when there is none, Python's
    ///     `.id` of an empty recordset).
    pub async fn _message_compute_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let parent_id: Value = p.get("parent_id", Value::Null)?;
        p.done()?;
        let mail_message_sudo = recs.env().model("mail.message").sudo(true);
        let mut current_ancestor = recs.env().model("mail.message").sudo(true);
        let res_id = db_id(&recs.id()?)?;
        if parent_id.is_truthy() {
            current_ancestor = mail_message_sudo
                .search(
                    &v!([
                        v!(["id", "=", parent_id]),
                        v!(["model", "=", recs.model_name()]),
                        v!(["res_id", "=", res_id]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
        }
        if MAIL_FLAT_THREAD && current_ancestor.is_empty() {
            // parent_message searched in sudo for performance, only used for
            // id. Note that with sudo we will match message with internal
            // subtypes.
            let candidates = mail_message_sudo
                .search(
                    &v!([
                        v!(["res_id", "=", res_id]),
                        v!(["model", "=", recs.model_name()]),
                        v!(["message_type", "!=", "user_notification"]),
                    ]),
                    0,
                    Some(200), // arbitrary, but sometimes loops / spam may creater a long history
                    Some("date desc, id desc"),
                )
                .await?;
            // sorted(lambda msg: (msg.message_type in ('comment', 'email'),
            //                     msg.date or msg.create_date or datetime.min,
            //                     msg.id), reverse=True)
            let sorted = candidates
                .sorted_by(
                    |msg| {
                        Box::pin(async move {
                            let message_type = msg.get("message_type").await?.to_string();
                            let date = msg.get("date").await?;
                            let create_date = msg.get("create_date").await?;
                            let date_value = if date.is_truthy() {
                                date
                            } else if create_date.is_truthy() {
                                create_date
                            } else {
                                Value::Datetime(datetime_min())
                            };
                            let id = msg.get("id").await?;
                            Ok(Value::Tuple(vec![
                                Value::from(matches!(message_type.as_str(), "comment" | "email")),
                                date_value,
                                id,
                            ]))
                        })
                    },
                    true,
                )
                .await?;
            current_ancestor = sorted.slice(0, Some(1));
        }
        Ok(Ret::Value(id_value(&current_ancestor)?))
    }
}

method! {
    /// `_message_compute_subject(self)` (mail_thread.py:3226): get the
    /// default subject for a message posted in this record's discussion
    /// thread.
    ///
    /// :return: default subject
    pub async fn _message_compute_subject(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // textwrap.shorten(self.display_name or '', width=100, placeholder="...")
        let display_name = recs.get("display_name").await?;
        let display_name =
            if display_name.is_truthy() { display_name.to_string() } else { String::new() };
        Ok(Ret::Value(v!(shorten(&display_name, 100, "...")?)))
    }
}

method! {
    /// `_message_create(self, values_list)` (mail_thread.py:3236): low-level
    /// helper to create mail.message records.
    ///
    /// It is mainly used to hide the cleanup of given values, for mail
    /// gateway or helpers.
    ///
    /// :param values_list: list of dictionaries containing the values to
    ///     create ``mail.message`` records.
    /// :return: created ``mail.message`` records.
    pub async fn _message_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_list_value: Value = p.get("values_list", Value::Null)?;
        p.done()?;
        let items = values_list_value
            .as_slice()
            .ok_or_else(|| OdooError::internal("_message_create expects a list of dicts"))?
            .to_vec();
        let ignore_names = ret_value(
            recs.call("_get_message_create_ignore_field_names", &[], &Object::new()).await?,
            "_get_message_create_ignore_field_names",
        )?;
        let ignore: Vec<String> = ignore_names
            .as_slice()
            .map(|names| names.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let mut values_list: Vec<Object> = Vec::with_capacity(items.len());
        for values_value in items {
            let values = Object::from_value(&values_value)?;
            let mut filtered = Object::new();
            for (key, val) in values {
                if !ignore.iter().any(|name| name == key.as_str()) {
                    filtered.insert(key, val);
                }
            }
            values_list.push(filtered);
        }

        // preliminary value safety check
        let mut names: Vec<Value> = Vec::new();
        for values in &values_list {
            for key in values.keys() {
                if !names.iter().any(|seen| seen.as_str() == Some(key.as_str())) {
                    names.push(Value::from(key.as_str()));
                }
            }
        }
        let valid_names = ret_value(
            recs.call("_get_message_create_valid_field_names", &[], &Object::new()).await?,
            "_get_message_create_valid_field_names",
        )?;
        recs
            .call(
                "_raise_for_invalid_parameters",
                &[Value::from_vec(names)],
                &vals! {"restricting_names": valid_names},
            )
            .await?;

        let mut create_values_list: Vec<Value> = Vec::with_capacity(values_list.len());
        for values in values_list {
            let mut create_values = values;
            for field in ["partner_ids", "partner_cc_ids"] {
                if create_values.get(field).is_some_and(Value::is_truthy) {
                    let pids = create_values.get(field).cloned().unwrap_or(Value::Null);
                    let links: Vec<Value> =
                        db_ids_of_value(&pids).into_iter().map(|pid| v!([4, pid])).collect();
                    create_values.insert(field.to_string(), Value::from_vec(links));
                }
            }
            create_values_list.push(Value::Object(create_values));
        }

        // remove context, notably for default keys, as this thread method is
        // not meant to propagate default values for messages, only for master
        // records
        let clean_context = odoo_tools::misc::clean_context(recs.env().context());
        recs.env()
            .model("mail.message")
            .with_context(ContextReplace(clean_context))
            .call("create", &[Value::from_vec(create_values_list)], &Object::new())
            .await
    }
}

/// The `_get_message_create_valid_field_names` value: the fields allowed when
/// creating a mail.message from the mail.thread main API methods. Python
/// returns a set; the port keeps the written order (see the status file).
pub(crate) const MESSAGE_CREATE_VALID_FIELD_NAMES: &[&str] = &[
    "attachment_ids",
    "author_guest_id",
    "author_id",
    "body",
    "create_date", // anyway limited to admins
    "date",
    "email_add_signature",
    "email_from",
    "email_layout_xmlid",
    "incoming_email_cc",
    "incoming_email_to",
    "is_internal",
    "mail_activity_type_id",
    "mail_server_id",
    "message_id",
    "message_type",
    "model",
    "outgoing_email_to",
    "parent_id",
    "partner_ids",
    "partner_cc_ids",
    "record_alias_domain_id",
    "record_company_id",
    "reply_to",
    "reply_to_force_new",
    "res_id",
    "subject",
    "subtype_id",
];

/// `_mail_flat_thread = True` (mail_thread.py:146): the local copy of the
/// class attribute the mail_thread unit keeps as `MailThread::MAIL_FLAT_THREAD`
/// (unit crates cannot name each other; the integrator deduplicates).
pub(crate) const MAIL_FLAT_THREAD: bool = true;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_message_create_valid_field_names() {
        // the set of mail_thread.py:3280-3309, in the written order
        assert_eq!(MESSAGE_CREATE_VALID_FIELD_NAMES.len(), 28);
        assert!(MESSAGE_CREATE_VALID_FIELD_NAMES.contains(&"attachment_ids"));
        assert!(MESSAGE_CREATE_VALID_FIELD_NAMES.contains(&"subtype_id"));
        assert!(!MESSAGE_CREATE_VALID_FIELD_NAMES.contains(&"tracking_values"));
        // the local class attribute copies
        assert_eq!(MAIL_FLAT_THREAD, true);
    }
}
