//! Port of `odoo/addons/mail/models/mail_thread_main_attachment.py` (unit
//! mail-mdl-mail_thread_blacklist): `MailThreadMainAttachment`
//! (`mail.thread.main.attachment`) — the mixin adding main attachment support
//! to the MailThread class.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{db_id, ids_of_value, rec_ids_value};

/// `class MailThreadMainAttachment(models.AbstractModel)` (mail_thread_main_attachment.py:8):
/// mixin that adds main attachment support to the MailThread class.
pub struct MailThreadMainAttachment;

impl ModelDef for MailThreadMainAttachment {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["mail.thread".into()], // _inherit
            ..ModelMeta::new("mail.thread.main.attachment") // _name
                .description("Mail Main Attachment management") // _description
                .abstract_()                                     // models.AbstractModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::many2one("message_main_attachment_id", "ir.attachment")
            .string("Main Attachment")
            .copy(false)
            .index(odoo_orm::fields::IndexSpec::BTreeNotNull)]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_message_post_after_hook", _message_post_after_hook),
            Method::new("_message_set_main_attachment_id", _message_set_main_attachment_id),
            Method::new("_store_thread_fields", _store_thread_fields),
        ]
    }
}

method! {
    /// `_message_post_after_hook(self, message)` (mail_thread_main_attachment.py:17):
    /// set main attachment field if necessary.
    pub async fn _message_post_after_hook(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        // Python: `self.sudo()._message_set_main_attachment_id(message.attachment_ids)`
        // — a recordset argument travels through the dynamic call as its ids
        let attachment_ids = recs
            .model("mail.message")
            .browse(ids_of_value(&message))
            .recs("attachment_ids")
            .await?;
        recs
            .sudo(true)
            .call("_message_set_main_attachment_id", &[rec_ids_value(&attachment_ids)?], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_message_set_main_attachment_id(self, attachments, force=False, filter_xml=True)`
    /// (mail_thread_main_attachment.py:22): update 'main' attachment.
    ///
    /// :param list attachments: new main attachment IDS; if several attachments
    ///   are given, we search for pdf or image first;
    /// :param boolean force: if set, replace an existing attachment; otherwise
    ///   update is skipped;
    /// :param filter_xml: filters out xml (and octet-stream) attachments, as in
    ///   most cases you don't want that kind of file to end up as main
    ///   attachment of records;
    pub async fn _message_set_main_attachment_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachments_value: Value = p.get("attachments", Value::Null)?;
        let force: bool = p.get("force", false)?;
        let filter_xml: bool = p.get("filter_xml", true)?;
        p.done()?;
        // a recordset argument travels through the dynamic call as its ids
        let mut attachments = recs.model("ir.attachment").browse(ids_of_value(&attachments_value));
        // Python: `if attachments and (force or not self.message_main_attachment_id)`
        let main_attachment = recs.get("message_main_attachment_id").await?;
        if !attachments.is_empty() && (force || !main_attachment.is_truthy()) {
            // We filter out attachment with 'xml', 'octet' and 'rfc822' (raw email) types
            if filter_xml {
                attachments = attachments
                    .filtered(|attachment| {
                        Box::pin(async move {
                            let mimetype = attachment.get("mimetype").await?.to_string();
                            Ok(!mimetype.ends_with("xml")
                                && !mimetype.ends_with("application/octet-stream")
                                && mimetype != "message/rfc822")
                        })
                    })
                    .await?;
            }

            // Assign one of the attachments as the main according to the
            // following priority: pdf, image, other types.
            // Python: `max(attachments, key=lambda r: (r.mimetype.endswith('pdf'),
            //          r.mimetype.startswith('image')))` — max keeps the first
            // maximal element
            let mut main_attachment_id: Option<Value> = None;
            let mut main_key = (false, false);
            for attachment in attachments.iter() {
                let mimetype = attachment.get("mimetype").await?.to_string();
                let key = (mimetype.ends_with("pdf"), mimetype.starts_with("image"));
                if main_attachment_id.is_none() || key > main_key {
                    main_attachment_id = Some(Value::Int(db_id(&attachment.id()?)?));
                    main_key = key;
                }
            }
            if let Some(main_attachment_id) = main_attachment_id {
                recs.set("message_main_attachment_id", main_attachment_id).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_store_thread_fields(self, res, *, request_list, **kwargs)` (mail_thread_main_attachment.py:49):
    /// the fields the discuss `Store` reads on a thread.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    // ported yet (mail tools unit); the `res` parameter will then carry the
    // field list instead of a plain value.
    pub async fn _store_thread_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        todo!("TODO(port): mail_thread_main_attachment.py:49 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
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
        let def = MailThreadMainAttachment;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.thread.main.attachment"));
        assert_eq!(meta.description.as_deref(), Some("Mail Main Attachment management"));
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        assert!(meta.abstract_);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailThreadMainAttachment.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["message_main_attachment_id"]);
        let field = &fields[0];
        assert_eq!(field.ty, FieldType::Many2one);
        assert_eq!(field.string.as_deref(), Some("Main Attachment"));
        assert_eq!(field.comodel(), Some("ir.attachment"));
        assert_eq!(field.copy, Some(false));
        assert_eq!(field.index, Some(odoo_orm::fields::IndexSpec::BTreeNotNull));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailThreadMainAttachment.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec!["_message_post_after_hook", "_message_set_main_attachment_id", "_store_thread_fields"]
        );
    }

    /// The mimetype priority of `_message_set_main_attachment_id`: pdf beats
    /// image beats the rest, and `max` keeps the first maximal element.
    #[test]
    fn test_main_attachment_priority_matches_python_max() {
        let key_of = |mimetype: &str| (mimetype.ends_with("pdf"), mimetype.starts_with("image"));
        // pdf beats image, wherever it sits in the list
        let mut best: Option<(bool, bool)> = None;
        let mut winner = 0usize;
        for (index, mimetype) in ["text/plain", "image/png", "application/pdf"].iter().enumerate() {
            let key = key_of(mimetype);
            if best.is_none() || key > best.unwrap() {
                best = Some(key);
                winner = index;
            }
        }
        assert_eq!(winner, 2);
        // among equal keys the first element wins
        let mut best: Option<(bool, bool)> = None;
        let mut winner = 0usize;
        for (index, mimetype) in ["image/a.png", "image/b.png"].iter().enumerate() {
            let key = key_of(mimetype);
            if best.is_none() || key > best.unwrap() {
                best = Some(key);
                winner = index;
            }
        }
        assert_eq!(winner, 0);
    }
}
