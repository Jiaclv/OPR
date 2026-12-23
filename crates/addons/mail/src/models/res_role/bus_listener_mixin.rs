//! Port of `odoo/addons/mail/models/discuss/bus_listener_mixin.py` (unit
//! mail-mdl-res_role): the mail extension of `bus.listener.mixin`.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class BusListenerMixin(models.AbstractModel)` (discuss/bus_listener_mixin.py:11):
/// `_inherit = "bus.listener.mixin"`.
pub struct BusListenerMixin;

impl ModelDef for BusListenerMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["bus.listener.mixin"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_bus_send_transient_message", _bus_send_transient_message)]
    }
}

method! {
    /// `_bus_send_transient_message(self, channel, content)`
    /// (discuss/bus_listener_mixin.py:14): posts a fake message in the given
    /// ``channel``, only visible for ``self`` listeners.
    ///
    /// Python:
    ///
    /// ```python
    /// message_id = _select_nextval(self.env.cr, "mail_message_id_seq")[0]
    /// store = Store(bus_channel=self)
    /// store.add_model_values("mail.message", lambda res: (...))
    /// store.add(channel, lambda res: (...), as_thread=True)
    /// ```
    pub async fn _bus_send_transient_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _channel: Value = p.get("channel", Value::Null)?;
        let _content: Value = p.get("content", Value::Null)?;
        p.done()?;
        // TODO(port): bus_listener_mixin.py:17 uses mail.tools.discuss.Store (mail
        // tools unit); the message id itself comes from
        // `_select_nextval(self.env.cr, "mail_message_id_seq")[0]` (base ir_sequence unit)
        todo!("TODO(port): bus_listener_mixin.py:17 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_extends_bus_listener_mixin() {
        let def = BusListenerMixin;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_inherit = "bus.listener.mixin"` without `_name`: a pure extension
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["bus.listener.mixin".to_string()]);
        let methods = BusListenerMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_bus_send_transient_message"]);
    }
}
