//! Port of `odoo/addons/mail/models/mail_message_reaction.py` (unit
//! mail-mdl-mail_message_link_preview): `MailMessageReaction`
//! (`mail.message.reaction`), the emoji reactions of the messages. The Python
//! file declares the model and its fields only — no method, and nothing from
//! the `odoo` prelude is used (no `odoo::prelude::*` import, like
//! `mail_message_3.rs`).

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::table_objects::TableObject;

/// `class MailMessageReaction(models.Model)` (mail_message_reaction.py:6):
/// `_name = 'mail.message.reaction'`.
pub struct MailMessageReaction;

impl ModelDef for MailMessageReaction {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _name, _description, _order, _log_access
        ModelMeta::new("mail.message.reaction")
            .description("Message Reaction")
            .order("id desc")
            .log_access(false)
            .index(TableObject::unique_index(
                // `_partner_unique = models.UniqueIndex("(message_id, content,
                // partner_id) WHERE partner_id IS NOT NULL")`
                "_partner_unique",
                "(message_id, content, partner_id) WHERE partner_id IS NOT NULL",
                "",
            ))
            .index(TableObject::unique_index(
                // `_guest_unique = models.UniqueIndex("(message_id, content,
                // guest_id) WHERE guest_id IS NOT NULL")`
                "_guest_unique",
                "(message_id, content, guest_id) WHERE guest_id IS NOT NULL",
                "",
            ))
            .sql_constraint(SqlConstraint::new(
                // `_partner_or_guest_exists = models.Constraint(...)`
                "_partner_or_guest_exists",
                "CHECK((partner_id IS NOT NULL AND guest_id IS NULL) OR (partner_id IS NULL AND guest_id IS NOT NULL))",
                "A message reaction must be from a partner or from a guest.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // message_id = fields.Many2one(string="Message", comodel_name='mail.message',
            //     ondelete='cascade', required=True, readonly=True, index=True)
            FieldDef::many2one("message_id", "mail.message")
                .string("Message")
                .ondelete("cascade")
                .required(true)
                .readonly(true)
                .index(true),
            // content = fields.Char(string="Content", required=True, readonly=True)
            FieldDef::char("content").string("Content").required(true).readonly(true),
            // partner_id = fields.Many2one(string="Reacting Partner", comodel_name='res.partner',
            //     ondelete='cascade', readonly=True)
            FieldDef::many2one("partner_id", "res.partner")
                .string("Reacting Partner")
                .ondelete("cascade")
                .readonly(true),
            // guest_id = fields.Many2one(string="Reacting Guest", comodel_name='mail.guest',
            //     ondelete='cascade', readonly=True)
            FieldDef::many2one("guest_id", "mail.guest")
                .string("Reacting Guest")
                .ondelete("cascade")
                .readonly(true),
        ]
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, IndexSpec};

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailMessageReaction;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _name, _description, _order, _log_access
        assert_eq!(meta.name.as_deref(), Some("mail.message.reaction"));
        assert_eq!(meta.description.as_deref(), Some("Message Reaction"));
        assert_eq!(meta.order.as_deref(), Some("id desc"));
        assert!(!meta.log_access);
        // the two partial unique indexes and the CHECK constraint
        assert_eq!(meta.indexes.len(), 2);
        assert_eq!(meta.indexes[0].name, "_partner_unique");
        assert_eq!(
            meta.indexes[0].get_definition(),
            "UNIQUE INDEX (message_id, content, partner_id) WHERE partner_id IS NOT NULL"
        );
        assert_eq!(meta.indexes[1].name, "_guest_unique");
        assert_eq!(
            meta.indexes[1].get_definition(),
            "UNIQUE INDEX (message_id, content, guest_id) WHERE guest_id IS NOT NULL"
        );
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_partner_or_guest_exists");
        assert_eq!(
            meta.sql_constraints[0].definition,
            "CHECK((partner_id IS NOT NULL AND guest_id IS NULL) OR (partner_id IS NULL AND guest_id IS NOT NULL))"
        );
        assert_eq!(
            meta.sql_constraints[0].message,
            "A message reaction must be from a partner or from a guest."
        );

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["message_id", "content", "partner_id", "guest_id"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // message_id
        let message_id = field("message_id");
        assert_eq!(message_id.comodel(), Some("mail.message"));
        assert_eq!(message_id.string.as_deref(), Some("Message"));
        assert_eq!(message_id.required, Some(true));
        assert_eq!(message_id.readonly, Some(true));
        assert_eq!(message_id.index, Some(IndexSpec::BTree));
        let FieldArgs::Many2one { ondelete, .. } = &message_id.args else {
            panic!("message_id is a Many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        // content
        let content = field("content");
        assert_eq!(content.string.as_deref(), Some("Content"));
        assert_eq!(content.required, Some(true));
        assert_eq!(content.readonly, Some(true));
        // partner_id
        assert_eq!(field("partner_id").comodel(), Some("res.partner"));
        assert_eq!(field("partner_id").string.as_deref(), Some("Reacting Partner"));
        assert_eq!(field("partner_id").readonly, Some(true));
        // guest_id
        assert_eq!(field("guest_id").comodel(), Some("mail.guest"));
        assert_eq!(field("guest_id").string.as_deref(), Some("Reacting Guest"));
    }
}
