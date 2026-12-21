//! Port of `odoo/addons/web/models/res_partner.py` (unit web-extensions).
//!
//! The Python file builds vCards with the third-party `vobject` module and
//! adapts it through `Proxy`/`ProxyAttr`/`ProxyFunc` facades
//! (`VBaseProxy`, `VCardContentsProxy`, `VComponentProxy`): those classes are
//! Python-specific proxy machinery for a library with no Rust equivalent and
//! are dropped (see the status file); the model methods that need `vobject`
//! keep their signature and `todo!()`.

use std::sync::Arc;

// no `use odoo::prelude::*;` here: the file only declares `todo!()` bodies
// (third-party `vobject`), and the unused import would warn
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `res.partner` extension (`models.Model`, `_inherit = 'res.partner'`).
pub struct ResPartner;

impl ModelDef for ResPartner {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.partner"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_build_vcard", _build_vcard).private(),
            Method::new("_get_vcard_file", _get_vcard_file).private(),
        ]
    }
}

odoo_orm::method! {
    /// `_build_vcard(self)` (res_partner.py:43): build the partner's vCard;
    /// returns a `vobject.vCard` object (or `False` when `vobject` is not
    /// installed). The `vobject` Python module has no Rust equivalent (third
    /// party), so the body is not ported yet.
    async fn _build_vcard(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        todo!("TODO(port): res_partner.py:43 builds a vobject.vCard (third-party `vobject` library)")
    }
}

odoo_orm::method! {
    /// `_get_vcard_file(self)` (res_partner.py:91): the serialized vCard as
    /// bytes, or `False` when there is none.
    async fn _get_vcard_file(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        todo!("TODO(port): res_partner.py:91 serializes a vobject.vCard (third-party `vobject` library)")
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResPartner)]
}
