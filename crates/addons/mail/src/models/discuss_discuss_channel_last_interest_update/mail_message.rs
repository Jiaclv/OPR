//! Port of `odoo/addons/mail/models/discuss/mail_message.py` (unit
//! mail-mdl-discuss_discuss_channel_last_interest_update): the discuss
//! extension of `mail.message` (the call-history link, the channel compute and
//! the discuss Store / bus hooks).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{ret_records, ret_value};

/// `class MailMessage(models.Model)` (mail_message.py:7): `_inherit =
/// "mail.message"` — a pure extension.
pub struct MailMessage;

impl ModelDef for MailMessage {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["mail.message"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // call_history_ids = fields.One2many("discuss.call.history", "start_call_message_id")
            FieldDef::one2many("call_history_ids", "discuss.call.history", "start_call_message_id"),
            // channel_id = fields.Many2one("discuss.channel", compute="_compute_channel_id")
            FieldDef::many2one("channel_id", "discuss.channel").compute("_compute_channel_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends("model", "res_id") def _compute_channel_id (mail_message.py:13)
            Method::new("_compute_channel_id", _compute_channel_id).depends(&["model", "res_id"]),
            // def _get_with_access(self, mode="read", **kwargs) (line 21)
            Method::new("_get_with_access", _get_with_access),
            // def _store_message_fields(self, res, **kwargs) (line 28)
            Method::new("_store_message_fields", _store_message_fields),
            // def _store_extra_fields(self, res, *, format_reply) (line 36)
            Method::new("_store_extra_fields", _store_extra_fields),
            // def _bus_channels(self) (line 84)
            Method::new("_bus_channels", _bus_channels),
        ]
    }
}

