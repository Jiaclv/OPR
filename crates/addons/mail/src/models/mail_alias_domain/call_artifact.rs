//! Port of `odoo/addons/mail/models/mail_call_artifact.py` (unit
//! mail-mdl-mail_alias_domain): `MailCallArtifact` (`mail.call.artifact`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

use super::{db_id, id_or_false, rec_ids_value};

/// `class MailCallArtifact(models.Model)` (mail_call_artifact.py:7):
/// represent a discrete product of a call (audio, transcript etc.).
///
/// For media artifacts, each record acts as a thin metadata wrapper (timing,
/// source, etc.) for exactly one media file, keeping the ir_attachment table
/// lean.
pub struct MailCallArtifact;

impl ModelDef for MailCallArtifact {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.call.artifact") // _name
            .description("Call Artifact") // _description
            .sql_constraint(SqlConstraint::new(
                // `_start_before_end = models.Constraint(...)`
                "_start_before_end",
                "CHECK(start_ms < end_ms)",
                "End time must be after the start time.",
            ))
            .sql_constraint(SqlConstraint::new(
                // `_artifact_has_possessor = models.Constraint(...)` —
                // required=False as artifact can also owned by other call
                // models (ensured by constraints)
                "_artifact_has_possessor",
                "CHECK(num_nonnulls(discuss_call_history_id) = 1)",
                "Artifact must be linked to a call source.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("discuss_call_history_id", "discuss.call.history")
                .string("Discuss Call History")
                .ondelete("cascade")
                .required(false)
                .index(true),
            FieldDef::many2one("recording_started_by_id", "res.users")
                .string("Recording Started By")
                .readonly(true)
                .ondelete("set null"),
            FieldDef::boolean("recording_upload_pending").copy(false),
            FieldDef::many2one("media_id", "ir.attachment")
                .string("Media Attachment")
                .compute("_compute_media_id"),
            FieldDef::integer("start_ms")
                .string("Start (ms)")
                .default(v!(0))
                .required(true)
                .help("Offset from the start of the call in milliseconds"),
            FieldDef::integer("end_ms")
                .string("End (ms)")
                .default(v!(0))
                .required(true)
                .help("Offset from the start of the call in milliseconds"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.constrains("start_ms", "end_ms", "discuss_call_history_id")
            Method::new("_constrains_artifacts_overlap", _constrains_artifacts_overlap).constrains(&[
                "start_ms",
                "end_ms",
                "discuss_call_history_id",
            ]),
            Method::new("_get_artifacts_grouped_by_call", _get_artifacts_grouped_by_call),
            Method::new("_is_overlap_candidate", _is_overlap_candidate),
            Method::new("_check_artifacts_overlap", _check_artifacts_overlap),
            Method::new("_compute_media_id", _compute_media_id),
            Method::new("_get_related_call", _get_related_call),
            Method::new("_is_recording_media", _is_recording_media),
            Method::new("_is_recording_available", _is_recording_available),
            Method::new("_send_recording_available_email", _send_recording_available_email),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_cleanup_media_attachment", _unlink_cleanup_media_attachment).ondelete(false),
        ]
    }
}

method! {
    /// `_constrains_artifacts_overlap(self)` (mail_call_artifact.py:50),
    /// `@api.constrains("start_ms", "end_ms", "discuss_call_history_id")`:
    /// check that artifacts within the same call do not overlap.
    pub async fn _constrains_artifacts_overlap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `grouped_artifacts = self._get_artifacts_grouped_by_call()`
        let grouped = artifacts_grouped_by_call(recs).await?;
        for (key, artifacts) in grouped {
            // Python: `if not key: continue`
            if key.is_truthy() {
                check_artifacts_overlap(recs, &artifacts).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_artifacts_grouped_by_call(self)` (mail_call_artifact.py:59):
    /// return a dict mapping call records to their respective artifact
    /// recordsets. This hook allows other modules to include artifacts linked
    /// to different call models (e.g., voip.call) in the overlap validation.
    ///
    /// The Python dict travels as a list of `{'key': value, 'artifacts': ids}`
    /// (contract §13).
    pub async fn _get_artifacts_grouped_by_call(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let grouped = artifacts_grouped_by_call(recs).await?;
        let items: Vec<Value> = grouped
            .into_iter()
            .map(|(key, artifacts)| -> OdooResult<Value> {
                Ok(vals! {
                    "key": key,
                    "artifacts": rec_ids_value(&artifacts)?,
                }
                .into())
            })
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Value(Value::from_vec(items)))
    }
}

/// The body of `_get_artifacts_grouped_by_call`: the artifacts of the calls of
/// ``recs``, grouped by their call (`grouped('discuss_call_history_id')`) —
/// the Python dict as `(key, artifacts)` pairs.
async fn artifacts_grouped_by_call(recs: &Records) -> OdooResult<Vec<(Value, Records)>> {
    // Python: `all_artifacts = self.discuss_call_history_id.artifact_ids`
    let all_artifacts = recs.mapped_recs("discuss_call_history_id").await?.recs("artifact_ids").await?;
    let grouped = all_artifacts.grouped_field("discuss_call_history_id").await?;
    Ok(grouped.into_values().collect())
}

method! {
    /// `_is_overlap_candidate(self)` (mail_call_artifact.py:67): determine if
    /// self should be checked for overlap.
    pub async fn _is_overlap_candidate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_check_artifacts_overlap(self, artifacts)` (mail_call_artifact.py:71):
    /// check if the provided artifacts overlap in time.
    ///
    /// The artifacts travel as ids (contract §13).
    pub async fn _check_artifacts_overlap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let artifacts_value: Value = p.get("artifacts", Value::Null)?;
        p.done()?;
        let artifacts = recs.browse(super::ids_of_value(&artifacts_value));
        check_artifacts_overlap(recs, &artifacts).await?;
        Ok(Ret::None)
    }
}

/// The body of `_check_artifacts_overlap`.
async fn check_artifacts_overlap(_recs: &Records, artifacts: &Records) -> OdooResult<()> {
    // Python: `candidates = sorted((a for a in artifacts if a._is_overlap_candidate()), key=lambda x: x.start_ms)`
    let mut keyed: Vec<(Value, Records)> = Vec::new();
    for artifact in artifacts.iter() {
        let candidate = match artifact.call("_is_overlap_candidate", &[], &Object::new()).await? {
            Ret::Value(value) => value.is_truthy(),
            Ret::None => false,
            Ret::Records(_) => {
                return Err(OdooError::internal("_is_overlap_candidate did not return a value"))
            }
        };
        if candidate {
            keyed.push((artifact.get("start_ms").await?, artifact));
        }
    }
    // a stable sort by the `start_ms` key
    keyed.sort_by(|a, b| a.0.py_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let candidates = keyed.into_iter().map(|(_, artifact)| artifact).collect::<Vec<_>>();
    for pair in candidates.windows(2) {
        // Python: `if candidates[i].end_ms > candidates[i + 1].start_ms:`
        let end_ms = pair[0].get("end_ms").await?;
        let start_ms = pair[1].get("start_ms").await?;
        let (Some(end_ms), Some(start_ms)) = (end_ms.as_i64(), start_ms.as_i64()) else {
            return Err(OdooError::internal("mail.call.artifact: start_ms/end_ms must be integers"));
        };
        if end_ms > start_ms {
            return Err(OdooError::validation("Media artifacts overlap."));
        }
    }
    Ok(())
}

method! {
    /// `_compute_media_id(self)` (mail_call_artifact.py:84).
    pub async fn _compute_media_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `attachments = self.env["ir.attachment"].search_fetch([
        //              ("res_model", "=", self._name), ("res_id", "in", self.ids)], ['res_id'])`
        let attachments = recs
            .model("ir.attachment")
            .search_fetch(
                &v!([
                    v!(["res_model", "=", recs.model_name()]),
                    v!(["res_id", "in", recs.int_ids()?]),
                ]),
                Some(&["res_id"]),
                0,
                None,
                None,
            )
            .await?;
        // Python: `attachment_by_res_id = attachments.grouped('res_id')`
        let attachment_by_res_id = attachments.grouped_field("res_id").await?;
        for artifact in recs.iter() {
            // Python: `artifact.media_id = attachment_by_res_id.get(artifact.id)`
            let key = Value::Int(db_id(&artifact.id()?)?).to_json().to_string();
            let media_id = match attachment_by_res_id.get(&key) {
                Some((_, attachment)) => id_or_false(attachment)?,
                None => Value::Bool(false),
            };
            artifact.set("media_id", media_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_related_call(self)` (mail_call_artifact.py:96): return the
    /// parent call record (discuss.call.history, voip.call, etc.).
    pub async fn _get_related_call(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Records(recs.recs("discuss_call_history_id").await?))
    }
}

method! {
    /// `_is_recording_media(self)` (mail_call_artifact.py:101).
    pub async fn _is_recording_media(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `bool(not self.recording_upload_pending and self.media_id and
        //          self.media_id.mimetype and self.media_id.mimetype.startswith(("audio/", "video/")))`
        let is_media = if recs.get("recording_upload_pending").await?.is_truthy() {
            false
        } else {
            let media = recs.recs("media_id").await?;
            if media.is_empty() {
                false
            } else {
                let mimetype = media.get("mimetype").await?;
                mimetype.is_truthy()
                    && (mimetype.to_string().starts_with("audio/") || mimetype.to_string().starts_with("video/"))
            }
        };
        Ok(Ret::Value(Value::from(is_media)))
    }
}

method! {
    /// `_is_recording_available(self)` (mail_call_artifact.py:110).
    pub async fn _is_recording_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(recs.call("_is_recording_media", &[], &Object::new()).await?)
    }
}

method! {
    /// `_send_recording_available_email(self)` (mail_call_artifact.py:114):
    /// queue an email when upload and any requested transcription are ready.
    /// Either completion callback can run first, so readiness is checked
    /// here. Artifacts without a recording starter do not generate an email.
    pub async fn _send_recording_available_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut mail_values: Vec<Object> = Vec::new();
        for artifact in recs.iter() {
            // Python: `starter = artifact.recording_started_by_id; partner = starter.partner_id`
            let starter = artifact.recs("recording_started_by_id").await?;
            let partner = starter.recs("partner_id").await?;
            let available = match artifact.call("_is_recording_available", &[], &Object::new()).await? {
                Ret::Value(value) => value.is_truthy(),
                Ret::None => false,
                Ret::Records(_) => {
                    return Err(OdooError::internal("_is_recording_available did not return a value"))
                }
            };
            if partner.is_empty() || !available {
                continue;
            }
            // Python: `artifact = artifact.with_context(lang=partner.lang)`
            let artifact_lang = partner.get("lang").await?;
            let artifact = if artifact_lang.is_truthy() {
                artifact.with_context(vals! {"lang": artifact_lang})
            } else {
                artifact
            };
            let call = artifact.recs("discuss_call_history_id").await?;
            // Python: `subject = artifact.env._("Meeting recording from “%(channel)s”",
            //          channel=call.channel_id.display_name)`
            let channel_display_name = call.recs("channel_id").await?.get("display_name").await?.to_string();
            let subject = format!("Meeting recording from “{channel_display_name}”");
            let view_url = format!(
                "{}/odoo/discuss.call.history/{}",
                artifact.get_base_url().await?,
                db_id(&call.id()?)?,
            );
            // Python: `body = Markup('<h2>%s</h2><p>%s</p><p><a href="%s">%s</a></p>') % (...)`
            let body = format!(
                "<h2>{subject}</h2><p>Your meeting recording is available in Odoo.</p>\
                 <p><a href=\"{view_url}\">View recording</a></p>"
            );
            // Python: `body = artifact.env["mail.render.mixin"]._render_encapsulate(
            //              "mail.mail_notification_light", body,
            //              add_context={"company": starter.company_id, "record_name": subject},
            //              context_record=artifact)`
            let company = starter.recs("company_id").await?;
            let body = match artifact
                .model("mail.render.mixin")
                .call(
                    "_render_encapsulate",
                    &[v!("mail.mail_notification_light"), Value::from(body)],
                    &vals! {
                        "add_context": vals! {
                            "company": rec_ids_value(&company)?,
                            "record_name": subject.clone(),
                        },
                        "context_record": rec_ids_value(&artifact)?,
                    },
                )
                .await?
            {
                Ret::Value(value) => value,
                Ret::None => Value::Bool(false),
                Ret::Records(_) => {
                    return Err(OdooError::internal("_render_encapsulate did not return a value"))
                }
            };
            // Python: `"email_from": starter.company_id.email_formatted or starter.email_formatted`
            let email_from = {
                let company_from = company.get("email_formatted").await?;
                if company_from.is_truthy() {
                    company_from
                } else {
                    starter.get("email_formatted").await?
                }
            };
            mail_values.push(vals! {
                "auto_delete": true,
                "body_html": body,
                "email_from": email_from,
                "model": artifact.model_name(),
                "recipient_ids": v!([v!([Command::Link.code(), db_id(&partner.id()?)?])]),
                "res_id": db_id(&artifact.id()?)?,
                "subject": subject,
            });
        }
        // sudo: mail.mail - recording callbacks queue mail for the
        // authenticated starters.
        recs
            .model("mail.mail")
            .sudo(true)
            .create(mail_values)
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_cleanup_media_attachment(self)` (mail_call_artifact.py:159),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_cleanup_media_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.mapped_recs("media_id").await?.sudo(true).unlink().await?;
        Ok(Ret::None)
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
        let def = MailCallArtifact;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.call.artifact"));
        assert_eq!(meta.description.as_deref(), Some("Call Artifact"));
        assert!(!meta.abstract_);
        assert_eq!(meta.sql_constraints.len(), 2);
        let start_before_end = &meta.sql_constraints[0];
        assert_eq!(start_before_end.name, "_start_before_end");
        assert_eq!(start_before_end.definition, "CHECK(start_ms < end_ms)");
        assert_eq!(start_before_end.message, "End time must be after the start time.");
        let possessor = &meta.sql_constraints[1];
        assert_eq!(possessor.name, "_artifact_has_possessor");
        assert_eq!(possessor.definition, "CHECK(num_nonnulls(discuss_call_history_id) = 1)");
        assert_eq!(possessor.message, "Artifact must be linked to a call source.");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailCallArtifact.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "discuss_call_history_id",
                "recording_started_by_id",
                "recording_upload_pending",
                "media_id",
                "start_ms",
                "end_ms",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        let call_history = field("discuss_call_history_id");
        assert_eq!(call_history.comodel(), Some("discuss.call.history"));
        let FieldArgs::Many2one { ondelete, .. } = &call_history.args else {
            panic!("discuss_call_history_id is a Many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        assert_eq!(call_history.required, Some(false));
        assert_eq!(call_history.index, Some(odoo_orm::fields::IndexSpec::BTree));
        let starter = field("recording_started_by_id");
        assert_eq!(starter.comodel(), Some("res.users"));
        assert_eq!(starter.readonly, Some(true));
        let FieldArgs::Many2one { ondelete, .. } = &starter.args else {
            panic!("recording_started_by_id is a Many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("set null"));
        assert_eq!(field("recording_upload_pending").copy, Some(false));
        let media = field("media_id");
        assert_eq!(media.comodel(), Some("ir.attachment"));
        assert!(matches!(&media.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_media_id"))));
        for (name, string) in [("start_ms", "Start (ms)"), ("end_ms", "End (ms)")] {
            let field = field(name);
            assert_eq!(field.string.as_deref(), Some(string));
            assert!(matches!(&field.default, Some(odoo_orm::fields::MethodSpec::Static(v)) if v.as_i64() == Some(0)));
            assert_eq!(field.required, Some(true));
            assert_eq!(field.help.as_deref(), Some("Offset from the start of the call in milliseconds"));
        }
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailCallArtifact.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_constrains_artifacts_overlap",
                "_get_artifacts_grouped_by_call",
                "_is_overlap_candidate",
                "_check_artifacts_overlap",
                "_compute_media_id",
                "_get_related_call",
                "_is_recording_media",
                "_is_recording_available",
                "_send_recording_available_email",
                "_unlink_cleanup_media_attachment",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        let constrains = method("_constrains_artifacts_overlap");
        assert_eq!(constrains.flags.constrains, vec!["start_ms", "end_ms", "discuss_call_history_id"]);
        let ondelete = method("_unlink_cleanup_media_attachment");
        // @api.ondelete(at_uninstall=False)
        let flag = ondelete.flags.ondelete.as_ref().expect("@api.ondelete");
        assert!(!flag.at_uninstall);
    }
}
