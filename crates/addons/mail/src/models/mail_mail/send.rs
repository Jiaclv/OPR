//! Port of the sending loop and the batching by sending configuration of
//! `MailMail` (`odoo/addons/mail/models/mail_mail.py`, unit
//! mail-mdl-mail_mail).
//!
//! The SMTP plumbing follows the conventions the base unit
//! (base-ir-mail-server) established: `_connect__` returns `None` over the
//! `Value` boundary (a live session cannot cross it) and the message travels
//! as its raw RFC 2822 bytes — see the unit status file, "For the
//! integrator".

use std::sync::Arc;

use odoo::prelude::*;
use chrono::Timelike;
use odoo::sql_db::BoxFuture;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::mail::{email_anonymize, email_normalize, email_split_and_format_normalize};

use super::{
    db_id, ids_of_value, into_value, ir_mail_server_constants, mail_delivery_exception, rec_ids_value, ret_value,
};

/// The post-send callback of `send` / `_send`
/// (`post_send_callback(ids)`: a `Value` cannot carry a callable, contract
/// §14; the internal `_impl` functions carry it as this alias).
pub(crate) type PostSendCallback = Arc<dyn Fn(&[i64]) -> BoxFuture<'static, OdooResult<()>> + Send + Sync>;

/// The `modules.module.current_test` test-harness global has no port yet
/// (unit modules-loading); the port reads `false`, the production shape —
/// see the status file, "Deviations".
fn current_test() -> bool {
    false
}

// ---------------------------------------------------------------------------
// `_split_by_mail_configuration` (mail_mail.py:593) and
// `_split_by_delayed_batch` (mail_mail.py:644)
// ---------------------------------------------------------------------------

/// One yielded item of `_split_by_mail_configuration`:
/// `mail_server_id, alias_domain_id, smtp_from, batch_ids`.
pub(crate) struct SendingBatch {
    /// the mail server id (`False` -> the default server)
    pub mail_server_id: Value,
    /// the alias domain id
    pub alias_domain_id: Value,
    /// the envelope sender
    pub smtp_from: String,
    /// the mail.mail ids of the batch
    pub batch_ids: Vec<i64>,
}

method! {
    /// `_split_by_mail_configuration(self)` (mail_mail.py:593): Group the
    /// <mail.mail> based on their "email_from", their "alias domain" and their
    /// "mail_server_id".
    ///
    /// The <mail.mail> will have the "same sending configuration" if they have the same
    /// mail server, alias domain and mail from. For performance purpose, we can use an SMTP
    /// session in batch and therefore we need to group them by the parameter that will
    /// influence the mail server used.
    ///
    /// The same "sending configuration" may repeat in order to limit batch size
    /// according to the `mail.session.batch.size` system parameter.
    ///
    /// Return iterators over
    ///     mail_server_id, email_from, Records<mail.mail>.ids
    ///
    /// The Python generator is ported as a plain vector of
    /// [`SendingBatch`] items (the batches are bounded by the
    /// `mail.session.batch.size` system parameter).
    pub(crate) async fn _split_by_mail_configuration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let batches = split_by_mail_configuration_impl(recs).await?;
        let items = batches
            .into_iter()
            .map(|batch| {
                v!([
                    batch.mail_server_id,
                    batch.alias_domain_id,
                    Value::from(batch.smtp_from),
                    Value::from_vec(batch.batch_ids.into_iter().map(Value::Int).collect::<Vec<_>>()),
                ])
            })
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(items)))
    }
}

/// The body of `_split_by_mail_configuration` (mail_mail.py:593).
pub(crate) async fn split_by_mail_configuration_impl(recs: &Records) -> OdooResult<Vec<SendingBatch>> {
    // Python: `mail_values = self.with_context(prefetch_fields=False).read(
    //              ['id', 'email_from', 'mail_server_id', 'record_alias_domain_id'])`
    let mail_values = recs
        .with_context(vals! {"prefetch_fields": false})
        .read(Some(&["id", "email_from", "mail_server_id", "record_alias_domain_id"]), "")
        .await?;
    // Python: `all_mail_servers = self.env['ir.mail_server'].sudo().search([], order='sequence, id')`
    let all_mail_servers = recs
        .model("ir.mail_server")
        .sudo(true)
        .search(&v!([]), 0, None, Some("sequence, id"))
        .await?;

    // First group the <mail.mail> per mail_server_id, per alias_domain (if no server) and per email_from.
    // Python's `group_per_email_from` is keyed by `(mail_server_id, alias_domain_id,
    // email_from, allowed_mail_servers)` — the recordset key reads as the ids
    // of the filtered servers here.
    let mut group_per_email_from: Vec<((Option<i64>, Option<i64>, String, Vec<i64>), Vec<i64>)> = Vec::new();
    for (mail, values) in recs.iter().zip(mail_values.iter()) {
        // protect against ill-formatted email_from when formataddr was used on an already formatted email
        let emails_from =
            email_split_and_format_normalize(values.get("email_from").and_then(Value::as_str).unwrap_or_default());
        let email_from = emails_from.first().cloned().unwrap_or_else(|| {
            values.get("email_from").and_then(Value::as_str).unwrap_or_default().to_string()
        });
        let key_mail_server_id = values.get("mail_server_id").and_then(Value::as_i64);
        let key_alias_domain_id = values.get("record_alias_domain_id").and_then(Value::as_i64);
        // Python: `mail._filter_mail_mail_servers(all_mail_servers)` — the servers
        // travel as ids and come back as ids (see `_filter_mail_mail_servers`).
        let allowed = into_value(
            mail.call("_filter_mail_mail_servers", &[rec_ids_value(&all_mail_servers)?], &Object::new()).await?,
        );
        let allowed_mail_servers: Vec<i64> = ids_of_value(&allowed).iter().filter_map(|id| id.as_i64()).collect();
        let key = (key_mail_server_id, key_alias_domain_id, email_from, allowed_mail_servers);
        let mail_id = db_id(&mail.id()?)?;
        match group_per_email_from.iter_mut().find(|(k, _)| *k == key) {
            Some((_, ids)) => ids.push(mail_id),
            None => group_per_email_from.push((key, vec![mail_id])),
        }
    }

    let mut group_per_smtp_from: Vec<((Option<i64>, Option<i64>, String), Vec<i64>)> = Vec::new();
    for ((mail_server_id, alias_domain_id, email_from, allowed_mail_servers), mail_ids) in group_per_email_from {
        let (mail_server_id, smtp_from) = if mail_server_id.is_none() {
            // Python: `mail_server = self.env['ir.mail_server']` — with the
            // alias-domain context keys when an alias domain is set.
            let mut mail_server = recs.model("ir.mail_server");
            if let Some(alias_domain_id) = alias_domain_id {
                let alias_domain = recs.model("mail.alias.domain").sudo(true).browse(alias_domain_id);
                mail_server = mail_server.with_context(vals! {
                    "domain_notifications_email": alias_domain.get("default_from_email").await?,
                    "domain_bounce_address": alias_domain.get("bounce_email").await?,
                });
            }
            // Python: `mail_server, smtp_from = mail_server._find_mail_server(email_from,
            //              allowed_mail_servers)` — the base unit returns
            // `[mail_server_ids | [], email_from | null]` over the `Value`
            // boundary (see its status file).
            let (found_ids, found_from) =
                find_mail_server(&mail_server, &email_from, &allowed_mail_servers).await?;
            (found_ids.first().copied(), found_from.unwrap_or_else(|| email_from.clone()))
        } else {
            (mail_server_id, email_from.clone())
        };

        match group_per_smtp_from
            .iter_mut()
            .find(|(k, _)| *k == (mail_server_id, alias_domain_id, smtp_from.clone()))
        {
            Some((_, ids)) => ids.extend(mail_ids),
            None => group_per_smtp_from.push(((mail_server_id, alias_domain_id, smtp_from), mail_ids)),
        }
    }

    // Python: `batch_size = self.env['ir.config_parameter'].sudo().get_int(
    //              'mail.session.batch.size') or 1000`
    let icp_batch_size = into_value(
        recs.model("ir.config_parameter")
            .sudo(true)
            .call("get_int", &[v!("mail.session.batch.size")], &Object::new())
            .await?,
    )
    .to_i64()
    .unwrap_or(0);
    let batch_size = if icp_batch_size != 0 { icp_batch_size } else { 1_000 } as usize;
    let mut batches = Vec::new();
    for ((mail_server_id, alias_domain_id, smtp_from), record_ids) in group_per_smtp_from {
        // Python: `for batch_ids in tools.split_every(batch_size, record_ids)`
        for batch_ids in odoo_tools::misc::split_every(batch_size, record_ids) {
            batches.push(SendingBatch {
                mail_server_id: mail_server_id.map(Value::Int).unwrap_or(Value::Bool(false)),
                alias_domain_id: alias_domain_id.map(Value::Int).unwrap_or(Value::Bool(false)),
                smtp_from: smtp_from.clone(),
                batch_ids,
            });
        }
    }
    Ok(batches)
}

