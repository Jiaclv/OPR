//! Port of `odoo/addons/mail/models/ir_cron.py` (unit mail-mdl-fetchmail):
//! the `ir.cron` abstract model, redefined to inherit `mail.thread` and
//! `mail.activity.mixin`, with the tracked fields and the admin notification.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;

/// `class IrCron(models.AbstractModel)` (ir_cron.py:6):
/// `_name = 'ir.cron'`, `_inherit = ['ir.cron', 'mail.thread',
/// 'mail.activity.mixin']`.
pub struct IrCron;

impl ModelDef for IrCron {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec![
                "ir.cron".to_string(),
                "mail.thread".to_string(),
                "mail.activity.mixin".to_string(),
            ],
            ..ModelMeta::new("ir.cron").abstract_()
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // `fields.Many2one(tracking=True)`: the port resets the
            // type-specific slots so the merge keeps the inherited comodel
            super::tracked(FieldDef::many2one("user_id", "res.users")),
            super::tracked(FieldDef::integer("interval_number")),
            // `fields.Selection(tracking=True)`
            super::tracked(FieldDef::selection("interval_type", SelectionSpec::Static(Vec::new()))),
            super::tracked(FieldDef::integer("priority")),
            super::tracked(FieldDef::boolean("active")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_notify_admin", _notify_admin)]
    }
}

odoo_orm::method! {
    /// `_notify_admin(self, message)` (ir_cron.py:16): send a notification to
    /// the admin users — the adminDiscuss channel, then the base
    /// implementation.
    pub(super) async fn _notify_admin(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: String = p.get("message", String::new())?;
        p.done()?;
        let channel_admin = recs.env().ref_("mail.channel_admin", false).await?;
        if let Some(channel_admin) = channel_admin.filter(|channel| !channel.is_empty()) {
            channel_admin
                .with_user(odoo::init::SUPERUSER_ID)
                .call("message_post", &[], &vals! {"body": message})
                .await?;
        }
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields() {
        let meta = IrCron.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.cron"));
        assert_eq!(
            meta.inherit,
            vec![
                "ir.cron".to_string(),
                "mail.thread".to_string(),
                "mail.activity.mixin".to_string(),
            ]
        );
        assert!(meta.abstract_);
        let fields = IrCron.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["user_id", "interval_number", "interval_type", "priority", "active"]);
        for field in &fields {
            assert!(field.has_tracking(), "field {} is tracking=True", field.name);
        }
        let user_id = &fields[0];
        assert!(user_id.comodel().is_none(), "the redeclaration passes no comodel slot");
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = IrCron.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_notify_admin"]);
    }
}
