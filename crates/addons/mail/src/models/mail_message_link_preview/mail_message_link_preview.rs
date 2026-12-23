//! Port of `odoo/addons/mail/models/mail_message_link_preview.py` (unit
//! mail-mdl-mail_message_link_preview): `MessageMailLinkPreview`
//! (`mail.message.link.preview`), the link between link previews and messages.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;
use odoo_orm::table_objects::TableObject;

/// `class MessageMailLinkPreview(models.Model)`
/// (mail_message_link_preview.py:7): `_name = 'mail.message.link.preview'`,
/// `_inherit = ['bus.listener.mixin']`.
pub struct MessageMailLinkPreview;

impl ModelDef for MessageMailLinkPreview {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["bus.listener.mixin".into()], // _inherit
            ..ModelMeta::new("mail.message.link.preview") // _name
                .description("Link between link previews and messages") // _description
                .order("sequence, id") // _order
        }
        .index(TableObject::unique_index(
            // `_unique_message_link_preview = models.UniqueIndex("(message_id, link_preview_id)")`
            "_unique_message_link_preview",
            "(message_id, link_preview_id)",
            "",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // message_id = fields.Many2one("mail.message", required=True, index=True,
            //     ondelete="cascade")
            FieldDef::many2one("message_id", "mail.message").required(true).index(true).ondelete("cascade"),
            // link_preview_id = fields.Many2one("mail.link.preview", index=True, required=True,
            //     ondelete="cascade")
            FieldDef::many2one("link_preview_id", "mail.link.preview")
                .index(true)
                .required(true)
                .ondelete("cascade"),
            // sequence = fields.Integer("Sequence")
            FieldDef::integer("sequence").string("Sequence"),
            // is_hidden = fields.Boolean()
            FieldDef::boolean("is_hidden"),
            // author_id = fields.Many2one(related="message_id.author_id")
            FieldDef::many2one("author_id", "").related("message_id.author_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_bus_channels", _bus_channels),
            Method::new("_hide_and_notify", _hide_and_notify),
            Method::new("_unlink_and_notify", _unlink_and_notify),
            Method::new("_store_message_link_preview_fields", _store_message_link_preview_fields),
        ]
    }
}

method! {
    /// `_bus_channels(self)` (mail_message_link_preview.py:23): the bus
    /// channels of the link previews are the ones of their messages.
    pub async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // return self.message_id._bus_channels()
        let messages = recs.mapped_recs("message_id").await?;
        let ret = messages.call("_bus_channels", &[], &Object::new()).await?;
        Ok(Ret::Value(super::ret_value(ret, "mail.message._bus_channels")?))
    }
}

method! {
    /// `_hide_and_notify(self)` (mail_message_link_preview.py:26): hide the
    /// link previews and notify the bus of the deletions.
    pub async fn _hide_and_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        // self.is_hidden = True
        recs.set("is_hidden", true).await?;
        for message_link_preview in recs.iter() {
            hide_and_notify_impl(recs, &message_link_preview).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_and_notify(self)` (mail_message_link_preview.py:33): notify
    /// the bus of the deletions, then remove the link previews.
    pub async fn _unlink_and_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        for message_link_preview in recs.iter() {
            unlink_and_notify_impl(recs, &message_link_preview).await?;
        }
        // self.unlink()
        recs.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_store_message_link_preview_fields(self, res)`
    /// (mail_message_link_preview.py:40): the fields the discuss `Store`
    /// reads on a message link preview.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter will then carry the
    /// field list instead of a plain value.
    pub async fn _store_message_link_preview_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): mail_message_link_preview.py:40 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

/// `Store(bus_channel=self).delete(message_link_preview)`
/// (mail_message_link_preview.py:31): the discuss Store is not ported yet
/// (mail tools unit).
async fn hide_and_notify_impl(_bus_channel: &Records, _message_link_preview: &Records) -> OdooResult<()> {
    todo!("TODO(port): mail_message_link_preview.py:31 uses mail.tools.discuss.Store (mail tools unit)")
}

/// `Store(bus_channel=self).delete(message_link_preview)`
/// (mail_message_link_preview.py:37): the discuss Store is not ported yet
/// (mail tools unit).
async fn unlink_and_notify_impl(_bus_channel: &Records, _message_link_preview: &Records) -> OdooResult<()> {
    todo!("TODO(port): mail_message_link_preview.py:37 uses mail.tools.discuss.Store (mail tools unit)")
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
        let def = MessageMailLinkPreview;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _name, _inherit, _description, _order
        assert_eq!(meta.name.as_deref(), Some("mail.message.link.preview"));
        assert_eq!(meta.inherit, vec!["bus.listener.mixin".to_string()]);
        assert_eq!(meta.description.as_deref(), Some("Link between link previews and messages"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        // `_unique_message_link_preview = models.UniqueIndex("(message_id, link_preview_id)")`
        assert_eq!(meta.indexes.len(), 1);
        assert_eq!(meta.indexes[0].name, "_unique_message_link_preview");
        assert_eq!(meta.indexes[0].get_definition(), "UNIQUE INDEX (message_id, link_preview_id)");

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["message_id", "link_preview_id", "sequence", "is_hidden", "author_id"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // message_id: Many2one("mail.message", required=True, index=True, ondelete="cascade")
        let message_id = field("message_id");
        assert_eq!(message_id.comodel(), Some("mail.message"));
        assert_eq!(message_id.required, Some(true));
        assert_eq!(message_id.index, Some(IndexSpec::BTree));
        let FieldArgs::Many2one { ondelete, .. } = &message_id.args else {
            panic!("message_id is a Many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("cascade"));
        // link_preview_id: Many2one("mail.link.preview", index=True, required=True,
        //     ondelete="cascade")
        let link_preview_id = field("link_preview_id");
        assert_eq!(link_preview_id.comodel(), Some("mail.link.preview"));
        assert!(link_preview_id.index.is_some());
        assert_eq!(link_preview_id.required, Some(true));
        // sequence: Integer("Sequence")
        assert_eq!(field("sequence").string.as_deref(), Some("Sequence"));
        // is_hidden: Boolean() — no explicit label
        assert_eq!(field("is_hidden").string, None);
        // author_id: Many2one(related="message_id.author_id") — no comodel_name in
        // Python; the port carries the empty-string placeholder, derived at setup
        let author_id = field("author_id");
        assert_eq!(author_id.related.as_deref(), Some("message_id.author_id"));
        let FieldArgs::Many2one { comodel, .. } = &author_id.args else {
            panic!("author_id is a Many2one");
        };
        assert!(comodel.as_deref().unwrap_or_default().is_empty());
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MessageMailLinkPreview.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_bus_channels",
                "_hide_and_notify",
                "_unlink_and_notify",
                "_store_message_link_preview_fields",
            ]
        );
    }
}
