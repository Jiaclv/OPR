//! Port of the user actions, the queue processing, the post-processing after
//! sending and the notification helpers of `MailMail`
//! (`odoo/addons/mail/models/mail_mail.py`, unit mail-mdl-mail_mail).

use std::collections::BTreeSet;
use std::sync::Arc;

use odoo::init::SUPERUSER_ID;
use chrono::Timelike;
use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::send::PostSendCallback;
use super::{db_id, into_value};

method! {
    /// `action_retry(self)` (mail_mail.py:210).
    pub(crate) async fn action_retry(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.filtered(lambda mail: mail.state == 'exception').mark_outgoing()`
        let failed = recs
            .filtered(|mail| {
                Box::pin(async move { Ok(mail.get("state").await? == v!("exception")) })
            })
            .await?;
        mark_outgoing_impl(&failed).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_open_document(self)` (mail_mail.py:213): Opens the related
    /// record based on the model and ID.
    pub(crate) async fn action_open_document(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(vals! {
            "res_id": recs.get("res_id").await?,
            "res_model": recs.get("model").await?,
            "target": "current",
            "type": "ir.actions.act_window",
            "view_mode": "form",
        }
        .into()))
    }
}

method! {
    /// `mark_outgoing(self)` (mail_mail.py:224).
    pub(crate) async fn mark_outgoing(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        mark_outgoing_impl(recs).await?;
        Ok(Ret::None)
    }
}

/// The body of `mark_outgoing` (mail_mail.py:224): `return self.write({'state': 'outgoing'})`.
pub(crate) async fn mark_outgoing_impl(recs: &Records) -> OdooResult<()> {
    recs.write(vals! {"state": "outgoing"}).await
}

method! {
    /// `cancel(self)` (mail_mail.py:227): `return self.write({'state': 'cancel'})`.
    pub(crate) async fn cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.write(vals! {"state": "cancel"}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `process_email_queue(self, email_ids=(), batch_size=1000)` (mail_mail.py:230),
    /// `@api.model`: Send immediately queued messages, committing after each
    /// message is sent - this is not transactional and should
    /// not be called during another transaction!
    ///
    /// A maximum of 1K MailMail (configurable using 'mail.mail.queue.batch.size'
    /// optional ICP) are fetched in order to keep time under control.
    ///
    /// :param list email_ids: optional list of emails ids to send. If given only
    ///                  scheduled and outgoing emails within this ids list
    ///                  are sent;
    pub(crate) async fn process_email_queue(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_ids: Vec<i64> = p.get("email_ids", Vec::new())?;
        let batch_size: i64 = p.get("batch_size", 1_000)?;
        p.done()?;
        // Python builds the domain in its prefix form:
        // ['&', ('state', '=', 'outgoing'),
        //     '|', ('scheduled_date', '=', False), ('scheduled_date', '<=', utcnow)]
        let now = chrono::Utc::now().naive_utc();
        let mut domain: Vec<Value> = vec![
            v!("&"),
            v!(["state", "=", "outgoing"]),
            v!("|"),
            v!(["scheduled_date", "=", false]),
            v!(["scheduled_date", "<=", Value::Datetime(now)]),
        ];
        // Python: `if 'filters' in self.env.context: domain.extend(self.env.context['filters'])`
        if let Some(filters) = recs.env().context().get("filters").and_then(Value::as_slice) {
            domain.extend(filters.iter().cloned());
        }
        let domain = Value::from_vec(domain);
        // Python: `batch_size = self.env['ir.config_parameter'].sudo().get_int(
        //              'mail.mail.queue.batch.size') or batch_size`
        let icp_batch_size = into_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_int", &[v!("mail.mail.queue.batch.size")], &Object::new())
                .await?,
        )
        .to_i64()
        .unwrap_or(0);
        let batch_size = if icp_batch_size != 0 { icp_batch_size } else { batch_size };
        let send_limit = if email_ids.is_empty() { batch_size } else { batch_size * 10 };
        let send_ids = recs.search(&domain, 0, Some(send_limit), None).await?.int_ids()?;
        log::info!(
            target: super::LOGGER_NAME,
            "Processing email queue with send limit of '{}'{ending}",
            send_limit,
            ending = if email_ids.is_empty() { "" } else { " (with forced 'email_ids')" },
        );

        // The post-send callback tracks the mail ids that have been sent, and
        // notifies the cron progress accordingly (the Python closure over
        // `ids_done` and `total`; a `Value` cannot carry a callable, so the
        // callback travels only through the internal `_impl` functions).
        if email_ids.is_empty() {
            let ids_done = Arc::new(std::sync::Mutex::new(BTreeSet::<i64>::new()));
            let total = if (send_ids.len() as i64) < batch_size {
                send_ids.len() as i64
            } else {
                recs.search_count(&domain, None).await?
            };
            let cron_id = recs.env().context().opt::<i64>("cron_id")?.unwrap_or(0);
            let ir_cron = recs.model("ir.cron");
            let post_send_callback: Option<PostSendCallback> = Some(Arc::new(move |ids: &[i64]| {
                // own the ids before the future (a `&[i64]` cannot cross it)
                let ids: Vec<i64> = ids.to_vec();
                let ids_done = Arc::clone(&ids_done);
                let ir_cron = ir_cron.clone();
                Box::pin(async move {
                    let processed: Vec<i64> = {
                        let mut done = ids_done.lock().expect("ids_done lock");
                        ids.iter().filter(|id| done.insert(**id)).copied().collect()
                    };
                    if cron_id != 0 {
                        // commit progress only when running from a cron job
                        // Python: `self.env['ir.cron']._commit_progress(len(processed),
                        //              remaining=total - len(ids_done))`
                        let remaining = total - ids_done.lock().expect("ids_done lock").len() as i64;
                        ir_cron
                            .call(
                                "_commit_progress",
                                &[Value::from(processed.len() as i64)],
                                &vals! {"remaining": remaining},
                            )
                            .await?;
                    }
                    Ok(())
                })
            }));
            finish_queue(recs, send_ids, post_send_callback).await
        } else {
            // Python: `send_ids = list(set(send_ids) & set(email_ids))`
            let forced: BTreeSet<i64> = email_ids.into_iter().collect();
            let mut send_ids = send_ids;
            send_ids.retain(|id| forced.contains(id));
            finish_queue(recs, send_ids, None).await
        }
    }
}

