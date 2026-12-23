//! Port of the EMAIL MANAGEMENT helpers of
//! `odoo/addons/mail/wizard/mail_compose_message.py` lines 1600-1668 (unit
//! mail-wiz-mail_compose_message_2): `_get_blacklist_record_ids`,
//! `_get_done_emails`, `_get_optout_emails` and `_get_recipients_data` —
//! the data the mass-mailing state processing consumes.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::mail::email_normalize;

use super::shared::{
    db_id, email_split_and_format_of, extends_mail_thread_blacklist, recipient_command_pid,
    unique_keep_order,
};

method! {
    /// `_get_blacklist_record_ids(self, mail_values_dict, recipients_info=None)`
    /// (mail_compose_message.py:1600).
    pub async fn _get_blacklist_record_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_values_dict: Object = p.get("mail_values_dict", Object::new())?;
        let recipients_info: Option<Value> = p.opt("recipients_info")?;
        p.done()?;
        // Python: `blacklisted_rec_ids = set()`
        let mut blacklisted_rec_ids: Vec<i64> = Vec::new();
        if !recs.get("use_exclusion_list").await?.is_truthy() {
            return Ok(Ret::Value(Value::from_vec(blacklisted_rec_ids.into_iter().map(|id| v!(id)))));
        }
        if recs.get("composition_mode").await?.as_str() == Some("mass_mail") {
            // Python: `self.env['mail.blacklist'].flush_model(['email', 'active'])`
            recs.model("mail.blacklist").flush_model(Some(&["email", "active"])).await?;
            // Python: `self.env.cr.execute("SELECT email FROM mail_blacklist WHERE active=true")`
            let cr = recs.env().cr();
            cr.execute("SELECT email FROM mail_blacklist WHERE active=true", &[]).await?;
            // Python: `blacklist = {x[0] for x in self.env.cr.fetchall()}`
            let blacklist: std::collections::HashSet<String> = cr
                .fetchall()
                .await?
                .into_iter()
                .filter_map(|row| row.first().and_then(Value::as_str).map(str::to_string))
                .collect();
            if blacklist.is_empty() {
                return Ok(Ret::Value(Value::Bool(false)));
            }
            // Python: `isinstance(self.env[self.model], self.pool['mail.thread.blacklist'])`
            let model = recs.get("model").await?;
            let target_model = recs.env().try_model(model.as_str().unwrap_or_default())?;
            if extends_mail_thread_blacklist(&target_model) {
                // Python:
                //   targets = self.env[self.model].browse(mail_values_dict.keys())
                //   targets.fetch(['email_normalized'])
                //   blacklisted_rec_ids.update(target.id for target in targets
                //                              if target.email_normalized in blacklist)
                let ids: Vec<Id> = mail_values_dict
                    .keys()
                    .filter_map(|key| key.parse::<i64>().ok())
                    .map(odoo_orm::identifiers::Id::Db)
                    .collect();
                let targets = target_model.browse(ids);
                targets.fetch(Some(&["email_normalized"])).await?;
                for target in targets.iter() {
                    let email_normalized = target.get("email_normalized").await?;
                    if let Some(email) = email_normalized.as_str() {
                        if blacklist.contains(email) {
                            blacklisted_rec_ids.push(db_id(&target.id()?)?);
                        }
                    }
                }
            } else if recipients_info.as_ref().is_some_and(|info| info.is_truthy()) {
                // Note that we exclude the record if at least one recipient is blacklisted (-> even if not all)
                // But as commented above: Mass mailing should always have a single recipient per record.
                let recipients_info = recipients_info.expect("checked above").as_object().cloned().unwrap_or_default();
                for (record_id, recipient_info) in &recipients_info {
                    let mail_to_normalized = recipient_info
                        .as_object()
                        .and_then(|info| info.get("mail_to_normalized"))
                        .and_then(Value::as_slice)
                        .map(|items| items.iter().map(Value::to_string).collect::<Vec<_>>())
                        .unwrap_or_default();
                    if mail_to_normalized.iter().any(|mail_to| blacklist.contains(mail_to)) {
                        if let Ok(res_id) = record_id.parse::<i64>() {
                            blacklisted_rec_ids.push(res_id);
                        }
                    }
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(blacklisted_rec_ids.into_iter().map(|id| v!(id)))))
    }
}