method! {
    /// `_compute_channel_id(self)` (mail_message.py:14),
    /// `@api.depends("model", "res_id")`.
    pub async fn _compute_channel_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for message in recs.iter() {
            // Python: `if message.model == "discuss.channel" and message.res_id:`
            let model = message.get("model").await?;
            let res_id = message.get("res_id").await?;
            if model == v!("discuss.channel") && res_id.is_truthy() {
                // Python: `message.channel_id = self.env["discuss.channel"].browse(message.res_id)`
                let channel = message
                    .model("discuss.channel")
                    .browse(res_id.to_i64().map_or_else(Vec::new, |id| vec![id]));
                message.set("channel_id", channel.ids().first().cloned().unwrap_or(Id::Db(0)).to_value()).await?;
            } else {
                // Python: `message.channel_id = False`
                message.set("channel_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_with_access(self, mode="read", **kwargs)` (mail_message.py:21):
    /// override to allow users/guests to edit their own messages in channels.
    pub async fn _get_with_access(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mode: String = p.get("mode", "read".to_string())?;
        let _ = p.remaining();
        // Python: `res = super()._get_with_access(mode=mode, **kwargs)`
        let res = cx.call_super(recs, args, kwargs).await?;
        // Python: `if not res and mode == "write" and self.channel_id and self.is_current_user_or_guest_author:`
        let res_is_falsy = match &res {
            Ret::Records(records) => records.is_empty(),
            Ret::None => true,
            Ret::Value(value) => !value.is_truthy(),
        };
        if res_is_falsy && mode == "write" {
            let channel_id = recs.get("channel_id").await?;
            let is_author = recs.get("is_current_user_or_guest_author").await?;
            if channel_id.is_truthy() && is_author.is_truthy() {
                // Python: `return self`
                return Ok(Ret::Records(recs.clone()));
            }
        }
        // Python: `return res` — the recordset result of the super call
        match res {
            Ret::Records(_) => Ok(res),
            Ret::None => Ok(Ret::None),
            Ret::Value(value) => Ok(Ret::Records(ret_records(
                Ret::Value(value),
                recs,
                "super()._get_with_access",
            )?)),
        }
    }
}

method! {
    /// `_store_message_fields(self, res, **kwargs)` (mail_message.py:28).
    pub async fn _store_message_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _ = p.remaining();
        // Python: `super()._store_message_fields(res, **kwargs)`
        cx.call_super(recs, args, kwargs).await?;
        // Python: `res.many("call_history_ids", ["duration_hour", "end_dt", "has_recording"],
        //     predicate=lambda m: m.body and 'data-oe-type="call"' in m.body)`
        todo!("TODO(port): mail_message.py:30 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_extra_fields(self, res, *, format_reply)` (mail_message.py:36).
    pub async fn _store_extra_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let format_reply: bool = p.get("format_reply", true)?;
        // Python: `super()._store_extra_fields(res, format_reply=format_reply)`
        cx.call_super(recs, args, kwargs).await?;
        if format_reply {
            // Python: the linked-sub-channel computation (`search_fetch` of
            // `discuss.channel` records by `from_message_id`) and the
            // `res.one("linkedSubChannel", ...)` / `res.many("sub_channel_last_messages", ...)`
            // / `res.one("parent_id", ...)` calls on the Store field list
            // (`mail_message.py:39-82`)
            todo!("TODO(port): mail_message.py:39 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_bus_channels(self)` (mail_message.py:84).
    pub async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _ = p.remaining();
        recs.ensure_one()?;
        // Python: `if self.channel_id: return self.channel_id._bus_channels()`
        let channel = recs.recs("channel_id").await?;
        if !channel.is_empty() {
            return Ok(Ret::Value(ret_value(
                channel.call("_bus_channels", &[], &Object::new()).await?,
                "discuss.channel._bus_channels",
            )?));
        }
        // Python: `guest = self.env["mail.guest"]._get_guest_from_context()`
        let guest = ret_records(
            recs.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
            recs,
            "mail.guest._get_guest_from_context",
        )?;
        // Python: `if self.env.user._is_public() and guest: return guest._bus_channels()`
        let is_public =
            ret_value(recs.env().user().call("_is_public", &[], &Object::new()).await?, "res.users._is_public")?;
        if is_public.is_truthy() && !guest.is_empty() {
            return Ok(Ret::Value(ret_value(
                guest.call("_bus_channels", &[], &Object::new()).await?,
                "mail.guest._bus_channels",
            )?));
        }
        // Python: `return super()._bus_channels()`
        cx.call_super(recs, args, kwargs).await
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::db_id;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = MailMessage;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["mail.message".to_string()]);
    }

    #[test]
    fn test_fields_and_methods_match_the_python_definitions() {
        let fields = MailMessage.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["call_history_ids", "channel_id"]);
        let call_history_ids = &fields[0];
        assert_eq!(call_history_ids.comodel(), Some("discuss.call.history"));
        let channel_id = &fields[1];
        assert_eq!(channel_id.comodel(), Some("discuss.channel"));
        assert_eq!(channel_id.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_channel_id"));
        let methods = MailMessage.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec!["_compute_channel_id", "_get_with_access", "_store_message_fields", "_store_extra_fields", "_bus_channels"]
        );
        let compute = methods.iter().find(|m| m.name == "_compute_channel_id").unwrap();
        assert_eq!(compute.flags.depends, vec!["model", "res_id"]);
    }

    #[tokio::test]
    async fn test_bus_channels_needs_one_record() {
        use std::sync::Arc;

        use odoo_orm::environments::Environment;
        use odoo_orm::method::MethodCtx;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;
        let mut registry = Registry::init("discuss_mail_message", Vec::new());
        let mut class = ModelClass::new("mail.message", MailMessage.meta());
        for field in MailMessage.fields() {
            let mut field = field;
            field.setup_attrs("mail.message", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("mail.message", Arc::new(class));
        let recs = Environment::null_cursor(Arc::new(registry)).model("mail.message");
        let bus_channels = MailMessage
            .methods()
            .into_iter()
            .find(|m| m.name == "_bus_channels")
            .unwrap()
            .func;
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let result = bus_channels(&recs, &[], &Object::new(), &mut cx).await;
        assert!(result.is_err(), "ensure_one on an empty recordset fails");
    }

    #[test]
    fn test_db_id_helper_rejects_new_ids() {
        // helper sanity for the message id extraction
        assert!(db_id(&Id::Db(7)).unwrap() == 7);
        assert!(db_id(&Id::New(NewId::new())).is_err());
    }
}
