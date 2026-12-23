//! Port of `odoo/addons/mail/models/discuss/discuss_call_history.py` (unit
//! mail-mdl-res_role): the `DiscussCallHistory` model
//! (`discuss.call.history`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::lang;
use odoo_orm::method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObject;

use super::ret_value;

/// `class DiscussCallHistory(models.Model)` (discuss_call_history.py:9).
pub struct DiscussCallHistory;

impl ModelDef for DiscussCallHistory {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("discuss.call.history") // _name
            .order("start_dt DESC, id DESC")   // _order
            .rec_names_search(&["channel_id"]) // _rec_names_search
            .description("Keep the call history") // _description
            .explanation(
                // _explanation
                "Stores the history of internal discuss calls (audio/video), \
                 tracking the start time, end time, duration, and the associated channel.",
            )
            .sql_constraint(SqlConstraint::new(
                // `_channel_id_not_null_constraint = models.Constraint(...)`: the
                // SQL object name is the attribute name minus its leading
                // underscore (`TableObject.__set_name__`)
                "channel_id_not_null_constraint",
                "CHECK (channel_id IS NOT NULL)",
                "Call history must have a channel",
            ))
            .sql_constraint(SqlConstraint::new(
                // `_start_dt_is_not_null_constraint = models.Constraint(...)`
                "start_dt_is_not_null_constraint",
                "CHECK (start_dt IS NOT NULL)",
                "Call history must have a start date",
            ))
            .sql_constraint(SqlConstraint::new(
                // `_message_id_unique_constraint = models.Constraint(...)`
                "message_id_unique_constraint",
                "UNIQUE (start_call_message_id)",
                "Messages can only be linked to one call history",
            ))
            .index(TableObject::index(
                // `_channel_id_end_dt_idx = models.Index("(channel_id, end_dt) WHERE end_dt IS NULL")`
                "channel_id_end_dt_idx",
                "(channel_id, end_dt) WHERE end_dt IS NULL",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("channel_id", "discuss.channel").index(true).required(true).ondelete("cascade"),
            FieldDef::one2many("artifact_ids", "mail.call.artifact", "discuss_call_history_id").string("Artifacts"),
            FieldDef::float("duration_hour").compute("_compute_duration_hour"),
            FieldDef::boolean("has_recording").compute("_compute_recording_media"),
            FieldDef::boolean("has_audio").compute("_compute_recording_media"),
            FieldDef::boolean("has_video").compute("_compute_recording_media"),
            FieldDef::datetime("start_dt").index(true).required(true),
            FieldDef::datetime("end_dt"),
            FieldDef::many2one("start_call_message_id", "mail.message").index(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_cleanup_artifacts_attachments", _unlink_cleanup_artifacts_attachments).ondelete(false),
            // @api.depends("channel_id.display_name", "start_dt") @api.depends_context("lang", "tz", "uid")
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["channel_id.display_name", "start_dt"])
                .depends_context(&["lang", "tz", "uid"]),
            // @api.depends("start_dt", "end_dt")
            Method::new("_compute_duration_hour", _compute_duration_hour).depends(&["start_dt", "end_dt"]),
            // media_id.mimetype also affects these fields, but media_id is not searchable.
            // Recording flows preserve MIME after creation. If that changes, update the
            // dependency tracking or explicitly invalidate these fields.
            // @api.depends("artifact_ids.media_id", "artifact_ids.recording_upload_pending")
            Method::new("_compute_recording_media", _compute_recording_media)
                .depends(&["artifact_ids.media_id", "artifact_ids.recording_upload_pending"]),
            Method::new("_broadcast_recording_availability", _broadcast_recording_availability),
        ]
    }
}

