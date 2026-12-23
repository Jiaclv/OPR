//! Port of `odoo/addons/mail/models/mail_notification.py` (unit
//! mail-mdl-mail_message_link_preview): `MailNotification`
//! (`mail.notification`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::fields_selection::selection_description_selection;
use odoo_orm::fields_temporal::datetime_now;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_tools::constants::GC_UNLINK_LIMIT;
use odoo_tools::date_utils::{DateLike, RelativeDelta};

/// `class MailNotification(models.Model)` (mail_notification.py:12):
/// `_name = 'mail.notification'`.
pub struct MailNotification;

impl ModelDef for MailNotification {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _name, _table = 'mail_notification' (the automatic table name),
        // _rec_name, _log_access, _description
        ModelMeta::new("mail.notification")
            .rec_name("res_partner_id")
            .log_access(false)
            .description("Message Notification")
            // _notification_partner_required = models.Constraint(...)
            .sql_constraint(SqlConstraint::new(
                "_notification_partner_required",
                "CHECK(notification_type != 'inbox' OR res_partner_id IS NOT NULL)",
                "Customer is required for inbox notification",
            ))
            // _notification_partner_or_email_required = models.Constraint(...)
            .sql_constraint(SqlConstraint::new(
                "_notification_partner_or_email_required",
                "CHECK(notification_type != 'email' OR failure_type IS NOT NULL OR res_partner_id IS NOT NULL OR COALESCE(mail_email_address, '') != '')",
                "Customer or email is required for inbox / email notification",
            ))
            // _res_partner_id_is_read_notification_status_mail_message_id = models.Index(...)
            .index(odoo_orm::table_objects::TableObject::index(
                "_res_partner_id_is_read_notification_status_mail_message_id",
                "(res_partner_id, is_read, notification_status, mail_message_id)",
            ))
            // _author_id_notification_status_failure = models.Index(...)
            .index(odoo_orm::table_objects::TableObject::index(
                "_author_id_notification_status_failure",
                "(author_id, notification_status) WHERE notification_status IN ('bounce', 'exception')",
            ))
            // _unique_mail_message_id_res_partner_id_ = models.UniqueIndex(...)
            .index(odoo_orm::table_objects::TableObject::unique_index(
                "_unique_mail_message_id_res_partner_id_",
                "(mail_message_id, res_partner_id) WHERE res_partner_id IS NOT NULL",
                "",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // origin
            // author_id = fields.Many2one('res.partner', 'Author', ondelete='set null')
            FieldDef::many2one("author_id", "res.partner").string("Author").ondelete("set null"),
            // mail_message_id = fields.Many2one('mail.message', 'Message', index=True,
            //     ondelete='cascade', required=True)
            FieldDef::many2one("mail_message_id", "mail.message")
                .string("Message")
                .index(true)
                .ondelete("cascade")
                .required(true),
            // mail_mail_id = fields.Many2one('mail.mail', 'Mail', index=True,
            //     help='Optional mail_mail ID. Used mainly to optimize searches.')
            FieldDef::many2one("mail_mail_id", "mail.mail")
                .string("Mail")
                .index(true)
                .help("Optional mail_mail ID. Used mainly to optimize searches."),
            // recipient, can be empty when no matching partner exists (mass mail)
            // res_partner_id = fields.Many2one('res.partner', 'Recipient', index=True,
            //     ondelete='cascade')
            FieldDef::many2one("res_partner_id", "res.partner")
                .string("Recipient")
                .index(true)
                .ondelete("cascade"),
            // when the notification type is "email" (with or without a partner)
            // must be normalized except if notification is cancel/failure from invalid email
            // mail_email_address = fields.Char(help='Recipient email address',
            //     groups='base.group_user')
            FieldDef::char("mail_email_address").help("Recipient email address").groups("base.group_user"),
            // status
            // notification_type = fields.Selection([('inbox', 'Inbox'), ('email', 'Email')],
            //     string='Notification Type', default='inbox', index=True, required=True)
            FieldDef::selection(
                "notification_type",
                SelectionSpec::Static(vec![
                    ("inbox".to_string(), "Inbox".to_string()),
                    ("email".to_string(), "Email".to_string()),
                ]),
            )
            .string("Notification Type")
            .default(v!("inbox"))
            .index(true)
            .required(true),
            // notification_status = fields.Selection([...], string='Status', default='ready',
            //     index=True)
            FieldDef::selection(
                "notification_status",
                SelectionSpec::Static(vec![
                    ("ready".to_string(), "Ready to Send".to_string()),
                    ("process".to_string(), "Processing".to_string()),
                    ("pending".to_string(), "Sent".to_string()),
                    ("sent".to_string(), "Delivered".to_string()),
                    ("bounce".to_string(), "Bounced".to_string()),
                    ("exception".to_string(), "Exception".to_string()),
                    ("canceled".to_string(), "Cancelled".to_string()),
                ]),
            )
            .string("Status")
            .default(v!("ready"))
            .index(true),
            // is_read = fields.Boolean('Is Read', index=True)
            FieldDef::boolean("is_read").string("Is Read").index(true),
            // read_date = fields.Datetime('Read Date', copy=False)
            FieldDef::datetime("read_date").string("Read Date").copy(false),
            // failure_type = fields.Selection(selection=[...], string='Failure type')
            FieldDef::selection(
                "failure_type",
                SelectionSpec::Static(vec![
                    // generic
                    ("unknown".to_string(), "Unknown error".to_string()),
                    // mail
                    ("mail_bounce".to_string(), "Bounce".to_string()),
                    ("mail_spam".to_string(), "Detected As Spam".to_string()),
                    ("mail_email_invalid".to_string(), "Invalid email address".to_string()),
                    ("mail_email_missing".to_string(), "Missing email address".to_string()),
                    ("mail_from_invalid".to_string(), "Invalid from address".to_string()),
                    ("mail_from_missing".to_string(), "Missing from address".to_string()),
                    (
                        "mail_smtp".to_string(),
                        "Connection failed (outgoing mail server problem)".to_string(),
                    ),
                    // mass mode
                    ("mail_bl".to_string(), "Blacklisted Address".to_string()),
                    ("mail_optout".to_string(), "Opted Out".to_string()),
                    ("mail_dup".to_string(), "Duplicated Email".to_string()),
                ]),
            )
            .string("Failure type"),
            // failure_reason = fields.Text('Failure reason', copy=False)
            FieldDef::text("failure_reason").string("Failure reason").copy(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // CRUD
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            // @api.model
            Method::new("_gc_notifications", _gc_notifications).model(),
            // TOOLS
            Method::new("format_failure_reason", format_failure_reason),
            // DISCUSS
            Method::new("_filtered_for_web_client", _filtered_for_web_client),
            Method::new("_store_notification_fields", _store_notification_fields),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (mail_notification.py:77),
    /// `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list: Vec<Object> = Vec::<Value>::from_value(&vals_list)?
            .into_iter()
            .map(|vals| Object::from_value(&vals))
            .collect::<OdooResult<Vec<_>>>()?;
        // messages = self.env['mail.message'].browse(vals['mail_message_id'] for vals in vals_list)
        // messages.check_access('read')
        let message_ids: Vec<i64> = vals_list
            .iter()
            .filter_map(|vals| vals.get("mail_message_id").and_then(Value::as_i64))
            .collect();
        let messages = recs.model("mail.message").browse(message_ids);
        messages.check_access("read").await?;
        for vals in &mut vals_list {
            // if vals.get('is_read'): vals['read_date'] = fields.Datetime.now()
            if vals.get("is_read").is_some_and(Value::is_truthy) {
                vals.insert("read_date".to_string(), Value::Datetime(datetime_now()));
            }
        }
        // return super().create(vals_list)
        cx.call_super(recs, &[Value::from_vec(vals_list.into_iter().map(Value::Object).collect::<Vec<_>>())], kwargs).await
    }
}

method! {
    /// `write(self, vals)` (mail_notification.py:85).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let mut vals = Object::from_value(&vals)?;
        // if ('mail_message_id' in vals or 'res_partner_id' in vals) and not self.env.is_admin():
        //     raise AccessError(...)
        if (vals.contains_key("mail_message_id") || vals.contains_key("res_partner_id"))
            && !recs.env().is_admin().await?
        {
            return Err(OdooError::access(
                "Can not update the message or recipient of a notification.",
            ));
        }
        // if vals.get('is_read'): vals['read_date'] = fields.Datetime.now()
        if vals.get("is_read").is_some_and(Value::is_truthy) {
            vals.insert("read_date".to_string(), Value::Datetime(datetime_now()));
        }
        // return super().write(vals)
        cx.call_super(recs, &[Value::Object(vals)], kwargs).await
    }
}

method! {
    /// `_gc_notifications(self, max_age_days=180)` (mail_notification.py:93),
    /// `@api.model`.
    pub async fn _gc_notifications(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let max_age_days: i64 = p.get("max_age_days", 180)?;
        p.done()?;
        // domain = [('is_read', '=', True),
        //     ('read_date', '<', fields.Datetime.now() - relativedelta(days=max_age_days)),
        //     ('res_partner_id.partner_share', '=', False),
        //     ('notification_status', 'in', ('sent', 'canceled'))]
        let limit_date = datetime_now()
            .sub_relative(RelativeDelta::days(max_age_days))
            .ok_or_else(|| OdooError::internal("_gc_notifications: invalid limit date"))?;
        let domain = v!([
            v!(["is_read", "=", true]),
            v!(["read_date", "<", Value::Datetime(limit_date)]),
            v!(["res_partner_id.partner_share", "=", false]),
            v!(["notification_status", "in", v!(["sent", "canceled"])]),
        ]);
        // records = self.search(domain, limit=GC_UNLINK_LIMIT)
        let records = recs.search(&domain, 0, Some(GC_UNLINK_LIMIT), None).await?;
        let count = records.len() as i64;
        records.unlink().await?;
        // return len(records), len(records) == GC_UNLINK_LIMIT  # done, remaining
        Ok(Ret::Value(Value::Tuple(vec![
            Value::Int(count),
            Value::Bool(count == GC_UNLINK_LIMIT),
        ])))
    }
}

method! {
    /// `format_failure_reason(self)` (mail_notification.py:108): the label of
    /// the failure type, or the failure reason for unknown errors.
    pub async fn format_failure_reason(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let failure_type = recs.get("failure_type").await?;
        // if self.failure_type != 'unknown':
        if failure_type != v!("unknown") {
            // dict(self._fields['failure_type']._description_selection(self.env))
            //     .get(self.failure_type, _('No Error'))
            let field = recs.class().get_field("failure_type")?;
            let selection = selection_description_selection(field, recs).await?;
            let failure_type = failure_type.to_string();
            let label = selection
                .iter()
                .find(|(value, _label)| *value == failure_type)
                .map(|(_value, label)| label.clone())
                .unwrap_or_else(|| "No Error".to_string());
            Ok(Ret::Value(label.into()))
        } else {
            let failure_reason = recs.get("failure_reason").await?;
            if failure_reason.is_truthy() {
                // return _("Unknown error: %(error)s", error=self.failure_reason)
                let error = failure_reason.to_string();
                Ok(Ret::Value(format!("Unknown error: {error}").into()))
            } else {
                // return _("Unknown error")
                Ok(Ret::Value("Unknown error".into()))
            }
        }
    }
}

method! {
    /// `_filtered_for_web_client(self)` (mail_notification.py:121): Returns
    /// only the notifications to show on the web client.
    pub async fn _filtered_for_web_client(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let filtered = recs
            .filtered(|notif| {
                Box::pin(async move {
                    // if (notif.notification_status in {'bounce', 'exception', 'canceled'}
                    //     or notif.res_partner_id.partner_share
                    //     or (not notif.res_partner_id and notif.mail_email_address)):
                    //     return True
                    let notification_status = notif.get("notification_status").await?;
                    if notification_status == v!("bounce")
                        || notification_status == v!("exception")
                        || notification_status == v!("canceled")
                    {
                        return Ok(true);
                    }
                    let res_partner_id = notif.recs("res_partner_id").await?;
                    if !res_partner_id.is_empty()
                        && res_partner_id.get("partner_share").await?.is_truthy()
                    {
                        return Ok(true);
                    }
                    let mail_email_address = notif.get("mail_email_address").await?;
                    if res_partner_id.is_empty() && mail_email_address.is_truthy() {
                        return Ok(true);
                    }
                    // subtype = notif.mail_message_id.subtype_id
                    // return not subtype or subtype.track_recipients
                    let subtype = notif.recs("mail_message_id").await?.recs("subtype_id").await?;
                    if subtype.is_empty() {
                        return Ok(true);
                    }
                    Ok(subtype.get("track_recipients").await?.is_truthy())
                })
            })
            .await?;
        Ok(filtered.into())
    }
}

method! {
    /// `_store_notification_fields(self, res)` (mail_notification.py:133): the
    /// fields the discuss `Store` reads on a notification.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter will then carry the
    /// field list instead of a plain value.
    pub async fn _store_notification_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): mail_notification.py:133 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::IndexSpec;

