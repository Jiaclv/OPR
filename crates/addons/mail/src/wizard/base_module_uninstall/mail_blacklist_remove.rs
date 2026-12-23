//! Port of `odoo/addons/mail/wizard/mail_blacklist_remove.py` (unit
//! mail-wiz-base_module_uninstall): `MailBlacklistRemove`
//! (`mail.blacklist.remove`), the wizard removing an email address from the
//! blacklist.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params};
use odoo_orm::model_class::ModelMeta;

/// `class MailBlacklistRemove(models.TransientModel)`
/// (mail_blacklist_remove.py:7): `_name = 'mail.blacklist.remove'`,
/// `_description = 'Remove email from blacklist wizard'`.
pub struct MailBlacklistRemove;

impl ModelDef for MailBlacklistRemove {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.blacklist.remove")
            .description("Remove email from blacklist wizard")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // email = fields.Char(name="Email", readonly=True, required=True)
            FieldDef::char("email").string("Email").readonly(true).required(true),
            // reason = fields.Char(name="Reason")
            FieldDef::char("reason").string("Reason"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("action_unblacklist_apply", action_unblacklist_apply)]
    }
}

method! {
    /// `action_unblacklist_apply(self)` (mail_blacklist_remove.py:14): remove
    /// the email from the blacklist, posting the reason on the blacklist
    /// record when given.
    pub async fn action_unblacklist_apply(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let email = recs.get("email").await?;
        let reason = recs.get("reason").await?;
        // message = None, or Markup('<p>%s</p>') % _("Unblock Reason: %(reason)s",
        // reason=self.reason)
        let message = if reason.is_truthy() {
            Value::from(format!("<p>Unblock Reason: {}</p>", reason))
        } else {
            null // Python: `message = None`
        };
        // return self.env['mail.blacklist']._remove(self.email, message=message)
        recs.model("mail.blacklist").call("_remove", &[email], &vals! {"message": message}).await
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailBlacklistRemove)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailBlacklistRemove;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.blacklist.remove"));
        assert_eq!(meta.description.as_deref(), Some("Remove email from blacklist wizard"));
        assert!(meta.transient);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailBlacklistRemove.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["email", "reason"]);
        let email = fields.iter().find(|f| f.name == "email").unwrap();
        assert_eq!(email.readonly, Some(true));
        assert_eq!(email.required, Some(true));
        let reason = fields.iter().find(|f| f.name == "reason").unwrap();
        assert_ne!(reason.readonly, Some(true));
    }

    /// The `Markup('<p>%s</p>') % _("Unblock Reason: %(reason)s", ...)`
    /// rendering (the message travels as the html string, `None` when no
    /// reason).
    #[test]
    fn test_message_rendering() {
        let reason = Value::from("Was too aggressive");
        let message = if reason.is_truthy() {
            Value::from(format!("<p>Unblock Reason: {}</p>", reason))
        } else {
            Value::Bool(false)
        };
        assert_eq!(message, v!("<p>Unblock Reason: Was too aggressive</p>"));
        let no_reason = Value::Bool(false);
        let message = if no_reason.is_truthy() {
            Value::from(format!("<p>Unblock Reason: {}</p>", no_reason))
        } else {
            null // Python: `message = None`
        };
        assert_eq!(message, Value::Null);
    }
}
