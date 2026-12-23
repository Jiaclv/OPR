//! Port of `odoo/addons/mail/models/discuss/discuss_channel_last_interest_update.py`
//! (unit mail-mdl-discuss_discuss_channel_last_interest_update): the
//! `DiscussChannelLastInterestUpdate` model
//! (`discuss.channel.last.interest.update`).

#[allow(unused_imports)] // the shared vocabulary of every unit file (see the porting guide)
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `class DiscussChannelLastInterestUpdate(models.Model)`
/// (discuss_channel_last_interest_update.py:6): append-only queue of pending
/// ``discuss.channel.last_interest_dt`` updates.
///
/// Posting a message records the channel's new "last interest" as a new row here. An INSERT
/// never serializes against parallel posters (unlike updating the hot channel row inside the
/// request transaction), so posts no longer crash with a Postgres serialization error on busy
/// or slow (e.g. AI flow) channels. The value is synced onto
/// ``discuss.channel.last_interest_dt`` after commit by ``_sync_last_interest_dt`` (and by the
/// ``ir_cron_discuss_channel_sync_last_interest_dt`` cron as a durable fallback), so reads and
/// sorting keep using the indexed channel column.
pub struct DiscussChannelLastInterestUpdate;

impl ModelDef for DiscussChannelLastInterestUpdate {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name`, `_description`, `_log_access = False`
        ModelMeta::new("discuss.channel.last.interest.update")
            .description("Pending Channel Last Interest Update")
            .log_access(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // channel_id = fields.Many2one("discuss.channel", required=True,
            //     ondelete="cascade", index=True)
            FieldDef::many2one("channel_id", "discuss.channel").required(true).ondelete("cascade").index(true),
            // last_interest_dt = fields.Datetime(required=True)
            FieldDef::datetime("last_interest_dt").required(true),
        ]
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, FieldType, IndexSpec};

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = DiscussChannelLastInterestUpdate;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("discuss.channel.last.interest.update"));
        assert_eq!(meta.description.as_deref(), Some("Pending Channel Last Interest Update"));
        // `_log_access = False`: no create_uid/create_date/write_uid/write_date columns
        assert!(!meta.log_access);
        assert!(meta.sql_constraints.is_empty());
        assert!(meta.indexes.is_empty());
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = DiscussChannelLastInterestUpdate.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["channel_id", "last_interest_dt"]);
        // channel_id: Many2one("discuss.channel", required=True, ondelete="cascade", index=True)
        let channel_id = &fields[0];
        assert_eq!(channel_id.comodel(), Some("discuss.channel"));
        assert_eq!(channel_id.required, Some(true));
        assert_eq!(channel_id.index, Some(IndexSpec::BTree));
        let FieldArgs::Many2one { ondelete, .. } = &channel_id.args else {
            panic!("channel_id is a many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        // last_interest_dt: Datetime(required=True)
        let last_interest_dt = &fields[1];
        assert_eq!(last_interest_dt.ty, FieldType::Datetime);
        assert_eq!(last_interest_dt.required, Some(true));
    }
}
