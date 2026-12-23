//! Port of `odoo/addons/mail/models/discuss/ir_attachment.py` (unit
//! mail-mdl-discuss_discuss_channel_last_interest_update): the discuss
//! extension of `ir.attachment` (`voice_ids`, the bus channels and the voice
//! metadata hooks).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{db_id, ret_records, ret_value};

/// `class IrAttachment(models.Model)` (ir_attachment.py:7): `_inherit =
/// "ir.attachment"` — a pure extension.
pub struct IrAttachment;

impl ModelDef for IrAttachment {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.attachment"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // voice_ids = fields.One2many("discuss.voice.metadata", "attachment_id")
            FieldDef::one2many("voice_ids", "discuss.voice.metadata", "attachment_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // def _bus_channels(self) (ir_attachment.py:12)
            Method::new("_bus_channels", _bus_channels),
            // def _store_attachment_fields(self, res, **kwargs) (line 21)
            Method::new("_store_attachment_fields", _store_attachment_fields),
            // def _post_add_create(self, **kwargs) (line 27)
            Method::new("_post_add_create", _post_add_create),
            // def _set_voice_metadata(self) (line 32)
            Method::new("_set_voice_metadata", _set_voice_metadata),
        ]
    }
}

method! {
    /// `_bus_channels(self)` (ir_attachment.py:12).
    pub async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _ = p.remaining();
        recs.ensure_one()?;
        // Python: `if self.res_model == "discuss.channel" and self.res_id:`
        let res_model = recs.get("res_model").await?;
        let res_id = recs.get("res_id").await?;
        if res_model == v!("discuss.channel") && res_id.is_truthy() {
            let channel = recs
                .model("discuss.channel")
                .browse(res_id.to_i64().map_or_else(Vec::new, |id| vec![id]));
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
        // Python: `if self.env.user._is_public() and guest:`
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

method! {
    /// `_store_attachment_fields(self, res, **kwargs)` (ir_attachment.py:21).
    pub async fn _store_attachment_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _ = p.remaining();
        // Python: `super()._store_attachment_fields(res, **kwargs)`
        cx.call_super(recs, args, kwargs).await?;
        // sudo: discuss.voice.metadata - checking the existence of voice metadata for accessible
        // attachments is fine
        // Python: `res.many("voice_ids", [], sudo=True)`
        todo!("TODO(port): ir_attachment.py:25 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_post_add_create(self, **kwargs)` (ir_attachment.py:27).
    pub async fn _post_add_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _ = p.remaining();
        // Python: `super()._post_add_create(**kwargs)`
        cx.call_super(recs, args, kwargs).await?;
        // Python: `if kwargs.get('voice'): self._set_voice_metadata()`
        if kwargs.get("voice").is_some_and(Value::is_truthy) {
            recs.call("_set_voice_metadata", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_voice_metadata(self)` (ir_attachment.py:32).
    pub async fn _set_voice_metadata(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.env["discuss.voice.metadata"].create([{"attachment_id": att.id} for att in self])`
        let mut vals_list: Vec<Object> = Vec::with_capacity(recs.len());
        for att in recs.iter() {
            let mut vals = Object::new();
            vals.insert("attachment_id".to_string(), Value::Int(db_id(&att.id()?)?));
            vals_list.push(vals);
        }
        recs.model("discuss.voice.metadata").create(vals_list).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = IrAttachment;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.attachment".to_string()]);
    }

    #[test]
    fn test_fields_and_methods_match_the_python_definitions() {
        let fields = IrAttachment.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["voice_ids"]);
        let voice_ids = &fields[0];
        assert_eq!(voice_ids.comodel(), Some("discuss.voice.metadata"));
        let methods = IrAttachment.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_bus_channels", "_store_attachment_fields", "_post_add_create", "_set_voice_metadata"]);
    }

    #[tokio::test]
    async fn test_bus_channels_needs_one_record() {
        use std::sync::Arc;

        use odoo_orm::environments::Environment;
        use odoo_orm::method::MethodCtx;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;
        let mut registry = Registry::init("discuss_ir_attachment", Vec::new());
        let mut class = ModelClass::new("ir.attachment", IrAttachment.meta());
        for field in IrAttachment.fields() {
            let mut field = field;
            field.setup_attrs("ir.attachment", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("ir.attachment", Arc::new(class));
        let recs = Environment::null_cursor(Arc::new(registry)).model("ir.attachment");
        let bus_channels = IrAttachment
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
}
