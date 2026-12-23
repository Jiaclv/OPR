//! Port of `odoo/addons/mail/models/discuss/discuss_voice_metadata.py`
//! (unit mail-mdl-discuss_discuss_channel_last_interest_update): the
//! `DiscussVoiceMetadata` model (`discuss.voice.metadata`).

#[allow(unused_imports)] // the shared vocabulary of every unit file (see the porting guide)
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `class DiscussVoiceMetadata(models.Model)` (discuss_voice_metadata.py:6).
pub struct DiscussVoiceMetadata;

impl ModelDef for DiscussVoiceMetadata {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("discuss.voice.metadata") // _name
            .description("Metadata for voice attachments") // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // attachment_id = fields.Many2one("ir.attachment", ondelete="cascade",
            //     bypass_search_access=True, copy=False, index=True)
            FieldDef::many2one("attachment_id", "ir.attachment")
                .ondelete("cascade")
                .bypass_search_access(true)
                .copy(false)
                .index(true),
        ]
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldArgs;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = DiscussVoiceMetadata;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("discuss.voice.metadata"));
        assert_eq!(meta.description.as_deref(), Some("Metadata for voice attachments"));
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = DiscussVoiceMetadata.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["attachment_id"]);
        // attachment_id: Many2one("ir.attachment", ondelete="cascade",
        //     bypass_search_access=True, copy=False, index=True)
        let attachment_id = &fields[0];
        assert_eq!(attachment_id.comodel(), Some("ir.attachment"));
        assert_eq!(attachment_id.copy, Some(false));
        assert!(attachment_id.index.is_some());
        let FieldArgs::Many2one { ondelete, bypass_search_access, .. } = &attachment_id.args else {
            panic!("attachment_id is a many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        assert_eq!(*bypass_search_access, Some(true));
    }
}
