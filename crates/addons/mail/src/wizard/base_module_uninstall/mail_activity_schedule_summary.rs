//! Port of `odoo/addons/mail/wizard/mail_activity_schedule_summary.py` (unit
//! mail-wiz-base_module_uninstall): `MailActivityScheduleSummary`
//! (`mail.activity.schedule.line`), one line of the schedule preview of the
//! `mail.activity.schedule` wizard.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `class MailActivityScheduleSummary(models.TransientModel)`
/// (mail_activity_schedule_summary.py:6): `_name =
/// 'mail.activity.schedule.line'`, `_order = 'line_date_deadline asc, id asc'`,
/// `_rec_name = 'activity_schedule_id'`.
pub struct MailActivityScheduleSummary;

impl ModelDef for MailActivityScheduleSummary {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.activity.schedule.line")
            .description("Mail Activity Schedule Line")
            .order("line_date_deadline asc, id asc")
            .rec_name("activity_schedule_id")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // activity_schedule_id = fields.Many2one('mail.activity.schedule',
            //     string="Activity Schedule", required=True, ondelete='cascade')
            FieldDef::many2one("activity_schedule_id", "mail.activity.schedule")
                .string("Activity Schedule")
                .required(true)
                .ondelete("cascade"),
            // line_description = fields.Char("Line Description")
            FieldDef::char("line_description").string("Line Description"),
            // line_date_deadline = fields.Date("Date Deadline")
            FieldDef::date("line_date_deadline").string("Date Deadline"),
            // responsible_user_id = fields.Many2one('res.users', string="Responsible User")
            FieldDef::many2one("responsible_user_id", "res.users").string("Responsible User"),
            // role_id = fields.Many2one('res.role', string="Role")
            FieldDef::many2one("role_id", "res.role").string("Role"),
        ]
    }
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailActivityScheduleSummary)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailActivityScheduleSummary;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.activity.schedule.line"));
        assert_eq!(meta.description.as_deref(), Some("Mail Activity Schedule Line"));
        assert_eq!(meta.order.as_deref(), Some("line_date_deadline asc, id asc"));
        assert_eq!(meta.rec_name.as_deref(), Some("activity_schedule_id"));
        assert!(meta.transient);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailActivityScheduleSummary.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "activity_schedule_id",
                "line_description",
                "line_date_deadline",
                "responsible_user_id",
                "role_id",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        let activity_schedule_id = field("activity_schedule_id");
        assert_eq!(activity_schedule_id.comodel(), Some("mail.activity.schedule"));
        assert_eq!(activity_schedule_id.required, Some(true));
        let odoo_orm::fields::FieldArgs::Many2one { ondelete, .. } = &activity_schedule_id.args else {
            panic!("activity_schedule_id is a Many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        assert_eq!(field("line_date_deadline").ty, odoo_orm::fields::FieldType::Date);
        assert_eq!(field("responsible_user_id").comodel(), Some("res.users"));
        assert_eq!(field("role_id").comodel(), Some("res.role"));
    }
}
