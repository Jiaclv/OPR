//! Port of the access domain, the defaults, the compute methods and the CRUD
//! overrides of `MailMail` (`odoo/addons/mail/models/mail_mail.py`, unit
//! mail-mdl-mail_mail).

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::{db_id, into_value, rec_ids_value, ret_records, ret_value};

method! {
    /// `_access_domain(self, operation)` (mail_mail.py:38): the mails are
    /// accessible only when the linked message is (`super()._access_domain`
    /// reads the linked document through the `_inherits` delegation).
    pub(crate) async fn _access_domain(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        // Python: `if not self.env['mail.message'].has_access(operation): return Domain.FALSE`
        let has_access = into_value(
            recs.model("mail.message")
                .call("has_access", &[Value::from(operation.as_str())], &Object::new())
                .await?,
        );
        if !has_access.is_truthy() {
            return Ok(Ret::Value(Value::from_vec(Domain::false_().iter_legacy())));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `default_get(self, fields)` (mail_mail.py:43): protection for
    /// `default_type` values leaking from menu action context (e.g. for
    /// invoices). To remove when automatic context propagation is removed in
    /// web client.
    pub(crate) async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        let mut recs = recs.clone();
        // `self.env.context.get('default_type') not in self._fields['message_type'].base_field.selection`
        let default_type: Option<String> = recs.env().context().opt("default_type")?;
        if !super::MESSAGE_TYPE_SELECTION.iter().any(|(value, _)| default_type.as_deref() == Some(*value)) {
            recs = recs.with_context(vals! {"default_type": null});
        }
        // `self.env.context.get('default_state') not in self._fields['state'].base_field.selection`
        let default_state: Option<String> = recs.env().context().opt("default_state")?;
        if !super::STATE_SELECTION.iter().any(|(value, _)| default_state.as_deref() == Some(*value)) {
            recs = recs.with_context(vals! {"default_state": "outgoing"});
        }
        // Python: `return super().default_get(fields)`
        let fields = fields.iter().map(|field| Value::from(field.as_str())).collect::<Vec<_>>();
        cx.call_super(&recs, &[Value::from_vec(fields)], kwargs).await
    }
}

method! {
    /// `_post_model_setup__(self)` (mail_mail.py:111): hack to make all
    /// inherited field computed in sudo because users may not have access to
    /// all fields.
    pub(crate) async fn _post_model_setup__(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): mail_mail.py:111 mutates the composed class fields \
             (field.compute_sudo = True for every inherited field); the registry \
             hook _post_model_setup__ and mutable ModelClass fields do not exist \
             yet (unit orm-registry)"
        )
    }
}