/// `mail_server._find_mail_server(email_from, allowed_mail_servers)` — the
/// base unit's `_find_mail_server` returns `[mail_server_ids | [],
/// email_from | null]` over the `Value` boundary (see its status file).
async fn find_mail_server(
    mail_server: &Records,
    email_from: &str,
    allowed_mail_servers: &[i64],
) -> OdooResult<(Vec<i64>, Option<String>)> {
    let ret = mail_server
        .call(
            "_find_mail_server",
            &[
                Value::from(email_from),
                Value::from_vec(allowed_mail_servers.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()),
            ],
            &Object::new(),
        )
        .await?;
    let value = ret_value(ret, "ir.mail_server._find_mail_server")?;
    let parts = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("_find_mail_server did not return a pair"))?;
    let server_ids = parts
        .first()
        .and_then(Value::as_slice)
        .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let smtp_from = parts.get(1).and_then(|v| v.as_str()).map(str::to_string);
    Ok((server_ids, smtp_from))
}

method! {
    /// `_split_by_delayed_batch(self, mail_server)` (mail_mail.py:644): To not
    /// flag personal email servers as spam, we throttle them at X emails /
    /// minutes.
    ///
    /// The mail server travels through the dynamic call as its id (a
    /// recordset cannot cross the `Value` boundary); the port returns the
    /// recordset of the mails to send now.
    pub(crate) async fn _split_by_delayed_batch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_server: Value = p.get("mail_server", Value::Bool(false))?;
        p.done()?;
        let mail_server = recs.env().model("ir.mail_server").browse(ids_of_value(&mail_server));
        let to_send = split_by_delayed_batch_impl(recs, &mail_server).await?;
        Ok(Ret::Records(to_send))
    }
}

