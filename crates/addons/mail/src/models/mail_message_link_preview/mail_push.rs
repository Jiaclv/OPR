//! Port of `odoo/addons/mail/models/mail_push.py` (unit
//! mail-mdl-mail_message_link_preview): `MailPush` (`mail.push`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `_logger = logging.getLogger(__name__)` (mail_push.py:11).
pub const LOGGER_NAME: &str = "odoo.addons.mail.models.mail_push";

/// `class MailPush(models.Model)` (mail_push.py:14): `_name = 'mail.push'`.
pub struct MailPush;

impl ModelDef for MailPush {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _name, _description
        ModelMeta::new("mail.push").description("Push Notification")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // mail_push_device_id = fields.Many2one('mail.push.device', string='devices',
            //     required=True, ondelete="cascade")
            FieldDef::many2one("mail_push_device_id", "mail.push.device")
                .string("devices")
                .required(true)
                .ondelete("cascade"),
            // payload = fields.Text()
            FieldDef::text("payload"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_push_notification_to_endpoint", _push_notification_to_endpoint).model(),
        ]
    }
}

method! {
    /// `_push_notification_to_endpoint(self, batch_size=50)`
    /// (mail_push.py:22), `@api.model`: Send to web browser endpoint computed
    /// notification.
    ///
    /// The Python body opens a `requests.Session()` and calls
    /// `mail.tools.web_push.push_to_end_point` (catching
    /// `DeviceUnreachableError`); neither the `requests` library nor the
    /// `mail.tools.web_push` module have a Rust port in the unit
    /// dependencies, so the body stops at the point where the session is
    /// created (see the status file).
    pub async fn _push_notification_to_endpoint(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_size: i64 = p.get("batch_size", 50)?;
        p.done()?;
        // web_push_notifications_sudo = self.sudo().search_fetch(
        //     [], ['mail_push_device_id', 'payload'], limit=batch_size)
        let web_push_notifications_sudo = recs
            .sudo(true)
            .search_fetch(&v!([]), Some(&["mail_push_device_id", "payload"]), 0, Some(batch_size), None)
            .await?;
        if web_push_notifications_sudo.is_empty() {
            return Ok(Ret::None);
        }
        // ir_parameter_sudo = self.env['ir.config_parameter'].sudo()
        let ir_parameter_sudo = recs.model("ir.config_parameter").sudo(true);
        // vapid_private_key = ir_parameter_sudo.get_str('mail.web_push_vapid_private_key')
        let vapid_private_key = super::ret_value(
            ir_parameter_sudo
                .call("get_str", &[v!("mail.web_push_vapid_private_key")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        // vapid_public_key = ir_parameter_sudo.get_str('mail.web_push_vapid_public_key')
        let vapid_public_key = super::ret_value(
            ir_parameter_sudo
                .call("get_str", &[v!("mail.web_push_vapid_public_key")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        // if not vapid_private_key or not vapid_public_key: return
        if !vapid_private_key.is_truthy() || !vapid_public_key.is_truthy() {
            return Ok(Ret::None);
        }
        // session = Session()  # requests.Session
        // process send notif: devices = ...grouped('id'); push_to_end_point(...)
        //     catching DeviceUnreachableError / Exception
        // clean up notif: web_push_notifications_sudo.unlink()
        // clean up obsolete devices: ...browse(devices_to_unlink).unlink()
        // restart the cron if needed: self.env.ref('mail.ir_cron_web_push_notification')._trigger()
        todo!(
            "TODO(port): mail_push.py:34 uses requests.Session and \
             mail.tools.web_push.push_to_end_point (web push unit; no requests crate in the unit dependencies)"
        )
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailPush;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.push"));
        assert_eq!(meta.description.as_deref(), Some("Push Notification"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["mail_push_device_id", "payload"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // mail_push_device_id: Many2one('mail.push.device', string='devices', required=True,
        //     ondelete="cascade")
        let mail_push_device_id = field("mail_push_device_id");
        assert_eq!(mail_push_device_id.comodel(), Some("mail.push.device"));
        assert_eq!(mail_push_device_id.string.as_deref(), Some("devices"));
        assert_eq!(mail_push_device_id.required, Some(true));
        assert!(matches!(
            &mail_push_device_id.args,
            odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(policy), .. } if policy == "cascade"
        ));
        // payload: Text() — no explicit label
        assert_eq!(field("payload").ty, odoo_orm::fields::FieldType::Text);
        assert_eq!(field("payload").string, None);
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailPush.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_push_notification_to_endpoint"]);
        assert!(
            methods.iter().find(|m| m.name == "_push_notification_to_endpoint").unwrap().flags.model,
            "_push_notification_to_endpoint is @api.model"
        );
    }
}
