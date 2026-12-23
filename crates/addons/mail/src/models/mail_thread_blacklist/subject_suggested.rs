//! Port of `odoo/addons/mail/models/mail_thread_subject_suggested.py` (unit
//! mail-mdl-mail_thread_blacklist): `MailThreadSubjectSuggest`
//! (`mail.thread.subject.suggested`) — a thread whose discuss `Store` exposes
//! a suggested subject.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{db_id, rec_ids_value, record_key, ret_records, ret_value};

/// `class MailThreadSubjectSuggest(models.AbstractModel)` (mail_thread_subject_suggested.py:4).
pub struct MailThreadSubjectSuggest;

impl ModelDef for MailThreadSubjectSuggest {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["mail.thread".into()], // _inherit
            ..ModelMeta::new("mail.thread.subject.suggested") // _name
                .description("Thread with suggested subject") // _description
                .abstract_()                                       // models.AbstractModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_store_thread_fields", _store_thread_fields),
            Method::new("_message_get_suggested_subject", _message_get_suggested_subject),
            Method::new("_message_get_suggested_subject_batch", _message_get_suggested_subject_batch),
        ]
    }
}

method! {
    /// `_store_thread_fields(self, res, *, request_list, **kwargs)` (mail_thread_subject_suggested.py:9):
    /// the fields the discuss `Store` reads on a thread.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    // ported yet (mail tools unit); the `res` parameter will then carry the
    // field list instead of a plain value.
    pub async fn _store_thread_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _request_list: Value = p.get("request_list", Value::Null)?;
        // Python forwards `**kwargs` to the super call
        let _ = p.remaining();
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        todo!("TODO(port): mail_thread_subject_suggested.py:9 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_message_get_suggested_subject(self)` (mail_thread_subject_suggested.py:16).
    pub async fn _message_get_suggested_subject(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `self._message_get_suggested_subject_batch()[self.id]` — a
        // missing id is a KeyError in Python
        let batch = ret_value(
            recs.call("_message_get_suggested_subject_batch", &[], &Object::new()).await?,
            "_message_get_suggested_subject_batch",
        )?;
        let key = record_key(&recs.id()?);
        Ok(Ret::Value(
            batch
                .get(&key)
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("KeyError: {key}")))?,
        ))
    }
}

method! {
    /// `_message_get_suggested_subject_batch(self)` (mail_thread_subject_suggested.py:19):
    /// the suggested subject of each thread, as a `{thread_id: subject}` dict
    /// (the port keys the `Value` object by the stringified thread ids).
    pub async fn _message_get_suggested_subject_batch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut suggested = Object::new();
        for thread in recs.iter() {
            // Python: `thread._message_compute_subject()` (mail.thread)
            let subject = ret_value(
                thread.call("_message_compute_subject", &[], &Object::new()).await?,
                "mail.thread._message_compute_subject",
            )?;
            suggested.insert(record_key(&thread.id()?), subject);
        }
        // Python: `if messages := self._sort_suggested_messages(self.message_ids)`
        let message_ids = recs.recs("message_ids").await?;
        let messages = ret_records(
            recs
                .call("_sort_suggested_messages", &[rec_ids_value(&message_ids)?], &Object::new())
                .await?,
            &recs.model("mail.message"),
            "mail.thread._sort_suggested_messages",
        )?;
        if !messages.is_empty() {
            for record in recs.iter() {
                let record_id = db_id(&record.id()?)?;
                // Python: `record_msg = next((msg for msg in messages if
                //          msg.res_id == record.id and msg.message_type in ('comment', 'email')),
                //          self.env['mail.message'])`
                let mut record_msg = recs.model("mail.message");
                for msg in messages.iter() {
                    let res_id = msg.get("res_id").await?;
                    let message_type = msg.get("message_type").await?;
                    let is_discussion =
                        (message_type == v!("comment") || message_type == v!("email")) && res_id.as_i64() == Some(record_id);
                    if is_discussion {
                        record_msg = msg.clone();
                        break;
                    }
                }
                if record_msg.is_empty() {
                    continue;
                }
                // Python: `if subject := record_msg.subject`
                let subject = record_msg.get("subject").await?;
                if subject.is_truthy() {
                    suggested.insert(record_key(&record.id()?), subject);
                }
            }
        }
        Ok(Ret::Value(Value::Object(suggested)))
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
        let def = MailThreadSubjectSuggest;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.thread.subject.suggested"));
        assert_eq!(meta.description.as_deref(), Some("Thread with suggested subject"));
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        assert!(meta.abstract_);
        assert!(MailThreadSubjectSuggest.fields().is_empty());
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailThreadSubjectSuggest.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec!["_store_thread_fields", "_message_get_suggested_subject", "_message_get_suggested_subject_batch"]
        );
    }
}