/// The body of `_split_by_delayed_batch` (mail_mail.py:644).
pub(crate) async fn split_by_delayed_batch_impl(recs: &Records, mail_server: &Records) -> OdooResult<Records> {
    if mail_server.is_empty() || !mail_server.get("owner_user_id").await?.is_truthy() {
        return Ok(recs.clone());
    }

    // Python: `MAX_SEND = mail_server._get_personal_mail_servers_limit()`
    let max_send = ret_value(
        mail_server.call("_get_personal_mail_servers_limit", &[], &Object::new()).await?,
        "ir.mail_server._get_personal_mail_servers_limit",
    )?
    .to_i64()
    .unwrap_or(0);

    // Python: `current_minute = datetime.datetime.now().replace(second=0, microsecond=0)`
    let now = chrono::Local::now().naive_local();
    let current_minute = now
        .with_second(0)
        .and_then(|dt| dt.with_nanosecond(0))
        .ok_or_else(|| OdooError::internal("invalid current minute"))?;
    // Python: `server_limit_minute = mail_server.owner_limit_time if mail_server.owner_limit_time
    //              else current_minute - relativedelta(minutes=1)`
    let owner_limit_time = mail_server.get("owner_limit_time").await?;
    let mut server_limit_minute = if owner_limit_time.is_truthy() {
        owner_limit_time.as_datetime().ok_or_else(|| OdooError::internal("invalid owner_limit_time"))?
    } else {
        odoo_tools::date_utils::RelativeDelta::minutes(-1)
            .try_apply_to_datetime(current_minute)
            .ok_or_else(|| OdooError::internal("invalid current minute"))?
    };

    if server_limit_minute < current_minute {
        // Server limit is old, we can send up to the limit
        server_limit_minute = current_minute;
        mail_server.set("owner_limit_time", Value::Datetime(current_minute)).await?;
        mail_server.set("owner_limit_count", Value::Int(0)).await?;
    } else if server_limit_minute > current_minute {
        // Should not happen except if we manually write on the field
        mail_server.set("owner_limit_time", Value::Datetime(current_minute)).await?;
        mail_server.set("owner_limit_count", Value::Int(0)).await?;
        log::error!(
            target: super::LOGGER_NAME,
            "Mail: invalid owner_limit_time {} > {} for {}",
            server_limit_minute,
            current_minute,
            mail_server.get("name").await?,
        );
    }

    // Send the oldest mails in priority if the CRON is late
    let mut to_send = recs.browse(());
    let mut to_delay = recs.browse(());
    // Python: `notifs = self.env['mail.notification'].sudo().search([...])`
    let notifs = recs
        .model("mail.notification")
        .sudo(true)
        .search(
            &v!([
                v!(["notification_type", "=", "email"]),
                v!(["mail_mail_id", "in", rec_ids_value(recs)?]),
                v!(["notification_status", "not in", v!(["sent", "canceled"])]),
            ]),
            0,
            None,
            None,
        )
        .await?;
    // Python: `for mail in self.sorted(lambda k: (k.create_date, k.id))`
    let sorted = recs
        .sorted_by(
            |mail| {
                Box::pin(async move {
                    let create_date = mail.get("create_date").await?;
                    let id = mail.id()?.as_i64().unwrap_or(0);
                    Ok(Value::Tuple(vec![create_date, Value::Int(id)]))
                })
            },
            false,
        )
        .await?;
    for mail in sorted.iter() {
        // sudo: recipients: record rules can hide cross-company recipients from the user sending the mail
        let recipient_ids = mail.sudo(true).recs("recipient_ids").await?;
        let recipient_cc_ids = mail.sudo(true).recs("recipient_cc_ids").await?;
        let recipients_ids: Vec<i64> = recipient_ids.int_ids()?;
        let all_recipients_ids = recipient_ids.union_one(&recipient_cc_ids)?.int_ids()?;
        let owner_limit_count = mail_server.get("owner_limit_count").await?.to_i64().unwrap_or(0);
        if owner_limit_count >= max_send {
            to_delay = to_delay.union_one(&mail)?;
        } else if owner_limit_count + (all_recipients_ids.len() as i64).max(1) > max_send {
            // Because we split for each recipient, if we want to
            // respect the limit we have to create new mails
            // (the first one keep the email_to and the email_cc
            // so it might send 2 emails instead of 1,
            // see `_prepare_outgoing_list`)
            let to_keep = (max_send - owner_limit_count) as usize;
            let current_recipients_ids = &all_recipients_ids[..to_keep.min(all_recipients_ids.len())];
            let delayed_recipients_ids = &all_recipients_ids[to_keep.min(all_recipients_ids.len())..];
            // Python: `new_mail = mail.with_user(mail.create_uid).sudo().copy({
            //     'headers': mail.headers,
            //     'mail_message_id': mail.mail_message_id.id,
            //     'recipient_ids': [(4, rid) for rid in current_recipients_ids if rid in recipients_ids],
            //     'recipient_cc_ids': [(4, rid) for rid in current_recipients_ids if rid not in recipients_ids],
            // })`
            let create_uid = mail.recs("create_uid").await?;
            let default = vals! {
                "headers": mail.get("headers").await?,
                "mail_message_id": mail.get("mail_message_id").await?,
                "recipient_ids": Value::from_vec(
                    current_recipients_ids
                        .iter()
                        .filter(|rid| recipients_ids.contains(rid))
                        .map(|rid| v!([4, *rid]))
                        .collect::<Vec<_>>(),
                ),
                "recipient_cc_ids": Value::from_vec(
                    current_recipients_ids
                        .iter()
                        .filter(|rid| !recipients_ids.contains(rid))
                        .map(|rid| v!([4, *rid]))
                        .collect::<Vec<_>>(),
                ),
            };
            let new_mail = mail
                .with_user(create_uid.int_ids()?.first().copied().unwrap_or(0))
                .sudo(true)
                .copy(Some(default))
                .await?;
            // sudo: as user, links to inaccessible recipients would be kept, sending to them twice
            // Python: `mail.sudo().write({...})`
            mail.sudo(true)
                .write(vals! {
                    "recipient_ids": Value::from_vec(
                        delayed_recipients_ids
                            .iter()
                            .filter(|rid| recipients_ids.contains(rid))
                            .map(|rid| v!([6, 0, v!([*rid])]))
                            .collect::<Vec<_>>(),
                    ),
                    "recipient_cc_ids": Value::from_vec(
                        delayed_recipients_ids
                            .iter()
                            .filter(|rid| !recipients_ids.contains(rid))
                            .map(|rid| v!([6, 0, v!([*rid])]))
                            .collect::<Vec<_>>(),
                    ),
                    "email_cc": false,
                    "email_to": false,
                })
                .await?;
            // Python: `mail_server.owner_limit_count += to_keep or 1`
            let to_keep_value = if to_keep != 0 { to_keep as i64 } else { 1 };
            mail_server
                .set(
                    "owner_limit_count",
                    Value::Int(mail_server.get("owner_limit_count").await?.to_i64().unwrap_or(0) + to_keep_value),
                )
                .await?;
            // Python: `notifs.filtered(lambda n: n.mail_mail_id == mail
            //              and n.res_partner_id.id in current_recipients_ids).mail_mail_id = new_mail`
            let mail_id = db_id(&mail.id()?)?;
            let current: Vec<i64> = current_recipients_ids.to_vec();
            let concerned = notifs
                .filtered(|n| {
                    let current = current.clone();
                    Box::pin(async move {
                        let n_mail = n.get("mail_mail_id").await?;
                        let n_partner = n.get("res_partner_id").await?;
                        Ok(n_mail.to_i64() == Some(mail_id) && current.contains(&n_partner.to_i64().unwrap_or(0)))
                    })
                })
                .await?;
            concerned
                .set(
                    "mail_mail_id",
                    new_mail.id()?.as_i64().map(Value::Int).unwrap_or(Value::Bool(false)),
                )
                .await?;
            to_send = to_send.union_one(&new_mail)?;
            to_delay = to_delay.union_one(&mail)?;
        } else {
            to_send = to_send.union_one(&mail)?;
            // Python: `mail_server.owner_limit_count += len(all_recipients_ids) or 1`
            mail_server
                .set(
                    "owner_limit_count",
                    Value::Int(
                        mail_server.get("owner_limit_count").await?.to_i64().unwrap_or(0)
                            + (all_recipients_ids.len() as i64).max(1),
                    ),
                )
                .await?;
        }
    }

    // Delay if necessary
    if !to_delay.is_empty() {
        let mut owner_limit_count = mail_server.get("owner_limit_count").await?.to_i64().unwrap_or(0);
        let mut scheduled_dates = Vec::new();
        for mail in to_delay.iter() {
            // Python: `recipient_count = len(mail.sudo().recipient_ids | mail.sudo().recipient_cc_ids) or 1`
            let recipient_count = mail
                .sudo(true)
                .recs("recipient_ids")
                .await?
                .union_one(&mail.sudo(true).recs("recipient_cc_ids").await?)?
                .len() as i64;
            let recipient_count = recipient_count.max(1);
            if owner_limit_count < max_send {
                owner_limit_count += recipient_count;
            } else {
                owner_limit_count = recipient_count;
                // Python: `server_limit_minute += relativedelta(minutes=1)`
                server_limit_minute = odoo_tools::date_utils::RelativeDelta::minutes(1)
                    .try_apply_to_datetime(server_limit_minute)
                    .ok_or_else(|| OdooError::internal("invalid server limit minute"))?;
            }

            // Python: `mail.scheduled_date = server_limit_minute`
            mail.set("scheduled_date", Value::Datetime(server_limit_minute)).await?;
            scheduled_dates.push(server_limit_minute);
        }
        // Python: `self.env.ref('mail.ir_cron_mail_scheduler_action')._trigger(
        //              min(to_delay.mapped('scheduled_date')) + relativedelta(seconds=59))`
        let min_scheduled = scheduled_dates.iter().copied().min().unwrap_or(server_limit_minute);
        let trigger_at = odoo_tools::date_utils::RelativeDelta::seconds(59)
            .try_apply_to_datetime(min_scheduled)
            .ok_or_else(|| OdooError::internal("invalid scheduled date"))?;
        if let Some(cron) = recs.env().ref_("mail.ir_cron_mail_scheduler_action", true).await? {
            cron.call("_trigger", &[Value::Datetime(trigger_at)], &Object::new()).await?;
        }
    }

    log::info!(
        target: super::LOGGER_NAME,
        "Mail: personal server {}: {} emails about to be sent / {} emails delayed",
        mail_server.get("name").await?,
        to_send.len(),
        to_delay.len(),
    );
    Ok(to_send)
}

