//! Port of `odoo/addons/mail/models/ir_attachment.py` (unit
//! mail-mdl-fetchmail): the `ir.attachment` extension with the ownership
//! tokens, the main-attachment registration and the discuss notifications.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObject;
use odoo_tools::misc::{limited_field_access_token, verify_limited_field_access_token};

use super::call_value;

/// `class IrAttachment(models.Model)` (ir_attachment.py:11): a pure extension
/// of `ir.attachment`.
pub struct IrAttachment;

impl ModelDef for IrAttachment {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.attachment"])
            // `_mail_call_artifact_uniq = models.UniqueIndex(...)` — the Python
            // name of the class attribute minus its leading underscore is the
            // SQL object name
            .index(TableObject::unique_index(
                "mail_call_artifact_uniq",
                "(res_id) WHERE res_model = 'mail.call.artifact'",
                "Only one attachment per call artifact is allowed.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::image("thumbnail"),
            FieldDef::boolean("has_thumbnail").compute("_compute_has_thumbnail"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends("thumbnail")
            Method::new("_compute_has_thumbnail", _compute_has_thumbnail).depends(&["thumbnail"]),
            Method::new("_has_attachments_ownership", _has_attachments_ownership),
            Method::new("_post_add_create", _post_add_create),
            Method::new("register_as_main_attachment", register_as_main_attachment),
            Method::new("_delete_and_notify", _delete_and_notify),
            Method::new("_unlink_from_thread_and_notify", _unlink_from_thread_and_notify),
            Method::new("_store_ownership_fields", _store_ownership_fields),
            Method::new("_store_attachment_fields", _store_attachment_fields),
            Method::new("_get_ownership_token", _get_ownership_token),
            Method::new("_get_thumbnail_token", _get_thumbnail_token),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_has_thumbnail(self)` (ir_attachment.py:23),
    /// `@api.depends("thumbnail")`.
    ///
    /// Python reads the lazy `BinaryValue.size` of the image; the port reads
    /// the plain binary `Value`, so the check is a non-empty content.
    pub(super) async fn _compute_has_thumbnail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for attachment in recs.iter() {
            let size = attachment
                .get("thumbnail")
                .await?
                .as_binary()
                .map(<[u8]>::len)
                .unwrap_or(0);
            attachment.set("has_thumbnail", Value::from(size > 0)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_has_attachments_ownership(self, attachment_tokens)` (ir_attachment.py:27):
    /// checks if the current user has ownership of all attachments in the
    /// recordset. Ownership is defined as either having 'write' access to the
    /// attachment, or providing a valid, scoped 'attachment_ownership' access
    /// token.
    pub(super) async fn _has_attachments_ownership(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let attachment_tokens: Option<Vec<Value>> = p.opt("attachment_tokens")?;
        p.done()?;
        // Python: `attachment_tokens or ([None] * len(self))`
        let mut attachment_tokens =
            attachment_tokens.unwrap_or_else(|| std::iter::repeat(Value::Null).take(recs.len()).collect());
        if attachment_tokens.len() != recs.len() {
            return Err(OdooError::user("An access token must be provided for each attachment."));
        }
        for (attachment, token) in recs.iter().zip(attachment_tokens.drain(..)) {
            if attachment.exists().await?.is_empty() {
                return Ok(Ret::Value(Value::Bool(false)));
            }
            if attachment.sudo(false).has_access("write").await? {
                continue;
            }
            // Python: `return token and verify_limited_field_access_token(...)`
            if !token.is_truthy()
                || !verify_limited_field_access_token(
                    recs.model_name(),
                    super::db_id(&attachment.id()?)?,
                    "id",
                    token.to_string().as_str(),
                    "attachment_ownership",
                    &database_secret(recs).await?,
                )?
            {
                return Ok(Ret::Value(Value::Bool(false)));
            }
        }
        Ok(Ret::Value(Value::Bool(true)))
    }
}

odoo_orm::method! {
    /// `_post_add_create(self, **kwargs)` (ir_attachment.py:50): overrides
    /// behaviour when the attachment is created through the controller.
    pub(super) async fn _post_add_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        cx.call_super(recs, args, kwargs).await?;
        recs.call("register_as_main_attachment", &[], &vals! {"force": false}).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `register_as_main_attachment(self, force=True)` (ir_attachment.py:56):
    /// registers this attachment as the main one of the model it is attached
    /// to.
    ///
    /// :param force: if set, the method always updates the existing main
    ///     attachment otherwise it only sets the main attachment if there is
    ///     none.
    pub(super) async fn register_as_main_attachment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force: bool = p.get("force", true)?;
        p.done()?;
        let todo = recs
            .filtered(|attachment| {
                Box::pin(async move {
                    Ok(attachment.get("res_model").await?.is_truthy() && attachment.get("res_id").await?.is_truthy())
                })
            })
            .await?;
        if todo.is_empty() {
            return Ok(Ret::None);
        }
        for (model, (_value, attachments)) in todo.grouped_field("res_model").await? {
            let related_records = recs.env().model(&model).browse(
                attachments
                    .mapped("res_id")
                    .await?
                    .iter()
                    .filter_map(|res_id| res_id.as_i64())
                    .map(Id::Db)
                    .collect::<Vec<_>>(),
            );
            // Python: `if not hasattr(related_records, '_message_set_main_attachment_id'): return`
            if related_records.class().method_chain("_message_set_main_attachment_id").is_none() {
                return Ok(Ret::None);
            }
            // this action is generic; if user cannot update record do not crash
            // just skip update
            for (related_record, attachment) in related_records.iter().zip(attachments.iter()) {
                if let Err(e) = related_record
                    .call(
                        "_message_set_main_attachment_id",
                        &[super::rec_ids_value(&attachment)?],
                        &vals! {"force": force},
                    )
                    .await
                {
                    // Python: `with contextlib.suppress(AccessError)`
                    if matches!(e, OdooError::AccessError(_) | OdooError::AccessDenied(_)) {
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_delete_and_notify(self, message=None)` (ir_attachment.py:78): update
    /// the message's write date, notify the bus per attachment, then delete.
    pub(super) async fn _delete_and_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_ids: Option<Vec<i64>> = p.opt("message")?;
        p.done()?;
        let message = recs.model("mail.message").browse(message_ids.unwrap_or_default());
        let message_payload = if !message.is_empty() {
            // sudo: mail.message - safe write just updating the date, because guests don't have the rights
            message.sudo(true).write(Object::new()).await?; // to make sure write_date on the message is updated
            v!({
                "id": message.get("id").await?,
                "write_date": message.get("write_date").await?,
            })
        } else {
            null
        };
        for attachment in recs.iter() {
            attachment
                .call(
                    "_bus_send",
                    &[
                        v!("ir.attachment/delete"),
                        v!({
                            "id": attachment.id().ok().map(|id| id.to_value()).unwrap_or(Value::Bool(false)),
                            "message": message_payload.clone(),
                        }),
                    ],
                    &Object::new(),
                )
                .await?;
        }
        recs.unlink().await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_unlink_from_thread_and_notify(self, message)` (ir_attachment.py:94):
    /// attach the given attachments to the message they are posted on, so
    /// that they leave the attachment list of their thread while staying on
    /// that message: removing a file from that list is not meant to edit the
    /// messages using it. They are then deleted along with the message.
    pub(super) async fn _unlink_from_thread_and_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_ids: Vec<i64> = p.get("message", Vec::new())?;
        p.done()?;
        let message = recs.model("mail.message").browse(message_ids);
        recs.write(vals! {
            "res_model": message.model_name(),
            "res_id": message.get("id").await?,
        })
        .await?;
        for attachment in recs.iter() {
            // Python: `Store(bus_channel=attachment).add(attachment,
            // {"res_model": message._name, "thread": False})` — the discuss
            // `Store` of mail.tools.discuss is not ported.
            let _ = attachment;
            todo!("TODO(port): ir_attachment.py:104 uses mail.tools.discuss.Store (not ported)");
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_store_ownership_fields(self, res)` (ir_attachment.py:106): the
    /// ownership token field of the discuss `Store` serialization.
    pub(super) async fn _store_ownership_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_attachment.py:106 uses mail.tools.discuss.Store (not ported)");
    }
}

odoo_orm::method! {
    /// `_store_attachment_fields(self, res, **kwargs)` (ir_attachment.py:109):
    /// the attachment fields of the discuss `Store` serialization.
    pub(super) async fn _store_attachment_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_attachment.py:109 uses mail.tools.discuss.Store (not ported)");
    }
}

odoo_orm::method! {
    /// `_get_ownership_token(self)` (ir_attachment.py:119): returns a scoped
    /// limited access token that indicates ownership of the attachment when
    /// using `_has_attachments_ownership`. If verified by
    /// `verify_limited_field_access_token`, accessing the attachment bypasses
    /// the ACLs.
    pub(super) async fn _get_ownership_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let token = limited_field_access_token(
            recs.model_name(),
            super::db_id(&recs.id()?)?,
            "id",
            None,
            "attachment_ownership",
            &database_secret(recs).await?,
        )?;
        Ok(Ret::Value(Value::from(token)))
    }
}

odoo_orm::method! {
    /// `_get_thumbnail_token(self)` (ir_attachment.py:129).
    pub(super) async fn _get_thumbnail_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let token = limited_field_access_token(
            recs.model_name(),
            super::db_id(&recs.id()?)?,
            "thumbnail",
            None,
            "binary",
            &database_secret(recs).await?,
        )?;
        Ok(Ret::Value(Value::from(token)))
    }
}

/// The `database.secret` config parameter, the HMAC key of the access tokens
/// (`misc.hmac`, misc.py:1811:
/// `env['ir.config_parameter'].get_str('database.secret')`; Python calls it on
/// the `su` environment).
async fn database_secret(recs: &Records) -> OdooResult<Vec<u8>> {
    let secret = call_value(
        &recs.model("ir.config_parameter").sudo(true),
        "get_str",
        &[v!("database.secret")],
        &Object::new(),
    )
    .await?
    .to_string();
    Ok(secret.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_registration() {
        let meta = IrAttachment.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.attachment".to_string()]);
        // `_mail_call_artifact_uniq = models.UniqueIndex(...)`
        assert_eq!(meta.indexes.len(), 1);
        let index = &meta.indexes[0];
        assert_eq!(index.name, "mail_call_artifact_uniq");
        assert_eq!(index.message, "Only one attachment per call artifact is allowed.");
        match &index.kind {
            odoo_orm::table_objects::TableObjectKind::Index { unique, definition } => {
                assert!(unique);
                assert_eq!(definition, "(res_id) WHERE res_model = 'mail.call.artifact'");
            }
            _ => panic!("mail_call_artifact_uniq is an index"),
        }

        let fields = IrAttachment.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["thumbnail", "has_thumbnail"]);

        let methods = IrAttachment.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_has_thumbnail",
                "_has_attachments_ownership",
                "_post_add_create",
                "register_as_main_attachment",
                "_delete_and_notify",
                "_unlink_from_thread_and_notify",
                "_store_ownership_fields",
                "_store_attachment_fields",
                "_get_ownership_token",
                "_get_thumbnail_token",
            ]
        );
        let compute = methods.iter().find(|m| m.name == "_compute_has_thumbnail").unwrap();
        assert_eq!(compute.flags.depends, vec!["thumbnail"]);
    }
}
