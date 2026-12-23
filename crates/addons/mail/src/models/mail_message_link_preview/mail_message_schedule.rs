//! Port of `odoo/addons/mail/models/mail_message_schedule.py` (unit
//! mail-mdl-mail_message_link_preview): `MailMessageSchedule`
//! (`mail.message.schedule`), the mail message notification schedule queue.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `_logger = logging.getLogger(__name__)` (mail_message_schedule.py:11).
pub const LOGGER_NAME: &str = "odoo.addons.mail.models.mail_message_schedule";

/// `class MailMessageSchedule(models.Model)` (mail_message_schedule.py:14):
/// Mail message notification schedule queue.
///
/// This model is used to store the mail messages scheduled. So we can
/// delay the sending of the notifications. A scheduled date field already
/// exists on the <mail.mail> but it does not allow us to delay the sending
/// of the <bus.bus> notifications.
pub struct MailMessageSchedule;

impl ModelDef for MailMessageSchedule {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _name, _description, _order, _rec_name
        ModelMeta::new("mail.message.schedule")
            .description("Scheduled Message")
            .order("scheduled_datetime DESC, id DESC")
            .rec_name("mail_message_id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // mail_message_id = fields.Many2one('mail.message', string='Message',
            //     ondelete='cascade', required=True)
            FieldDef::many2one("mail_message_id", "mail.message")
                .string("Message")
                .ondelete("cascade")
                .required(true),
            // notification_parameters = fields.Text('Notification Parameter')
            FieldDef::text("notification_parameters").string("Notification Parameter"),
            // scheduled_datetime = fields.Datetime('Scheduled Send Date', required=True,
            //     help='Datetime at which notification should be sent.')
            FieldDef::datetime("scheduled_datetime")
                .string("Scheduled Send Date")
                .required(true)
                .help("Datetime at which notification should be sent."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            // @api.model
            Method::new("_send_notifications_cron", _send_notifications_cron).model(),
            Method::new("force_send", force_send),
            Method::new("_send_notifications", _send_notifications),
            // @api.model
            Method::new("_send_message_notifications", _send_message_notifications).model(),
            // @api.model
            Method::new("_update_message_scheduled_datetime", _update_message_scheduled_datetime).model(),
            Method::new("_group_by_model", _group_by_model),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (mail_message_schedule.py:36),
    /// `@api.model_create_multi`: create the schedules and (re)arm the send
    /// cron on their scheduled dates.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // schedules = super().create(vals_list)
        let ret = cx.call_super(recs, args, kwargs).await?;
        let schedules = super::ret_records(ret, "super().create()")?;
        if !schedules.is_empty() {
            // self.env.ref('mail.ir_cron_send_scheduled_message')._trigger_list(
            //     set(schedules.mapped('scheduled_datetime')))
            let mut scheduled: Vec<chrono::NaiveDateTime> = Vec::new();
            for date in schedules.mapped("scheduled_datetime").await? {
                if let Some(date) = date.as_datetime() {
                    if !scheduled.contains(&date) {
                        scheduled.push(date);
                    }
                }
            }
            let dates = Value::from_vec(scheduled.into_iter().map(Value::Datetime));
            if let Some(cron) = recs.env().ref_("mail.ir_cron_send_scheduled_message", true).await? {
                cron.call("_trigger_list", &[dates], &Object::new()).await?;
            }
        }
        Ok(schedules.into())
    }
}

method! {
    /// `_send_notifications_cron(self)` (mail_message_schedule.py:45),
    /// `@api.model`: send the notifications of the due schedules (the body of
    /// the `mail.ir_cron_send_scheduled_message` cron).
    pub async fn _send_notifications_cron(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // messages_scheduled = self.env['mail.message.schedule'].search(
        //     [('scheduled_datetime', '<=', datetime.utcnow())])
        let now = chrono::Utc::now().naive_utc();
        let domain = v!([v!(["scheduled_datetime", "<=", Value::Datetime(now)])]);
        let messages_scheduled = recs.model("mail.message.schedule").search(&domain, 0, None, None).await?;
        if !messages_scheduled.is_empty() {
            // _logger.info('Send %s scheduled messages', len(messages_scheduled))
            log::info!(target: LOGGER_NAME, "Send {} scheduled messages", messages_scheduled.len());
            messages_scheduled.call("_send_notifications", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `force_send(self)` (mail_message_schedule.py:53): Launch notification
    /// process independently from the expected date.
    pub async fn force_send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // return self._send_notifications()
        recs.call("_send_notifications", &[], &Object::new()).await
    }
}

method! {
    /// `_send_notifications(self, default_notify_kwargs=None)`
    /// (mail_message_schedule.py:57): Send notification for scheduled messages.
    ///
    /// :param default_notify_kwargs: optional parameters to propagate to
    ///   ``notify_thread``. Those are default values overridden by content of
    ///   ``notification_parameters`` field.
    ///
    /// Deviation from the Python: `_group_by_model` keys the schedules by
    /// model name, and Python keys by the model name or `False` — the port
    /// keys the `False` case by the empty string.
    pub async fn _send_notifications(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_notify_kwargs: Value = p.get("default_notify_kwargs", Value::Null)?;
        p.done()?;
        // for model, schedules in self._group_by_model().items():
        for (model, schedules) in group_by_model_impl(recs).await? {
            if !model.is_empty() {
                // records = self.env[model].browse(
                //     id_ for id_ in schedules.mapped('mail_message_id.res_id') if id_)
                let res_ids: Vec<i64> = schedules
                    .mapped("mail_message_id.res_id")
                    .await?
                    .into_iter()
                    .filter(|res_id| res_id.is_truthy())
                    .filter_map(|res_id| res_id.as_i64())
                    .collect();
                let records = recs.env().try_model(&model)?.browse(res_ids);
                let existing = records.exists().await?;
                for (record, schedule) in records.iter().zip(schedules.iter()) {
                    // if record not in existing: continue
                    if !existing.contains(&record)? {
                        continue;
                    }
                    send_notifications_record(&record, &schedule, &default_notify_kwargs).await?;
                }
            } else {
                // records = [self.env['mail.thread']] * len(schedules)
                // existing = records (the same list: every record is "in" it)
                for schedule in schedules.iter() {
                    let record = recs.model("mail.thread");
                    send_notifications_record(&record, &schedule, &default_notify_kwargs).await?;
                }
            }
        }
        // self.unlink()
        recs.unlink().await?;
        Ok(Ret::Value(true.into()))
    }
}

/// The per-schedule body of `_send_notifications`
/// (mail_message_schedule.py:75-84): build the notify kwargs and call
/// `record._notify_thread(schedule.mail_message_id, **notify_kwargs)`.
async fn send_notifications_record(
    record: &Records,
    schedule: &Records,
    default_notify_kwargs: &Value,
) -> OdooResult<()> {
    // notify_kwargs = dict(default_notify_kwargs or {}, skip_existing=True)
    let mut notify_kwargs = default_notify_kwargs.as_object().cloned().unwrap_or_default();
    notify_kwargs.insert("skip_existing".to_string(), Value::Bool(true));
    // try:
    //     schedule_notify_kwargs = json.loads(schedule.notification_parameters)
    // except Exception:
    //     pass
    // else:
    //     schedule_notify_kwargs.pop('scheduled_date', None)
    //     notify_kwargs.update(schedule_notify_kwargs)
    let parameters = schedule.get("notification_parameters").await?;
    let parsed = serde_json::from_str::<serde_json::Value>(parameters.as_str().unwrap_or_default());
    if let Ok(schedule_notify_kwargs) = parsed {
        let schedule_notify_kwargs = Value::from_json(schedule_notify_kwargs);
        // else-branch of the Python try: a non-dict result crashes on
        // `.pop('scheduled_date', None)` (TypeError/AttributeError), and the
        // exception is *not* swallowed
        let Some(schedule_notify_kwargs) = schedule_notify_kwargs.as_object() else {
            return Err(OdooError::internal(
                "_send_notifications: notification_parameters did not decode to a dict",
            ));
        };
        let mut schedule_notify_kwargs = schedule_notify_kwargs.clone();
        schedule_notify_kwargs.shift_remove("scheduled_date");
        for (key, value) in schedule_notify_kwargs {
            notify_kwargs.insert(key, value);
        }
    }
    // record._notify_thread(schedule.mail_message_id, **notify_kwargs)
    let message = schedule.recs("mail_message_id").await?;
    record
        .call("_notify_thread", &[super::value_of_records(&message)], &notify_kwargs)
        .await?;
    Ok(())
}

method! {
    /// `_send_message_notifications(self, messages, default_notify_kwargs=None)`
    /// (mail_message_schedule.py:90), `@api.model`: Send scheduled notification
    /// for given messages.
    ///
    /// :param messages: scheduled sending related to those ``mail.message``
    ///   will be sent now;
    /// :param default_notify_kwargs: optional parameters to propagate to
    ///   ``notify_thread``. Those are default values overridden by content of
    ///   ``notification_parameters`` field.
    ///
    /// :returns: False if no schedule has been found, True otherwise
    pub async fn _send_message_notifications(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let messages_value: Value = p.get("messages", Value::Null)?;
        let default_notify_kwargs: Value = p.get("default_notify_kwargs", Value::Null)?;
        p.done()?;
        let messages = recs.model("mail.message").browse(super::ids_of_value(&messages_value));
        // messages_scheduled = self.search([('mail_message_id', 'in', messages.ids)])
        let domain = v!([v!(["mail_message_id", "in", super::ids_value_list(&messages)?])]);
        let messages_scheduled = recs.search(&domain, 0, None, None).await?;
        if messages_scheduled.is_empty() {
            return Ok(Ret::Value(false.into()));
        }
        // messages_scheduled._send_notifications(default_notify_kwargs=default_notify_kwargs)
        messages_scheduled
            .call(
                "_send_notifications",
                &[],
                &vals! {"default_notify_kwargs": default_notify_kwargs.clone()},
            )
            .await?;
        Ok(Ret::Value(true.into()))
    }
}

method! {
    /// `_update_message_scheduled_datetime(self, messages, new_datetime)`
    /// (mail_message_schedule.py:112), `@api.model`: Update scheduled datetime
    /// for scheduled sending related to messages.
    ///
    /// :param messages: scheduled sending related to those messages will be
    ///   updated. Missing one are skipped;
    /// :param new_datetime: new datetime for sending. New triggers are created
    ///   based on it;
    ///
    /// :returns: False if no schedule has been found, True otherwise
    pub async fn _update_message_scheduled_datetime(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let messages_value: Value = p.get("messages", Value::Null)?;
        let new_datetime: Value = p.get("new_datetime", Value::Null)?;
        p.done()?;
        let messages = recs.model("mail.message").browse(super::ids_of_value(&messages_value));
        // messages_scheduled = self.search([('mail_message_id', 'in', messages.ids)])
        let domain = v!([v!(["mail_message_id", "in", super::ids_value_list(&messages)?])]);
        let messages_scheduled = recs.search(&domain, 0, None, None).await?;
        if messages_scheduled.is_empty() {
            return Ok(Ret::Value(false.into()));
        }
        // messages_scheduled.scheduled_datetime = new_datetime
        messages_scheduled.set("scheduled_datetime", new_datetime.clone()).await?;
        // self.env.ref('mail.ir_cron_send_scheduled_message')._trigger(new_datetime)
        if let Some(cron) = recs.env().ref_("mail.ir_cron_send_scheduled_message", true).await? {
            cron.call("_trigger", &[new_datetime], &Object::new()).await?;
        }
        Ok(Ret::Value(true.into()))
    }
}

method! {
    /// `_group_by_model(self)` (mail_message_schedule.py:133): group the
    /// schedules by the model of their message (Python keys the model-less
    /// schedules by `False`; the port keys them by the empty string). The
    /// registered form returns `{model: [model, [ids]]}` (a `Value` cannot
    /// hold recordsets, contract §14).
    pub async fn _group_by_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let grouped = group_by_model_impl(recs).await?;
        let mut result = Object::new();
        for (model, schedules) in grouped {
            result.insert(model, super::value_of_records(&schedules));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The body of `_group_by_model` (mail_message_schedule.py:134): the schedules
/// per message model, in first-seen key order (Python's dict) — the `False`
/// key of Python is the empty string here.
async fn group_by_model_impl(recs: &Records) -> OdooResult<Vec<(String, Records)>> {
    let mut grouped: Vec<(String, Records)> = Vec::new();
    for schedule in recs.iter() {
        let message = schedule.recs("mail_message_id").await?;
        let model = message.get("model").await?;
        let res_id = message.get("res_id").await?;
        // model = schedule.mail_message_id.model if schedule.mail_message_id.model
        //     and schedule.mail_message_id.res_id else False
        let key = if model.is_truthy() && res_id.is_truthy() {
            model.to_string()
        } else {
            String::new()
        };
        if let Some((_model, group)) = grouped.iter_mut().find(|(group_model, _group)| *group_model == key) {
            // grouped[model] += schedule
            *group = group.concat_one(&schedule)?;
        } else {
            grouped.push((key, schedule));
        }
    }
    Ok(grouped)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailMessageSchedule;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _name, _description, _order, _rec_name
        assert_eq!(meta.name.as_deref(), Some("mail.message.schedule"));
        assert_eq!(meta.description.as_deref(), Some("Scheduled Message"));
        assert_eq!(meta.order.as_deref(), Some("scheduled_datetime DESC, id DESC"));
        assert_eq!(meta.rec_name.as_deref(), Some("mail_message_id"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["mail_message_id", "notification_parameters", "scheduled_datetime"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // mail_message_id: Many2one('mail.message', string='Message', ondelete='cascade',
        //     required=True)
        let mail_message_id = field("mail_message_id");
        assert_eq!(mail_message_id.comodel(), Some("mail.message"));
        assert_eq!(mail_message_id.string.as_deref(), Some("Message"));
        assert_eq!(mail_message_id.required, Some(true));
        // notification_parameters: Text('Notification Parameter')
        assert_eq!(field("notification_parameters").ty, odoo_orm::fields::FieldType::Text);
        assert_eq!(field("notification_parameters").string.as_deref(), Some("Notification Parameter"));
        // scheduled_datetime: Datetime('Scheduled Send Date', required=True, help=...)
        let scheduled_datetime = field("scheduled_datetime");
        assert_eq!(scheduled_datetime.ty, odoo_orm::fields::FieldType::Datetime);
        assert_eq!(scheduled_datetime.string.as_deref(), Some("Scheduled Send Date"));
        assert_eq!(scheduled_datetime.required, Some(true));
        assert_eq!(
            scheduled_datetime.help.as_deref(),
            Some("Datetime at which notification should be sent.")
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailMessageSchedule.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "create",
                "_send_notifications_cron",
                "force_send",
                "_send_notifications",
                "_send_message_notifications",
                "_update_message_scheduled_datetime",
                "_group_by_model",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        assert!(method("create").flags.create_multi, "create is @api.model_create_multi");
        assert!(method("create").flags.model);
        for name in ["_send_notifications_cron", "_send_message_notifications", "_update_message_scheduled_datetime"] {
            assert!(method(name).flags.model, "{name} is @api.model");
        }
    }
}