// ---------------------------------------------------------------------------
// `send` (mail_mail.py:762) and `_send` (mail_mail.py:835)
// ---------------------------------------------------------------------------

method! {
    /// `send(self, auto_commit=False, raise_exception=False,
    /// post_send_callback=None)` (mail_mail.py:762): Sends the selected emails
    /// immediately, ignoring their current state (mails that have already been
    /// sent should not be passed unless they should actually be re-sent).
    /// Emails successfully delivered are marked as 'sent', and those
    /// that fail to be deliver are marked as 'exception', and the
    /// corresponding error mail is output in the server logs.
    ///
    /// :param bool auto_commit: whether to force a commit of the mail status
    ///     after sending each mail (meant only for scheduler processing);
    ///     should never be True during normal transactions (default: False)
    /// :param bool raise_exception: whether to raise an exception if the
    ///     email sending process has failed
    /// :param post_send_callback: an optional function, called as
    ///     ``post_send_callback(ids, force=False)``, with the mail ids that
    ///     have been sent; calls with redundant ids are possible
    /// :return: True
    ///
    /// The `post_send_callback` argument is a callable in Python; a `Value`
    /// cannot carry one (contract §14), so callers needing it use the
    /// internal [`send_impl`] (the registered method raises when a callback
    /// is passed over the wire).
    pub(crate) async fn send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let auto_commit: bool = p.get("auto_commit", false)?;
        let raise_exception: bool = p.get("raise_exception", false)?;
        let post_send_callback: Option<Value> = p.opt("post_send_callback")?;
        p.done()?;
        if post_send_callback.is_some() {
            return Err(OdooError::internal(
                "post_send_callback is a callable and cannot cross the Value boundary (integration: use send_impl)",
            ));
        }
        send_impl(recs, auto_commit, raise_exception, None).await?;
        Ok(Ret::Value(Value::Bool(true)))
    }
}

/// The body of `send` (mail_mail.py:762). `smtp_session` is the live-session
/// slot: the base unit's `_connect__` returns `None` over the `Value`
/// boundary, so the port never holds a session here (deviation, status file).
pub(crate) async fn send_impl(
    recs: &Records,
    auto_commit: bool,
    raise_exception: bool,
    post_send_callback: Option<PostSendCallback>,
) -> OdooResult<()> {
    for batch in split_by_mail_configuration_impl(recs).await? {
        let SendingBatch { mail_server_id, alias_domain_id, smtp_from, batch_ids } = batch;
        // Python: `mail_server = self.env["ir.mail_server"].browse(mail_server_id)`
        let mail_server = recs.env().model("ir.mail_server").browse(ids_of_value(&mail_server_id));

        let mut batch_ids = batch_ids;
        if !mail_server.is_empty() && mail_server.get("owner_user_id").await?.is_truthy() {
            // Throttle the sending that use personal mail servers
            // Python: `batch_ids = self.browse(batch_ids)._split_by_delayed_batch(mail_server).ids`
            let delayed = match recs
                .browse(batch_ids.clone())
                .call("_split_by_delayed_batch", &[mail_server_id.clone()], &Object::new())
                .await?
            {
                Ret::Records(delayed) => delayed,
                Ret::None => recs.browse(()),
                Ret::Value(_) => {
                    return Err(OdooError::internal("_split_by_delayed_batch did not return a recordset"))
                }
            };
            batch_ids = delayed.int_ids()?;
            if batch_ids.is_empty() {
                continue;
            }
        }

        // Python: `smtp_session = None; try: smtp_session = self.env['ir.mail_server']._connect__(
        //              mail_server_id=mail_server_id, smtp_from=smtp_from)` —
        // the live session cannot cross the `Value` boundary; `_connect__` is
        // called for its parameter resolution and side effects and returns
        // `None` (deviation, status file).
        let smtp_result = recs
            .model("ir.mail_server")
            .call(
                "_connect__",
                &[],
                &vals! {"mail_server_id": mail_server_id.clone(), "smtp_from": Value::from(smtp_from.as_str())},
            )
            .await;
        let smtp_session = match smtp_result {
            Ok(ret) => into_value(ret),
            Err(err) => {
                if raise_exception {
                    // To be consistent and backward compatible with mail_mail.send() raised
                    // exceptions, it is encapsulated into an Odoo MailDeliveryException
                    return Err(mail_delivery_exception("Unable to connect to SMTP Server", &err.to_string()));
                }
                // Python: `batch.write({'state': 'exception', 'failure_reason':
                //              tools.exception_to_unicode(exc)})`
                let batch = recs.browse(batch_ids.clone());
                batch
                    .write(vals! {
                        "state": "exception",
                        "failure_reason": Value::from(err.to_string()),
                    })
                    .await?;
                batch
                    .call(
                        "_postprocess_sent_message",
                        &[],
                        &vals! {
                            "success_pids": v!([]),
                            "success_emails": v!([]),
                            "failure_type": "mail_smtp",
                        },
                    )
                    .await?;
                continue;
            }
        };
        // Python: `finally: if smtp_session: smtp_session.quit()` — the port
        // holds no live session over the `Value` boundary; nothing to close.
        let _ = smtp_session;

        // Python: `self.browse(batch_ids)._send(auto_commit=..., raise_exception=...,
        //              smtp_session=..., alias_domain_id=..., mail_server=...,
        //              post_send_callback=post_send_callback)`
        send_batch(recs, &batch_ids, auto_commit, raise_exception, &alias_domain_id, &mail_server, post_send_callback.clone())
            .await?;
        if !current_test() {
            log::info!(
                target: super::LOGGER_NAME,
                "Processed batch of {} mail.mail records via mail server ID #{}",
                batch_ids.len(),
                mail_server_id,
            );
        }
    }
    Ok(())
}