    #[test]
    fn test_meta_and_constraints_match_the_python_definitions() {
        let def = MailNotification;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _name, _rec_name, _log_access, _description (_table is the automatic name)
        assert_eq!(meta.name.as_deref(), Some("mail.notification"));
        assert_eq!(meta.table.as_deref(), None);
        assert_eq!(meta.rec_name.as_deref(), Some("res_partner_id"));
        assert!(!meta.log_access);
        assert_eq!(meta.description.as_deref(), Some("Message Notification"));
        // the two CHECK constraints
        assert_eq!(meta.sql_constraints.len(), 2);
        assert_eq!(meta.sql_constraints[0].name, "_notification_partner_required");
        assert_eq!(
            meta.sql_constraints[0].definition,
            "CHECK(notification_type != 'inbox' OR res_partner_id IS NOT NULL)"
        );
        assert_eq!(meta.sql_constraints[0].message, "Customer is required for inbox notification");
        assert_eq!(meta.sql_constraints[1].name, "_notification_partner_or_email_required");
        assert_eq!(
            meta.sql_constraints[1].definition,
            "CHECK(notification_type != 'email' OR failure_type IS NOT NULL OR res_partner_id IS NOT NULL OR COALESCE(mail_email_address, '') != '')"
        );
        // the two plain indexes and the partial unique index
        assert_eq!(meta.indexes.len(), 3);
        assert_eq!(
            meta.indexes[0].name,
            "_res_partner_id_is_read_notification_status_mail_message_id"
        );
        assert_eq!(
            meta.indexes[0].get_definition(),
            "INDEX (res_partner_id, is_read, notification_status, mail_message_id)"
        );
        assert_eq!(meta.indexes[1].name, "_author_id_notification_status_failure");
        assert_eq!(
            meta.indexes[1].get_definition(),
            "INDEX (author_id, notification_status) WHERE notification_status IN ('bounce', 'exception')"
        );
        assert_eq!(meta.indexes[2].name, "_unique_mail_message_id_res_partner_id_");
        assert_eq!(
            meta.indexes[2].get_definition(),
            "UNIQUE INDEX (mail_message_id, res_partner_id) WHERE res_partner_id IS NOT NULL"
        );
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailNotification.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "author_id", "mail_message_id", "mail_mail_id", "res_partner_id",
                "mail_email_address", "notification_type", "notification_status", "is_read",
                "read_date", "failure_type", "failure_reason",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // notification_type: default='inbox', index, required
        let notification_type = field("notification_type");
        assert_eq!(notification_type.default.as_ref().and_then(|d| d.as_name()), None);
        assert!(
            matches!(&notification_type.default, Some(odoo_orm::fields::MethodSpec::Static(value)) if value.py_eq(&v!("inbox")))
        );
        assert_eq!(notification_type.index, Some(IndexSpec::BTree));
        assert_eq!(notification_type.required, Some(true));
        // notification_status: default='ready', index
        let notification_status = field("notification_status");
        assert!(
            matches!(&notification_status.default, Some(odoo_orm::fields::MethodSpec::Static(value)) if value.py_eq(&v!("ready")))
        );
        assert_eq!(notification_status.index, Some(IndexSpec::BTree));
        // mail_email_address: groups='base.group_user'
        let mail_email_address = field("mail_email_address");
        assert_eq!(
            mail_email_address.groups.as_ref().map(|g| match g {
                odoo_orm::fields::GroupsSpec::XmlIds(xmlids) => xmlids.to_string(),
                _ => String::new(),
            }),
            Some("base.group_user".to_string())
        );
        // read_date / failure_reason: copy=False
        assert_eq!(field("read_date").copy, Some(false));
        assert_eq!(field("failure_reason").copy, Some(false));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailNotification.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "create",
                "write",
                "_gc_notifications",
                "format_failure_reason",
                "_filtered_for_web_client",
                "_store_notification_fields",
            ]
        );
        assert!(methods.iter().find(|m| m.name == "create").unwrap().flags.create_multi);
        assert!(methods.iter().find(|m| m.name == "_gc_notifications").unwrap().flags.model);
    }
}