method! {
    /// `_check_mail_server_id(self)` (mail_mail.py:119),
    /// `@api.constrains('mail_message_id', 'mail_server_id')`.
    pub(crate) async fn _check_mail_server_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mail in recs.iter() {
            let mail_server_id = mail.recs("mail_server_id").await?;
            if !mail_server_id.is_empty() {
                // Python: `mail._filter_mail_mail_servers(mail.mail_server_id)` — the
                // mail servers travel through the dynamic call as ids.
                let allowed = into_value(
                    mail.call("_filter_mail_mail_servers", &[rec_ids_value(&mail_server_id)?], &Object::new())
                        .await?,
                );
                if !allowed.is_truthy() {
                    return Err(OdooError::validation(
                        "You may not create a message using another user's mail server.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_body_content(self)` (mail_mail.py:125).
    pub(crate) async fn _compute_body_content(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mail in recs.iter() {
            let body_html = mail.get("body_html").await?;
            mail.set("body_content", body_html).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_mail_message_id_int(self)` (mail_mail.py:129).
    pub(crate) async fn _compute_mail_message_id_int(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mail in recs.iter() {
            // Python: `mail.mail_message_id_int = mail.mail_message_id.id`
            let mail_message_id = mail.get("mail_message_id").await?;
            mail.set("mail_message_id_int", mail_message_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_restricted_attachments(self)` (mail_mail.py:133),
    /// `@api.depends('attachment_ids')`: we might not have access to all the
    /// attachments of the emails. Compute the attachments we have access to,
    /// and the number of attachments we do not have access to.
    pub(crate) async fn _compute_restricted_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mail in recs.iter() {
            // Python: `mail.unrestricted_attachment_ids = mail.sudo(False).attachment_ids`
            let unrestricted = mail.sudo(false).recs("attachment_ids").await?;
            mail.set("unrestricted_attachment_ids", rec_ids_value(&unrestricted)?).await?;
            // Python: `mail.restricted_attachment_count =
            //          len(mail_sudo.attachment_ids) - len(mail.unrestricted_attachment_ids)`
            let total = mail.sudo(true).recs("attachment_ids").await?.len();
            mail.set("restricted_attachment_count", Value::from((total - unrestricted.len()) as i64)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_unrestricted_attachment_ids(self)` (mail_mail.py:143): we can
    /// only remove the attachments we have access to.
    pub(crate) async fn _inverse_unrestricted_attachment_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for mail in recs.iter() {
            let mail_sudo = mail.sudo(true);
            let all = mail_sudo.recs("attachment_ids").await?;
            // Python: `restricted_attaments = mail_sudo.attachment_ids
            //          - mail_sudo.attachment_ids.sudo(False)._filtered_access('read')`
            let readable = all.sudo(false).filtered_access("read").await?;
            let restricted = all.difference(&readable)?;
            // Python: `mail_sudo.attachment_ids = restricted_attaments | mail.unrestricted_attachment_ids`
            let unrestricted = mail.recs("unrestricted_attachment_ids").await?;
            let kept = restricted.union_one(&unrestricted)?;
            let ids = super::ids_value_list(&kept)?;
            let replace_command = v!([6, 0, Value::from_vec(ids)]);
            mail_sudo.set("attachment_ids", v!([replace_command])).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_body_content(self, operator, value)` (mail_mail.py:149).
    pub(crate) async fn _search_body_content(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: Value = p.get("operator", Value::Null)?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Python: `return [('body_html', operator, value)]`
        Ok(Ret::Value(Value::from_vec(vec![Value::Tuple(vec![
            Value::from("body_html"),
            operator,
            value,
        ])])))
    }
}

method! {
    /// `create(self, vals_list)` (mail_mail.py:152), `@api.model_create_multi`.
    pub(crate) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // the base `create` accepts a single dict; normalize to a list of dicts
        let mut vals_list: Vec<Object> = match vals_list {
            Value::Object(_) => vec![Object::from_value(&args_or_kwargs(args, kwargs, "vals_list"))?],
            _ => {
                let items = Vec::<Value>::from_value(&args_or_kwargs(args, kwargs, "vals_list"))?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in items {
                    vals_list.push(Object::from_value(&item)?);
                }
                vals_list
            }
        };
        // notification field: if not set, set if mail comes from an existing mail.message
        for values in &mut vals_list {
            if !values.contains_key("is_notification")
                && values.get("mail_message_id").is_some_and(Value::is_truthy)
            {
                values.insert("is_notification".to_string(), Value::Bool(true));
            }
            if values.get("scheduled_date").is_some_and(Value::is_truthy) {
                let parsed = super::queue::parse_scheduled_datetime_impl(
                    values.get("scheduled_date").expect("scheduled_date"),
                )?;
                values.insert(
                    "scheduled_date".to_string(),
                    match parsed {
                        Some(parsed) => Value::Datetime(parsed),
                        None => Value::Bool(false),
                    },
                );
            } else {
                values.insert("scheduled_date".to_string(), Value::Bool(false)); // void string crashes
            }
        }
        // Python: `new_mails = super().create(vals_list)`
        let new_mails = ret_records(
            cx.call_super(
                recs,
                &[Value::from_vec(
                    vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>(),
                )],
                kwargs,
            )
            .await?,
            recs,
            "super().create()",
        )?;

        let mut new_mails_w_attach = recs.browse(());
        for (mail, values) in new_mails.iter().zip(vals_list.iter()) {
            if values.get("attachment_ids").is_some_and(Value::is_truthy) {
                new_mails_w_attach = new_mails_w_attach.concat_one(&mail)?;
            }
        }
        if !new_mails_w_attach.is_empty() {
            new_mails_w_attach.recs("attachment_ids").await?.check_access("read").await?;
        }

        Ok(Ret::Records(new_mails))
    }
}

/// The raw `vals_list` argument (`Params::get` moved the bound value; the
/// single-dict normalization re-reads the caller's arrays).
fn args_or_kwargs(args: &[Value], kwargs: &Object, name: &str) -> Value {
    kwargs.get(name).cloned().unwrap_or_else(|| args.first().cloned().unwrap_or(Value::Null))
}

method! {
    /// `write(self, vals)` (mail_mail.py:174).
    pub(crate) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let mut vals = vals;
        if vals.get("scheduled_date").is_some_and(Value::is_truthy) {
            let parsed = super::queue::parse_scheduled_datetime_impl(
                vals.get("scheduled_date").expect("scheduled_date"),
            )?;
            vals.insert(
                "scheduled_date".to_string(),
                match parsed {
                    Some(parsed) => Value::Datetime(parsed),
                    None => Value::Bool(false),
                },
            );
        }
        // Python: `res = super(MailMail, self).write(vals)`
        let res = cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;
        if vals.get("attachment_ids").is_some_and(Value::is_truthy) {
            recs.recs("attachment_ids").await?.check_access("read").await?;
        }
        Ok(res)
    }
}

method! {
    /// `unlink(self)` (mail_mail.py:183): cascade-delete the parent message
    /// for all mails that are not created for a notification.
    pub(crate) async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `mail_msg_cascade_ids = [mail.mail_message_id.id for mail in self if not mail.is_notification]`
        let mut mail_msg_cascade_ids = Vec::new();
        for mail in recs.iter() {
            if !mail.get("is_notification").await?.is_truthy() {
                let mail_message_id = mail.recs("mail_message_id").await?;
                if let Some(id) = mail_message_id.ids().first() {
                    mail_msg_cascade_ids.push(db_id(id)?);
                }
            }
        }
        let res = cx.call_super(recs, args, kwargs).await?;
        if !mail_msg_cascade_ids.is_empty() {
            // standalone messages only support their mail, whose deletion was just
            // granted: do not depend on message access, based on related document
            recs.model("mail.message")
                .browse(mail_msg_cascade_ids)
                .sudo(true)
                .unlink()
                .await?;
        }
        Ok(res)
    }
}

method! {
    /// `_gc_canceled_mail_mail(self)` (mail_mail.py:193), `@api.autovacuum`:
    /// garbage collects old canceled mail.mail records as we consider nobody
    /// is going to look at them anymore, becoming noise.
    pub(crate) async fn _gc_canceled_mail_mail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `months_limit = self.env['ir.config_parameter'].sudo().get_int(
        //              "mass_mailing.cancelled_mails_months_limit", 6)`
        let months_limit = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_int", &[v!("mass_mailing.cancelled_mails_months_limit")], &vals! {"default": 6})
                .await?,
            "ir.config_parameter.get_int",
        )?
        .to_i64()
        .unwrap_or(0);
        if months_limit <= 0 {
            return Ok(Ret::None);
        }
        // Python: `history_deadline = datetime.datetime.utcnow() - relativedelta(months=months_limit)`
        // 6 months history will be kept
        let now = chrono::Utc::now().naive_utc();
        let history_deadline = odoo_tools::date_utils::RelativeDelta::months(-months_limit)
            .try_apply_to_datetime(now)
            .ok_or_else(|| OdooError::internal("relativedelta: date out of range"))?;
        let domain = v!([
            v!(["state", "=", "cancel"]),
            v!(["write_date", "<=", Value::Datetime(history_deadline)]),
        ]);
        // Python: `canceled_mails = self.with_context(active_test=False).search(
        //              [...], order="id asc", limit=10000)`
        // The 10000 limit is arbitrary, chosen a big limit so that the cleaning can be shorter and not too big so that we don't block the server
        let canceled_mails = recs
            .with_context(vals! {"active_test": false})
            .search(&domain, 0, Some(10_000), Some("id asc"))
            .await?;
        // about linked mail_message: 'is_notification' is in charge of choosing to
        // delete the mail.message or not, see MailMail.unlink()
        canceled_mails.with_context(vals! {"prefetch_fields": false}).unlink().await?;
        Ok(Ret::None)
    }
}