/// `self.browse(batch_ids)._send(...)` (mail_mail.py:802): the batch send is
/// dispatched dynamically (mass_mailing overrides `_send`); the mail server
/// travels as its id and the callback runs after the batch, as `_send` does.
#[allow(clippy::too_many_arguments)]
async fn send_batch(
    recs: &Records,
    batch_ids: &[i64],
    auto_commit: bool,
    raise_exception: bool,
    alias_domain_id: &Value,
    mail_server: &Records,
    post_send_callback: Option<PostSendCallback>,
) -> OdooResult<()> {
    let batch = recs.browse(batch_ids.to_vec());
    batch
        .call(
            "_send",
            &[],
            &vals! {
                "auto_commit": auto_commit,
                "raise_exception": raise_exception,
                "alias_domain_id": alias_domain_id.clone(),
                "mail_server": rec_ids_value(mail_server)?,
            },
        )
        .await?;
    // Python: the end of `_send`: `if post_send_callback: post_send_callback(self.ids)`
    if let Some(callback) = post_send_callback {
        callback(batch_ids).await?;
    }
    Ok(())
}

method! {
    /// `_send(self, auto_commit=False, raise_exception=False,
    /// smtp_session=None, alias_domain_id=False, mail_server=False,
    /// post_send_callback=None)` (mail_mail.py:835).
    ///
    /// The `mail_server` argument travels as its id (a recordset cannot cross
    /// the `Value` boundary); `smtp_session` is always falsy over the `Value`
    /// boundary (see the module docs); `post_send_callback` cannot cross it at
    /// all (the callers needing it use [`send_impl`]).
    pub(crate) async fn _send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let auto_commit: bool = p.get("auto_commit", false)?;
        let raise_exception: bool = p.get("raise_exception", false)?;
        let smtp_session: Value = p.get("smtp_session", Value::Bool(false))?;
        let alias_domain_id: Value = p.get("alias_domain_id", Value::Bool(false))?;
        let mail_server: Value = p.get("mail_server", Value::Bool(false))?;
        let post_send_callback: Option<Value> = p.opt("post_send_callback")?;
        p.done()?;
        if post_send_callback.is_some() {
            return Err(OdooError::internal(
                "post_send_callback is a callable and cannot cross the Value boundary (integration: use send_impl)",
            ));
        }
        let _ = smtp_session; // always falsy over the Value boundary (see the module docs)
        // Python: `IrMailServer = self.env['ir.mail_server']`
        let ir_mail_server = recs.model("ir.mail_server");
        // Python: `if IrMailServer._disable_send(): return True` — during
        // testing skip sending e-mails unless monkeypatched
        if into_value(ir_mail_server.call("_disable_send", &[], &Object::new()).await?).is_truthy() {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        // check that every email is allowed on this mail server
        let mail_server_recs = recs.env().model("ir.mail_server").browse(ids_of_value(&mail_server));
        if !mail_server_recs.is_empty() {
            let allowed = into_value(recs.call("_filter_mail_mail_servers", &[mail_server.clone()], &Object::new()).await?);
            if !allowed.is_truthy() {
                return Err(OdooError::user("Unauthorized server for some of the sending mails."));
            }
        }
        // Only retrieve recipient followers of the mails if needed
        // Python: `mails_with_unfollow_link = self.filtered(lambda m: m.body_html
        //              and '/mail/unfollow' in m.body_html)`
        let mails_with_unfollow_link = recs
            .filtered(|m| {
                Box::pin(async move {
                    let body_html = m.get("body_html").await?;
                    Ok(body_html.is_truthy()
                        && body_html.as_str().is_some_and(|body| body.contains("/mail/unfollow")))
                })
            })
            .await?;
        // Python: `doc_to_followers = self.env['mail.followers']._get_mail_doc_to_followers(
        //              mails_with_unfollow_link.ids)` — the port's result is keyed
        // by ``"{model},{doc_id}"`` (see `_personalize_outgoing_body`).
        let doc_to_followers = into_value(
            recs.model("mail.followers")
                .call("_get_mail_doc_to_followers", &[rec_ids_value(&mails_with_unfollow_link)?], &Object::new())
                .await?,
        );

        let ids = recs.int_ids()?;
        for mail_id in &ids {
            let mut success_pids: Vec<i64> = Vec::new();
            let mut success_emails: Vec<String> = Vec::new();
            let mut failure_reason: Option<String> = None;
            let mut failure_type: Option<String> = None;
            // separate variable for logging in case of postgres failure
            let mut message_id: Option<String> = None;
            let mail = recs.browse(vec![*mail_id]);
            let outcome = send_one_mail(
                recs,
                &mail,
                &ir_mail_server,
                &alias_domain_id,
                &mail_server_recs,
                &doc_to_followers,
                &mut success_pids,
                &mut success_emails,
                &mut failure_reason,
                &mut failure_type,
                &mut message_id,
            )
            .await;
            if let Err(err) = outcome {
                // Python: `except MemoryError: ... raise` — a transient memory
                // error bubbles up; the port has no MemoryError distinction.
                // Python: `except (psycopg2.Error, smtplib.SMTPServerDisconnected):
                //              ... raise` — an unusable cursor or SMTP session is
                // re-raised (the port re-raises the SQL errors the same way;
                // see `is_hard_failure`).
                if is_hard_failure(&err) {
                    log::error!(
                        target: super::LOGGER_NAME,
                        "Exception while processing mail with ID {} and Msg-Id {}.",
                        Value::Int(*mail_id),
                        message_id.clone().map(Value::from).unwrap_or(Value::Bool(false)),
                    );
                    return Err(err);
                }
                handle_send_error(
                    &mail,
                    err,
                    &success_pids,
                    &success_emails,
                    &mut failure_reason,
                    &mut failure_type,
                    raise_exception,
                )
                .await?;
            }
            // Python: `if auto_commit is True: if post_send_callback:
            //              post_send_callback([mail_id]); self.env.cr.commit()`
            if auto_commit {
                recs.env().cr().commit().await?;
            }
        }
        // Python: `if post_send_callback: post_send_callback(self.ids)` — the
        // registered method carries no callback (see the docstring).
        Ok(Ret::Value(Value::Bool(true)))
    }
}