method! {
    /// `_unlink_cleanup_artifacts_attachments(self)` (discuss_call_history.py:38),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_cleanup_artifacts_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.artifact_ids.unlink()`
        let artifacts = recs.recs("artifact_ids").await?;
        if !artifacts.is_empty() {
            artifacts.call("unlink", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (discuss_call_history.py:43),
    /// `@api.depends("channel_id.display_name", "start_dt")`
    /// `@api.depends_context("lang", "tz", "uid")`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for call_history in recs.iter() {
            // Python: `started_at = format_datetime(self.env, call_history.start_dt,
            //     tz=self.env.context.get("tz"))`
            let start_dt = call_history.get("start_dt").await?;
            let tz = recs.env().context().opt_str("tz")?;
            let started_at = lang::format_datetime(&call_history, &start_dt, tz, "medium", None).await?;
            // Python: `call_history.display_name = f"{call_history.channel_id.display_name} - {started_at}"`
            let channel_display_name = call_history.recs("channel_id").await?.get("display_name").await?;
            call_history
                .set("display_name", v!(format!("{channel_display_name} - {started_at}")))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_duration_hour(self)` (discuss_call_history.py:55),
    /// `@api.depends("start_dt", "end_dt")`.
    pub async fn _compute_duration_hour(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            // Python: `end_dt = record.end_dt or fields.Datetime.now()`
            let end_dt = record.get("end_dt").await?;
            let end_dt = if end_dt.is_truthy() {
                end_dt.as_datetime().ok_or_else(|| OdooError::internal("end_dt is not a datetime"))?
            } else {
                odoo_orm::fields_temporal::datetime_now()
            };
            // Python: `record.duration_hour = (end_dt - record.start_dt).total_seconds() / 3600`
            let start_dt = record
                .get("start_dt")
                .await?
                .as_datetime()
                .ok_or_else(|| OdooError::internal("start_dt is not a datetime"))?;
            let duration_seconds = (end_dt - start_dt).num_microseconds().unwrap_or(0) as f64 / 1_000_000.0;
            record.set("duration_hour", Value::from(duration_seconds / 3600.0)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_recording_media(self)` (discuss_call_history.py:64),
    /// `@api.depends("artifact_ids.media_id", "artifact_ids.recording_upload_pending")`.
    pub async fn _compute_recording_media(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for call_history in recs.iter() {
            // Python: `mimetypes = call_history.artifact_ids.filtered(
            //     lambda artifact: artifact._is_recording_media()).media_id.mapped("mimetype")`
            let recording_artifacts = call_history
                .recs("artifact_ids")
                .await?
                .filtered(|artifact| {
                    Box::pin(async move {
                        let is_media = artifact.call("_is_recording_media", &[], &Object::new()).await?;
                        Ok(ret_value(is_media, "mail.call.artifact._is_recording_media")?.is_truthy())
                    })
                })
                .await?
                .mapped_recs("media_id")
                .await?;
            let mimetypes = recording_artifacts.mapped("mimetype").await?;
            // Python: `call_history.has_audio = any(mimetype.startswith("audio/") for mimetype in mimetypes)`
            let has_audio = mimetypes.iter().any(|mimetype| {
                mimetype.as_str().is_some_and(|mimetype| mimetype.starts_with("audio/"))
            });
            // Python: `call_history.has_video = any(mimetype.startswith("video/") for mimetype in mimetypes)`
            let has_video = mimetypes.iter().any(|mimetype| {
                mimetype.as_str().is_some_and(|mimetype| mimetype.starts_with("video/"))
            });
            // Python: `call_history.has_recording = call_history.has_audio or call_history.has_video`
            let has_recording = has_audio || has_video;
            call_history.set("has_audio", Value::from(has_audio)).await?;
            call_history.set("has_video", Value::from(has_video)).await?;
            call_history.set("has_recording", Value::from(has_recording)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_broadcast_recording_availability(self)` (discuss_call_history.py:77).
    pub async fn _broadcast_recording_availability(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `for call_history in self: Store(call_history.channel_id).add(call_history,
        //     lambda res: (res.one("channel_id", []), res.attr("has_audio"),
        //     res.attr("has_recording"), res.attr("has_video")))`
        // TODO(port): discuss_call_history.py:79 uses mail.tools.discuss.Store (mail tools unit)
        todo!("TODO(port): discuss_call_history.py:79 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, IndexSpec};
    use odoo_orm::table_objects::TableObjectKind;
    use std::sync::Arc;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = DiscussCallHistory;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("discuss.call.history"));
        assert_eq!(meta.order.as_deref(), Some("start_dt DESC, id DESC"));
        assert_eq!(meta.rec_names_search.as_deref(), Some(&["channel_id".to_string()][..]));
        assert_eq!(meta.description.as_deref(), Some("Keep the call history"));
        assert!(meta
            .explanation
            .as_deref()
            .unwrap()
            .starts_with("Stores the history of internal discuss calls (audio/video)"));
        // the three `models.Constraint` and the `models.Index`
        let names: Vec<&str> = meta.sql_constraints.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["channel_id_not_null_constraint", "start_dt_is_not_null_constraint", "message_id_unique_constraint"]
        );
        assert_eq!(meta.sql_constraints[0].definition, "CHECK (channel_id IS NOT NULL)");
        assert_eq!(meta.sql_constraints[0].message, "Call history must have a channel");
        assert_eq!(meta.sql_constraints[2].definition, "UNIQUE (start_call_message_id)");
        assert_eq!(meta.indexes.len(), 1);
        assert_eq!(meta.indexes[0].name, "channel_id_end_dt_idx");
        let TableObjectKind::Index { unique, definition } = &meta.indexes[0].kind else {
            panic!("channel_id_end_dt_idx is an index");
        };
        assert!(!unique);
        assert_eq!(definition, "(channel_id, end_dt) WHERE end_dt IS NULL");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = DiscussCallHistory.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "channel_id",
                "artifact_ids",
                "duration_hour",
                "has_recording",
                "has_audio",
                "has_video",
                "start_dt",
                "end_dt",
                "start_call_message_id",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // channel_id: Many2one('discuss.channel', index=True, required=True, ondelete='cascade')
        let channel_id = field("channel_id");
        assert_eq!(channel_id.comodel(), Some("discuss.channel"));
        assert_eq!(channel_id.index, Some(IndexSpec::BTree));
        assert_eq!(channel_id.required, Some(true));
        let FieldArgs::Many2one { ondelete, .. } = &channel_id.args else {
            panic!("channel_id is a many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        // artifact_ids: One2many('mail.call.artifact', 'discuss_call_history_id', string='Artifacts')
        let artifact_ids = field("artifact_ids");
        assert_eq!(artifact_ids.comodel(), Some("mail.call.artifact"));
        let FieldArgs::One2many { inverse_name, .. } = &artifact_ids.args else {
            panic!("artifact_ids is a one2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("discuss_call_history_id"));
        assert_eq!(artifact_ids.string.as_deref(), Some("Artifacts"));
        // duration_hour: Float(compute='_compute_duration_hour')
        let duration_hour = field("duration_hour");
        assert_eq!(duration_hour.ty, FieldType::Float);
        assert_eq!(duration_hour.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_duration_hour"));
        // the three booleans share `_compute_recording_media`
        for name in ["has_recording", "has_audio", "has_video"] {
            let field = field(name);
            assert_eq!(field.ty, FieldType::Boolean, "{name}");
            assert_eq!(field.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_recording_media"), "{name}");
        }
        // start_dt: Datetime(index=True, required=True)
        let start_dt = field("start_dt");
        assert_eq!(start_dt.index, Some(IndexSpec::BTree));
        assert_eq!(start_dt.required, Some(true));
        // start_call_message_id: Many2one('mail.message', index=True)
        let start_call_message_id = field("start_call_message_id");
        assert_eq!(start_call_message_id.comodel(), Some("mail.message"));
        assert_eq!(start_call_message_id.index, Some(IndexSpec::BTree));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = DiscussCallHistory.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_unlink_cleanup_artifacts_attachments",
                "_compute_display_name",
                "_compute_duration_hour",
                "_compute_recording_media",
                "_broadcast_recording_availability",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.ondelete(at_uninstall=False)
        let ondelete = &flags_of("_unlink_cleanup_artifacts_attachments").ondelete;
        assert_eq!(ondelete.as_ref().map(|flag| flag.at_uninstall), Some(false));
        // @api.depends("channel_id.display_name", "start_dt") @api.depends_context("lang", "tz", "uid")
        let display_name = flags_of("_compute_display_name");
        assert_eq!(display_name.depends, vec!["channel_id.display_name", "start_dt"]);
        assert_eq!(display_name.depends_context, vec!["lang", "tz", "uid"]);
        // @api.depends("start_dt", "end_dt")
        assert_eq!(flags_of("_compute_duration_hour").depends, vec!["start_dt", "end_dt"]);
        // @api.depends("artifact_ids.media_id", "artifact_ids.recording_upload_pending")
        assert_eq!(
            flags_of("_compute_recording_media").depends,
            vec!["artifact_ids.media_id", "artifact_ids.recording_upload_pending"]
        );
    }

    /// An empty `discuss.call.history` recordset over a bare registry.
    fn test_call_history_recs() -> Records {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("discuss_call_history", Vec::new());
        let mut class = ModelClass::new("discuss.call.history", DiscussCallHistory.meta());
        for field in DiscussCallHistory.fields() {
            let mut field = field;
            field.setup_attrs("discuss.call.history", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("discuss.call.history", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("discuss.call.history")
    }

    /// The `MethodFn` of a registered method.
    fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
        DiscussCallHistory
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    #[tokio::test]
    async fn test_compute_duration_hour() {
        // `_compute_duration_hour` on records whose cached start/end values are
        // falsy: `end_dt = record.end_dt or fields.Datetime.now()` then the
        // start read raises on the null cursor... on an empty recordset the
        // compute loop simply does nothing.
        let recs = test_call_history_recs();
        let compute = method_fn("_compute_duration_hour");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let ret = compute(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    #[should_panic(expected = "TODO(port): discuss_call_history.py:79")]
    async fn test_broadcast_stays_a_todo() {
        let recs = test_call_history_recs();
        let broadcast = method_fn("_broadcast_recording_availability");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let _ = broadcast(&recs, &[], &Object::new(), &mut cx).await;
    }
}