/// `send_ids.sort()` then
/// `res = self.browse(send_ids).send(auto_commit=auto_commit,
/// post_send_callback=post_send_callback)` (mail_mail.py:276-282) and its
/// `except Exception: _logger.exception("Failed processing mail queue")`.
///
/// The return value is the Python `None` on failure (the port gives `false`,
/// the falsy shape over the `Value` boundary).
async fn finish_queue(recs: &Records, mut send_ids: Vec<i64>, post_send_callback: Option<PostSendCallback>)
    -> OdooResult<Ret>
{
    send_ids.sort();
    // Python: `auto_commit = not modules.module.current_test` — the
    // test-harness global has no port yet (unit modules-loading); the port
    // always allows the auto-commit, like a production cron run.
    match super::send::send_impl(&recs.browse(send_ids), true, false, post_send_callback).await {
        // Python `send()` returns True.
        Ok(()) => Ok(Ret::Value(Value::Bool(true))),
        Err(err) => {
            log::error!(target: super::LOGGER_NAME, "Failed processing mail queue: {err}");
            Ok(Ret::None)
        }
    }
}

method! {
    /// `_postprocess_sent_message(self, success_pids, success_emails,
    /// failure_reason=False, failure_type=None)` (mail_mail.py:288): Perform
    /// any post-processing necessary after sending ``mail`` successfully,
    /// including deleting it completely along with its attachment if the
    /// ``auto_delete`` flag of the mail was set. Overridden by subclasses for
    /// extra post-processing behaviors.
    ///
    /// :return: True
    pub(crate) async fn _postprocess_sent_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let success_pids: Vec<i64> = p.get("success_pids", Vec::new())?;
        let success_emails: Vec<String> = p.get("success_emails", Vec::new())?;
        let failure_reason: Value = p.get("failure_reason", v!(false))?;
        let failure_type: Option<String> = p.opt("failure_type")?;
        p.done()?;

        // Python: `notif_mails_ids = [mail.id for mail in self if mail.is_notification]`
        let mut notif_mails_ids = Vec::new();
        for mail in recs.iter() {
            if mail.get("is_notification").await?.is_truthy() {
                if let Some(id) = mail.ids().first() {
                    notif_mails_ids.push(db_id(id)?);
                }
            }
        }
        if !notif_mails_ids.is_empty() {
            let notifications = recs
                .model("mail.notification")
                .search(
                    &v!([
                        v!(["notification_type", "=", "email"]),
                        v!(["mail_mail_id", "in", Value::from_vec(notif_mails_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())]),
                        v!(["notification_status", "not in", v!(["sent", "canceled"])]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
            if !notifications.is_empty() {
                // find all notification linked to a failure
                let mut failed = notifications.browse(());
                if failure_type.is_some() {
                    let success_pids = success_pids.clone();
                    let success_emails = success_emails.clone();
                    failed = notifications
                        .filtered(|notif| {
                            let success_pids = success_pids.clone();
                            let success_emails = success_emails.clone();
                            Box::pin(async move {
                                // Python: `notif.res_partner_id not in success_pids
                                //          and notif.mail_email_address not in success_emails`
                                let pid = notif.get("res_partner_id").await?;
                                let not_in_pids = !pid.is_truthy()
                                    || !success_pids.contains(&pid.to_i64().unwrap_or(0));
                                let email = notif.get("mail_email_address").await?;
                                let not_in_emails = !success_emails.contains(&email.to_string());
                                Ok(not_in_pids && not_in_emails)
                            })
                        })
                        .await?;
                }
                notifications
                    .difference(&failed)?
                    .sudo(true)
                    .write(vals! {
                        "notification_status": "sent",
                        "failure_type": false,
                        "failure_reason": "",
                    })
                    .await?;
                if !failed.is_empty() {
                    failed
                        .sudo(true)
                        .write(vals! {
                            "notification_status": "exception",
                            "failure_type": failure_type.clone().map(Value::from).unwrap_or(Value::Bool(false)),
                            "failure_reason": failure_reason.clone(),
                        })
                        .await?;
                    // sudo: mail.message - access on linked message not granted (e.g. restricted document)
                    // TDE TODO: could be great to notify message-based, not notifications-based, to lessen number of notifs
                    let messages_su = notifications
                        .mapped_recs("mail_message_id")
                        .await?
                        .sudo(true)
                        .filtered(|m| {
                            Box::pin(async move {
                                Ok(into_value(m.call("_is_thread_message", &[], &Object::new()).await?).is_truthy())
                            })
                        })
                        .await?;
                    // notify user that we have a failure
                    messages_su.call("_notify_message_notification_update", &[], &Object::new()).await?;
                }
            }
        }
        // if we have another error, we want to keep the mail.
        let keep_mail = match &failure_type {
            None => true,
            Some(failure_type) => failure_type == "mail_email_invalid" || failure_type == "mail_email_missing",
        };
        if keep_mail {
            let to_delete = recs
                .sudo(true)
                .filtered(|mail| {
                    Box::pin(async move { Ok(mail.get("auto_delete").await?.is_truthy()) })
                })
                .await?;
            to_delete.unlink().await?;
        }

        Ok(Ret::Value(Value::Bool(true)))
    }
}

method! {
    /// `_parse_scheduled_datetime(self, scheduled_datetime)` (mail_mail.py:331):
    /// taking an arbitrary datetime (either as a date, a datetime or a string)
    /// try to parse it and return a datetime timezoned to UTC.
    ///
    /// If no specific timezone information is given, we consider it as being
    /// given in UTC, as all datetime values given to the server. Trying to
    /// guess its timezone based on user or flow would be strange as this is
    /// not standard. When manually creating datetimes for mail.mail scheduled
    /// date, business code should ensure either a timezone info is set, either
    /// it is converted into UTC.
    ///
    /// Using yearfirst when parsing str datetimes eases parser's job when
    /// dealing with the hard-to-parse trio (01/04/09 -> ?). In most use cases
    /// year will be given first as this is the expected default formatting.
    ///
    /// :returns: parsed datetime (or False if parser failed)
    pub(crate) async fn _parse_scheduled_datetime(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let scheduled_datetime: Value = p.get("scheduled_datetime", Value::Null)?;
        p.done()?;
        let _ = _recs;
        Ok(match parse_scheduled_datetime_impl(&scheduled_datetime)? {
            Some(parsed) => Ret::Value(Value::Datetime(parsed)),
            None => Ret::Value(Value::Bool(false)),
        })
    }
}

/// The body of `_parse_scheduled_datetime` (mail_mail.py:331). The port's
/// datetime values are naive UTC; the aware-input branch of Python
/// (`astimezone(datetime.UTC)`) reads the UTC equivalent.
pub(crate) fn parse_scheduled_datetime_impl(scheduled_datetime: &Value) -> OdooResult<Option<chrono::NaiveDateTime>> {
    // Python: `isinstance(scheduled_datetime, datetime.datetime)`
    if let Some(parsed) = scheduled_datetime.as_datetime() {
        return Ok(truncate_to_seconds(parsed));
    }
    // Python: `isinstance(scheduled_datetime, datetime.date)` — combine with
    // `datetime.time.min`.
    if let Some(date) = scheduled_datetime.as_date() {
        let parsed = date
            .and_hms_opt(0, 0, 0)
            .ok_or_else(|| OdooError::internal("invalid date for the scheduled date"))?;
        return Ok(Some(parsed));
    }
    // Python: `parse(scheduled_datetime, yearfirst=True)` inside
    // `try/except (ValueError, TypeError): parsed_datetime = False`. The
    // lenient dateutil grammar is not ported; the port accepts the server
    // formats, the ISO 8601 shapes and the RFC 3339 offsets (status file).
    let Some(text) = scheduled_datetime.as_str() else {
        return Ok(None);
    };
    let text = text.trim();
    match odoo::value::parse_datetime(text).or_else(|| parse_rfc3339_utc(text)) {
        Some(parsed) => Ok(truncate_to_seconds(parsed)),
        None => Ok(None),
    }
}

/// Python: `parsed_datetime.replace(microsecond=0)`.
fn truncate_to_seconds(parsed: chrono::NaiveDateTime) -> Option<chrono::NaiveDateTime> {
    parsed.with_nanosecond(0)
}

/// A `+00:00`-style or `Z` offset: the aware instant as its naive UTC
/// equivalent (Python's `parsed.astimezone(datetime.UTC)`).
fn parse_rfc3339_utc(text: &str) -> Option<chrono::NaiveDateTime> {
    let parsed = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    Some(parsed.with_timezone(&chrono::Utc).naive_utc())
}

method! {
    /// `send_after_commit(self)` (mail_mail.py:740): Queues the email to be
    /// sent after the commit of the current cursor.
    ///
    /// Useful to send an email only if a transaction is successful.
    pub(crate) async fn send_after_commit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if modules.module.current_test: self.send(); return` — the
        // test-harness global has no port yet (unit modules-loading); the port
        // always defers to the post-commit hook.
        let email_ids = recs.int_ids()?;
        let dbname = recs.env().cr().dbname().to_string();
        let context = recs.env().context().clone();
        // Python: `@self.env.cr.postcommit.add` — the hook runs
        // `env['mail.mail'].browse(email_ids).send()` with a fresh cursor and
        // a superuser environment (`Registry(dbname)` +
        // `api.Environment(cr, SUPERUSER_ID, _context)`).
        recs.env().cr().postcommit.add(move || {
            let dbname = dbname.clone();
            let context = context.clone();
            let email_ids = email_ids.clone();
            Box::pin(async move {
                let registry = Registry::get_or_new(&dbname)?;
                let cr = registry.cursor(false).await?;
                let env = odoo_orm::environments::Environment::new(
                    cr,
                    SUPERUSER_ID,
                    context,
                    true,
                    Arc::clone(&registry),
                )?;
                env.model("mail.mail").browse(email_ids).call("send", &[], &Object::new()).await?;
                Ok(())
            })
        });
        Ok(Ret::None)
    }
}

method! {
    /// `action_send_and_close(self)` (mail_mail.py:823): An action sending the
    /// selected mail and redirecting to mail.mail list view.
    pub(crate) async fn action_send_and_close(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.send()`
        super::send::send_impl(recs, false, false, None).await?;
        Ok(Ret::Value(vals! {
            "name": "Emails",
            "res_model": "mail.mail",
            "view_mode": "list",
            "views": v!([v!([false, "list"]), v!([false, "form"])]),
            "target": "main",
            "type": "ir.actions.act_window",
        }
        .into()))
    }
}

method! {
    /// `_get_notification_values(self)` (mail_mail.py:1066): Get list of base
    /// notification values to create a notification for existing emails.
    ///
    /// Recipient-specific values should be added separately.
    pub(crate) async fn _get_notification_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut values = Vec::with_capacity(recs.len());
        for mail in recs.iter() {
            let author_id = mail.recs("author_id").await?;
            values.push(vals! {
                "author_id": super::id_or_false(&author_id)?,
                // no mechanism to update this for outgoing emails
                "is_read": true,
                "mail_mail_id": Value::Int(db_id(&mail.id()?)?),
                "mail_message_id": mail.get("mail_message_id").await?,
                "notification_type": "email",
                "notification_status": into_value(mail.call("_get_notification_status", &[], &Object::new()).await?),
                "failure_type": mail.get("failure_type").await?,
            });
        }
        Ok(Ret::Value(Value::from_vec(values)))
    }
}

method! {
    /// `_get_notification_status(self)` (mail_mail.py:1084): Return the
    /// equivalent status for notifications based on state.
    pub(crate) async fn _get_notification_status(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let state = recs.get("state").await?.to_string();
        Ok(Ret::Value(v!(notification_status_of(&state))))
    }
}

/// The mapping table of `_get_notification_status` (mail_mail.py:1086-1092):
/// `{'outgoing': 'ready', 'sent': 'sent', 'received': 'sent',
///   'exception': 'exception', 'cancel': 'canceled'}.get(self.state, 'ready')`.
pub(crate) fn notification_status_of(state: &str) -> &'static str {
    match state {
        "outgoing" => "ready",
        "sent" => "sent",
        "received" => "sent",
        "exception" => "exception",
        "cancel" => "canceled",
        _ => "ready",
    }
}