/// Python: `except (psycopg2.Error, smtplib.SMTPServerDisconnected): raise` —
/// a database error means the cursor is unusable and the error is re-raised.
/// (A disconnected SMTP session reads as a generic internal error in the port;
/// see the status file.)
fn is_hard_failure(err: &OdooError) -> bool {
    matches!(err, OdooError::Sql(_))
}

/// The body of one mail of the `_send` loop (mail_mail.py:857-994): from the
/// `mail = self.browse(mail_id)` up to
/// `mail._postprocess_sent_message(...)`. The Python `continue` on a
/// non-outgoing mail reads as an early `Ok(())`.
#[allow(clippy::too_many_arguments)]
async fn send_one_mail(
    recs: &Records,
    mail: &Records,
    ir_mail_server: &Records,
    alias_domain_id: &Value,
    mail_server: &Records,
    doc_to_followers: &Value,
    success_pids: &mut Vec<i64>,
    success_emails: &mut Vec<String>,
    failure_reason: &mut Option<String>,
    failure_type: &mut Option<String>,
    message_id: &mut Option<String>,
) -> OdooResult<()> {
    // Python: `if mail.state != 'outgoing': continue`
    if mail.get("state").await? != v!("outgoing") {
        return Ok(());
    }
    // Record rules can hide recipients (e.g. other companies): read them as sudo.
    // Python: `no_recipients = (not (mail.email_to or '').strip() and not mail.sudo().recipient_ids
    //              and not (mail.email_cc or '').strip() and not mail.sudo().recipient_cc_ids)`
    let email_to = mail.get("email_to").await?;
    let email_cc = mail.get("email_cc").await?;
    let no_recipients = !email_to.as_str().is_some_and(|s| !s.trim().is_empty())
        && mail.sudo(true).recs("recipient_ids").await?.is_empty()
        && !email_cc.as_str().is_some_and(|s| !s.trim().is_empty())
        && mail.sudo(true).recs("recipient_cc_ids").await?.is_empty();

    *message_id = mail.get("message_id").await?.as_str().map(str::to_string);
    // Writing on the mail object may fail (e.g. lock on user) which
    // would trigger a rollback *after* actually sending the email.
    // To avoid sending twice the same email, provoke the failure earlier
    mail.write(vals! {
        "state": "exception",
        "failure_reason": Value::from(if no_recipients {
            ir_mail_server_constants::NO_VALID_RECIPIENT.to_string()
        } else {
            // Python: `self.env._('Error without exception. Probably due to sending
            //              an email without computed recipients.')`
            "Error without exception. Probably due to sending an email without computed recipients.".to_string()
        }),
        "failure_type": Value::from(if no_recipients { "mail_email_missing" } else { "unknown" }),
    })
    .await?;
    // Update notification in a transient exception state to avoid concurrent
    // update in case an email bounces while sending all emails related to current
    // mail record.
    let notifs = recs
        .model("mail.notification")
        .search(
            &v!([
                v!(["notification_type", "=", "email"]),
                v!(["mail_mail_id", "in", rec_ids_value(mail)?]),
                v!(["notification_status", "not in", v!(["sent", "canceled"])]),
            ]),
            0,
            None,
            None,
        )
        .await?;
    if !notifs.is_empty() {
        notifs
            .sudo(true)
            .write(vals! {
                "notification_status": "exception",
                "failure_type": "unknown",
                // Python: `self.env._('Error without exception. Probably due to concurrent
                //              access update of notification records. Please see with an administrator.')`
                "failure_reason": "Error without exception. Probably due to concurrent access update of notification records. Please see with an administrator.",
            })
            .await?;
        // `test_mail_bounce_during_send`, force immediate update to obtain the lock.
        // see rev. 56596e5240ef920df14d99087451ce6f06ac6d36
        notifs
            .flush_recordset(Some(&["notification_status", "failure_type", "failure_reason"]))
            .await?;
    }

    // protect against ill-formatted email_from when formataddr was used on an already formatted email
    let email_from_raw = mail.get("email_from").await?.to_string();
    let emails_from = email_split_and_format_normalize(&email_from_raw);
    let email_from = emails_from.first().cloned().unwrap_or(email_from_raw);

    // build an RFC2822 email.message.Message object and send it without queuing
    // Python: `res = None`
    let mut res: Option<String> = None;
    // TDE note: could be great to pre-detect missing to/cc and skip sending it
    // to go directly to failed state update
    let out_mail_server = if mail_server.is_empty() {
        rec_ids_value(&mail.recs("mail_server_id").await?)?
    } else {
        rec_ids_value(mail_server)?
    };
    let email_list_value = into_value(
        mail.call(
            "_prepare_outgoing_list",
            &[],
            &vals! {
                "mail_server": out_mail_server,
                "doc_to_followers": doc_to_followers.clone(),
            },
        )
        .await?,
    );
    let email_list = email_list_value
        .as_slice()
        .map(<[Value]>::to_vec)
        .ok_or_else(|| OdooError::internal("_prepare_outgoing_list did not return a list"))?;

    // send each sub-email
    for email_value in &email_list {
        let mut email = email_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_prepare_outgoing_list entries must be dicts"))?;
        // give indication to 'send_mail' about emails already considered
        // as being valid
        // Python: `email_to_normalized = email.pop('email_to_normalized', [])`
        let email_to_normalized: Vec<i64> = email
            .shift_remove("email_to_normalized")
            .map(|v| v.to_ids().unwrap_or_default())
            .unwrap_or_default();
        let validated_to =
            Value::from_vec(email_to_normalized.iter().map(|id| Value::from(*id)).collect::<Vec<_>>());
        // if given, contextualize sending using alias domains
        let send_ir_mail_server = if alias_domain_id.is_truthy() {
            let alias_domain = recs.env().model("mail.alias.domain").sudo(true).browse(ids_of_value(alias_domain_id));
            // Python: `email['headers'].get('Return-Path') or alias_domain.bounce_email`
            let bounce = match email
                .get("headers")
                .and_then(|headers| headers.get("Return-Path"))
                .cloned()
                .filter(Value::is_truthy)
            {
                Some(return_path) => return_path,
                None => alias_domain.get("bounce_email").await?,
            };
            ir_mail_server.with_context(vals! {
                "domain_notifications_email": alias_domain.get("default_from_email").await?,
                "domain_bounce_address": bounce,
                "send_validated_to": validated_to.clone(),
            })
        } else {
            ir_mail_server.with_context(vals! {
                "send_validated_to": validated_to.clone(),
            })
        };
        // Python: `msg = SendIrMailServer._build_email__(email_from=..., email_to=..., ...)`
        // — the message travels as its raw RFC 2822 bytes (the base unit's
        // `Value` protocol).
        let msg = into_value(
            send_ir_mail_server
                .call(
                    "_build_email__",
                    &[],
                    &vals! {
                        "email_from": Value::from(email_from.as_str()),
                        "email_to": email.get("email_to").cloned().unwrap_or(Value::Bool(false)),
                        "subject": email.get("subject").cloned().unwrap_or(Value::Bool(false)),
                        "body": email.get("body").cloned().unwrap_or(Value::Bool(false)),
                        "body_alternative": email.get("body_alternative").cloned().unwrap_or(Value::Bool(false)),
                        "email_cc": email.get("email_cc").cloned().unwrap_or(Value::Bool(false)),
                        "reply_to": email.get("reply_to").cloned().unwrap_or(Value::Bool(false)),
                        "attachments": email.get("attachments").cloned().unwrap_or(Value::Bool(false)),
                        "message_id": email.get("message_id").cloned().unwrap_or(Value::Bool(false)),
                        "references": email.get("references").cloned().unwrap_or(Value::Bool(false)),
                        "object_id": email.get("object_id").cloned().unwrap_or(Value::Bool(false)),
                        "subtype": "html",
                        "subtype_alternative": "plain",
                        "headers": email.get("headers").cloned().unwrap_or(Value::Bool(false)),
                    },
                )
                .await?,
        );
        // Python: `processing_pid = email.pop("partner_id", None)`
        let processing_pid = email.shift_remove("partner_id");
        // Python: `res = SendIrMailServer.send_email(msg, mail_server_id=mail.mail_server_id.id,
        //              smtp_session=smtp_session)` — the live session cannot
        // cross the `Value` boundary; `send_email` opens its own session when
        // none is given (the base unit's `send_email_impl` fallback).
        let mail_server_id = mail.recs("mail_server_id").await?;
        match send_ir_mail_server
            .call("send_email", &[msg], &vals! {"mail_server_id": rec_ids_value(&mail_server_id)?})
            .await
        {
            Ok(ret) => {
                let sent_id = into_value(ret);
                res = if sent_id.is_truthy() { Some(sent_id.to_string()) } else { None };
                // Python: `if processing_pid: success_pids.append(processing_pid)
                //              else: success_emails.extend(email['email_to'] or [])`
                if let Some(pid) = processing_pid.as_ref().and_then(Value::to_i64).filter(|pid| *pid != 0) {
                    success_pids.push(pid);
                } else {
                    success_emails.extend(
                        email
                            .get("email_to")
                            .and_then(Value::as_slice)
                            .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>())
                            .unwrap_or_default(),
                    );
                }
            }
            // Python: `except AssertionError as error: if str(error) == IrMailServer.NO_VALID_RECIPIENT: ...`
            Err(err) if err.to_string().contains(ir_mail_server_constants::NO_VALID_RECIPIENT) => {
                // if we have a list of void emails for email_list -> email missing, otherwise generic email failure
                let has_to = email.get("email_to").is_some_and(Value::is_truthy);
                if !has_to && failure_type.as_deref() != Some("mail_email_invalid") {
                    *failure_type = Some("mail_email_missing".to_string());
                } else {
                    *failure_type = Some("mail_email_invalid".to_string());
                }
                // Python: `failure_reason = tools.exception_to_unicode(error)`
                *failure_reason = Some(err.to_string());
                // No valid recipient found for this particular
                // mail item -> ignore error to avoid blocking
                // delivery to next recipients, if any. If this is
                // the only recipient, the mail will show as failed.
                log::info!(
                    target: super::LOGGER_NAME,
                    "Ignoring invalid recipients for mail.mail {}: {}",
                    mail.get("message_id").await?,
                    email.get("email_to").map(Value::py_repr).unwrap_or_default(),
                );
            }
            Err(err) => return Err(err),
        }
    }
    // Python: `if res: mail has been sent at least once, no major exception occurred`
    if let Some(res) = &res {
        *message_id = Some(res.clone());
        mail.write(vals! {
            "state": "sent",
            "failure_type": false,
            "failure_reason": false,
        })
        .await?;
        // Python: `if res != mail.message_id:`
        if Some(res.as_str()) != mail.get("message_id").await?.as_str() {
            // Message-Id is stored on mail.message, whose write access is based
            // on related document: do not depend on it, mail is already sent
            mail.recs("mail_message_id").await?.sudo(true).set("message_id", Value::from(res.as_str())).await?;
        }
        if !current_test() {
            // Python: `_logger.info("Mail (mail.mail) with ID %r and Message-Id %r from %r
            //              to (redacted) %s", mail.id, mail.message_id,
            //              tools.email_normalize(msg['from']), ', '.join(repr(tools.mail.email_anonymize(
            //              tools.email_normalize(m['email_to']))) for m in email_list))`
            let anonymized = email_list
                .iter()
                .map(|email| {
                    let to = email
                        .get("email_to")
                        .and_then(Value::as_slice)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|v| v.as_str().map(|m| email_normalize(m, false).unwrap_or_default()))
                                .map(|m| email_anonymize(&m, false))
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    Value::from(to).py_repr()
                })
                .collect::<Vec<_>>()
                .join(", ");
            log::info!(
                target: super::LOGGER_NAME,
                "Mail (mail.mail) with ID {} and Message-Id {} from {} to (redacted) {}",
                mail.id()?.as_i64().map(Value::Int).unwrap_or(Value::Bool(false)),
                mail.get("message_id").await?,
                email_normalize(&email_from, false).unwrap_or_default(),
                anonymized,
            );
            log::info!(target: super::LOGGER_NAME, "Total emails tried by SMTP: {}", email_list.len());
        }

        // /!\ can't use mail.state here, as mail.refresh() will cause an error
        // see revid:odo@openerp.com-20120622152536-42b2s28lvdv3odyr in 6.1
    } else {
        // Python: `if no_recipients: failure_type = 'mail_email_missing';
        //              failure_reason = IrMailServer.NO_VALID_RECIPIENT`
        let mut mail_vals = Object::new();
        if no_recipients {
            *failure_type = Some("mail_email_missing".to_string());
            *failure_reason = Some(ir_mail_server_constants::NO_VALID_RECIPIENT.to_string());
        }
        if let Some(reason) = &failure_reason {
            mail_vals.insert("failure_reason".to_string(), Value::from(reason.as_str()));
        }
        if let Some(failure) = &failure_type {
            mail_vals.insert("failure_type".to_string(), Value::from(failure.as_str()));
        }
        if !mail_vals.is_empty() {
            mail.write(mail_vals).await?;
        }
    }
    // Python: `mail._postprocess_sent_message(success_pids=..., success_emails=...,
    //              failure_type=..., failure_reason=...)`
    mail.call(
        "_postprocess_sent_message",
        &[],
        &vals! {
            "success_pids": Value::from_vec(success_pids.iter().map(|pid| Value::Int(*pid)).collect::<Vec<_>>()),
            "success_emails": Value::from_vec(success_emails.iter().map(|e| Value::from(e.as_str())).collect::<Vec<_>>()),
            "failure_reason": failure_reason.clone().map(Value::from).unwrap_or(Value::Bool(false)),
            "failure_type": failure_type.clone().map(Value::from).unwrap_or(Value::Bool(false)),
        },
    )
    .await?;
    Ok(())
}

