//! Port of `odoo/addons/mail/wizard/mail_template_reset.py` (unit
//! mail-wiz-mail_followers_edit): `MailTemplateReset`
//! (`mail.template.reset`), the wizard restoring email templates to their
//! original settings (the action the `mail.template` list view proposes).

use odoo::prelude::*;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class MailTemplateReset(models.TransientModel)`
/// (mail_template_reset.py:7). `_name = 'mail.template.reset'`.
pub struct MailTemplateReset;

impl ModelDef for MailTemplateReset {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.template.reset")            // _name
            .description("Mail Template Reset")           // _description
            .transient()                                  // models.TransientModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // template_ids = fields.Many2many('mail.template') — no label, the
            // port derives it from the field name like Python does
            FieldDef::many2many("template_ids", "mail.template", "", "", ""),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("reset_template", reset_template)]
    }
}

method! {
    /// `reset_template(self)` (mail_template_reset.py:13): restore the
    /// selected templates (`template.reset.mixin.reset_template`), and
    /// return the display notification closing (or reloading) the wizard.
    pub(crate) async fn reset_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if not self.template_ids: return False
        let template_ids = recs.recs("template_ids").await?;
        if template_ids.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // self.template_ids.reset_template()
        template_ids.call("reset_template", &[], &Object::new()).await?;
        // if self.env.context.get('params', {}).get('view_type') == 'list':
        let view_type = recs
            .env()
            .context()
            .get("params")
            .and_then(|params| params.get("view_type"))
            .and_then(Value::as_str);
        let next_action = if view_type == Some("list") {
            vals! {"type": "ir.actions.client", "tag": "reload"}
        } else {
            vals! {"type": "ir.actions.act_window_close"}
        };
        Ok(Ret::Value(vals! {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": vals! {
                "type": "success",
                "message": "The email template(s) have been restored to their original settings.",
                "next": next_action,
            },
        }
        .into()))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailTemplateReset;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.template.reset"));
        assert_eq!(meta.description.as_deref(), Some("Mail Template Reset"));
        assert!(meta.transient);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailTemplateReset.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["template_ids"]);
        // template_ids = fields.Many2many('mail.template')
        let template_ids = &fields[0];
        assert_eq!(template_ids.ty, FieldType::Many2many);
        assert_eq!(template_ids.comodel(), Some("mail.template"));
        // no explicit label: the string stays None (derived from the name at
        // setup, like Python's `capitalize(name)`)
        assert_eq!(template_ids.string, None);
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailTemplateReset.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["reset_template"]);
    }
}
