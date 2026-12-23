//! Port of `odoo/addons/mail/models/discuss/bus.py` (unit mail-mdl-res_role):
//! the mail extension of `bus.bus`.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class BusBus(models.Model)` (discuss/bus.py:9): `_inherit = "bus.bus"`.
pub struct BusBus;

impl ModelDef for BusBus {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["bus.bus"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_prepare_payload", _prepare_payload)]
    }
}

method! {
    /// `_prepare_payload(self, payload)` (discuss/bus.py:12): compute and
    /// return the final payload for a bus notification. This method is called
    /// just before sending the notification, allowing deferred computation.
    /// Return the `SKIP_NOTIFICATION` sentinel to cancel the creation of the
    /// notification.
    ///
    /// Python: `if isinstance(payload, Store): if not payload._auto_send: return
    /// SKIP_NOTIFICATION; return payload.as_dict() or SKIP_NOTIFICATION; return
    /// super()._prepare_payload(payload)` — a `Store` instance cannot be
    /// recognized from a `Value` while the `mail.tools.discuss.Store` tool
    /// (mail tools unit) is not ported, so every payload falls through to the
    /// base implementation.
    pub async fn _prepare_payload(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _payload: Value = p.get("payload", Value::Null)?;
        p.done()?;
        // TODO(port): bus.py:13 uses mail.tools.discuss.Store (mail tools unit);
        // when it lands, a Store payload returns `SKIP_NOTIFICATION` when its
        // `_auto_send` is falsy, else `payload.as_dict() or SKIP_NOTIFICATION`
        // (the sentinel itself lives in the bus unit's `bus.py`).
        cx.call_super(recs, args, kwargs).await
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_extends_bus_bus() {
        let def = BusBus;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_inherit = "bus.bus"` without `_name`: a pure extension
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["bus.bus".to_string()]);
        assert!(!meta.abstract_);
        assert!(def.fields().is_empty());
        let methods = BusBus.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_prepare_payload"]);
    }
}