method! {
    /// `_get_done_emails(self, mail_values_dict)` (mail_compose_message.py:1623):
    /// hook for modules that would track already-sent mails.
    pub async fn _get_done_emails(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _mail_values_dict: Object = p.get("mail_values_dict", Object::new())?;
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_get_optout_emails(self, mail_values_dict)` (mail_compose_message.py:1626):
    /// hook for modules that would track optout emails.
    pub async fn _get_optout_emails(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _mail_values_dict: Object = p.get("mail_values_dict", Object::new())?;
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_get_recipients_data(self, mail_values_dict)` (mail_compose_message.py:1629).
    pub async fn _get_recipients_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_values_dict: Object = p.get("mail_values_dict", Object::new())?;
        p.done()?;
        // Preprocess res.partners to batch-fetch from db if recipient_ids is present
        // it means they are partners (the only object to fill get_default_recipient this way)
        // Python:
        //   recipient_pids = [recipient_command[1] for mail_values in mail_values_dict.values()
        //                     for recipient_command in mail_values.get('recipient_ids') or []
        //                     if recipient_command[1]]
        let mut recipient_pids: Vec<i64> = Vec::new();
        for mail_values in mail_values_dict.values() {
            let commands = mail_values
                .as_object()
                .and_then(|values| values.get("recipient_ids"))
                .cloned()
                .unwrap_or(Value::Bool(false));
            for command in commands.as_slice().unwrap_or_default() {
                if let Some(pid) = recipient_command_pid(command) {
                    if !recipient_pids.contains(&pid) {
                        recipient_pids.push(pid);
                    }
                }
            }
        }
        // Python:
        //   recipient_emails = {p.id: p.email for p in self.env['res.partner'].browse(set(recipient_pids))}
        //     if recipient_pids else {}
        let mut recipient_emails: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
        if !recipient_pids.is_empty() {
            let partners = recs.model("res.partner").browse(recipient_pids.iter().copied().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>());
            for partner in partners.iter() {
                let id = db_id(&partner.id()?)?;
                let email = partner.get("email").await?.to_string();
                recipient_emails.insert(id, email);
            }
        }

        let mut recipients_info = Object::new();
        for (record_id, mail_values) in &mail_values_dict {
            let values = mail_values.as_object().cloned().unwrap_or_default();
            // add email from email_to; if unrecognized email in email_to keep
            // it as used for further processing
            // Python: `mail_to = email_split_and_format(mail_values.get('email_to'))`
            let mut mail_to = email_split_and_format_of(values.get("email_to").unwrap_or(&Value::Bool(false)));
            if mail_to.is_empty() {
                if let Some(email_to) = values.get("email_to").filter(|value| value.is_truthy()) {
                    mail_to.push(email_to.to_string());
                }
            }
            // add email from recipients (res.partner)
            let commands = values.get("recipient_ids").cloned().unwrap_or(Value::Bool(false));
            for command in commands.as_slice().unwrap_or_default() {
                if let Some(pid) = recipient_command_pid(command) {
                    if let Some(email) = recipient_emails.get(&pid) {
                        mail_to.push(email.clone());
                    }
                }
            }
            // uniquify, keep ordering
            let mail_to = unique_keep_order(mail_to);
            // Python:
            //   'mail_to_normalized': [email_normalize(mail, strict=False) for mail in mail_to
            //                          if email_normalize(mail, strict=False)]
            let mail_to_normalized: Vec<Value> = mail_to
                .iter()
                .filter_map(|mail| email_normalize(mail, false))
                .map(Value::from)
                .collect();
            recipients_info.insert(
                record_id.clone(),
                Value::Object(vals!({
                    "mail_to": Value::from_vec(mail_to.iter().map(|mail| Value::from(mail.as_str())).collect::<Vec<_>>()),
                    "mail_to_normalized": Value::from_vec(mail_to_normalized),
                })),
            );
        }
        Ok(Ret::Value(Value::Object(recipients_info)))
    }
}