/// The generic error path of `_send` (mail_mail.py:1010-1053): the assertion
/// codes of `ir.mail_server`, the spam marker of `MailDeliveryException`, the
/// mail update and the optional re-raise. The Python maps the AssertionError
/// `args` codes; the port matches the codes inside the error text (see the
/// status file).
#[allow(clippy::too_many_arguments)]
async fn handle_send_error(
    mail: &Records,
    err: OdooError,
    success_pids: &[i64],
    success_emails: &[String],
    failure_reason: &mut Option<String>,
    failure_type: &mut Option<String>,
    raise_exception: bool,
) -> OdooResult<()> {
    let err_text = err.to_string();
    // Python: `if isinstance(e, AssertionError): error_code = e.args[0]; ...`
    if err_text.contains(ir_mail_server_constants::NO_VALID_FROM) {
        // Python logs the failing email carried by the additional argument; the
        // port keeps the whole text.
        *failure_reason = Some(err_text.clone());
        *failure_type = Some("mail_from_invalid".to_string());
    } else if err_text.contains(ir_mail_server_constants::NO_FOUND_FROM)
        || err_text.contains(ir_mail_server_constants::NO_FOUND_SMTP_FROM)
    {
        *failure_type = Some("mail_from_missing".to_string());
    }

    // Python: `if isinstance(e, MailDeliveryException) and "OutboundSpamException" in str(e):`
    if err_text.contains("OutboundSpamException") {
        // OutboundSpamException: Outlook spam error
        *failure_type = Some("mail_spam".to_string());
    }

    // generic (unknown) error as fallback
    if failure_reason.is_none() {
        *failure_reason = Some(err_text.clone());
    }
    if failure_type.is_none() {
        *failure_type = Some("unknown".to_string());
    }

    log::error!(
        target: super::LOGGER_NAME,
        "failed sending mail (id: {}) due to {}",
        mail.id().map(|id| id.as_i64().map(Value::Int).unwrap_or(Value::Bool(false))).unwrap_or(Value::Bool(false)),
        failure_reason.clone().unwrap_or_default(),
    );
    mail.write(vals! {
        "failure_reason": Value::from(failure_reason.clone().unwrap_or_default()),
        "failure_type": Value::from(failure_type.clone().unwrap_or_default()),
        "state": "exception",
    })
    .await?;
    // Python: `mail._postprocess_sent_message(...)`
    mail.call(
        "_postprocess_sent_message",
        &[],
        &vals! {
            "success_pids": Value::from_vec(success_pids.iter().map(|pid| Value::Int(*pid)).collect::<Vec<_>>()),
            "success_emails": Value::from_vec(success_emails.iter().map(|e| Value::from(e.as_str())).collect::<Vec<_>>()),
            "failure_reason": Value::from(failure_reason.clone().unwrap_or_default()),
            "failure_type": Value::from(failure_type.clone().unwrap_or_default()),
        },
    )
    .await?;
    if raise_exception {
        // Python re-raises, wrapped into a MailDeliveryException for the
        // assertion / encoding errors (the port keeps the internal mapping of
        // the base unit).
        if err_text.contains(ir_mail_server_constants::NO_VALID_FROM) || err_text.contains("Invalid text:") {
            let value = if err_text.contains("Invalid text:") {
                format!("Invalid text: {err_text}")
            } else {
                err_text.split(". ").collect::<Vec<_>>().join(". ")
            };
            return Err(mail_delivery_exception(&value, ""));
        }
        return Err(err);
    }
    Ok(())
}
