//! Port of `odoo/addons/mail/models/ir_http.py` (unit mail-mdl-fetchmail):
//! the `ir.http` abstract extension completing `session_info` with the
//! current user (partner or guest) data.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Ret};
use odoo_orm::prelude::*;

/// `class IrHttp(models.AbstractModel)` (ir_http.py:8): a pure extension of
/// `ir.http`.
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.http"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("session_info", session_info)]
    }
}

odoo_orm::method! {
    /// `session_info(self)` (ir_http.py:11): override to add the current user
    /// data (partner or guest) if applicable.
    pub(super) async fn session_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let mut result = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(result) => result
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("ir.http.session_info did not return a dict"))?,
            _ => return Err(OdooError::internal("ir.http.session_info did not return a dict")),
        };
        // Python builds `Store()` (mail.tools.discuss) and feeds it with
        // `user.sudo(False)._store_init_global_fields`, then puts
        // `store.as_dict()` under "storeData"; the `cids` cookie filtering of
        // the allowed companies goes through `odoo.http.request.cookies`.
        // The discuss `Store` is not ported and the HTTP request object is
        // not reachable from model code yet.
        let _ = &mut result;
        let _user = recs.env().user();
        todo!(
            "TODO(port): ir_http.py:14 uses mail.tools.discuss.Store (not ported) and \
             odoo.http.request (cookies/session)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_registration() {
        let meta = IrHttp.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.http".to_string()]);
        let methods = IrHttp.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["session_info"]);
    }
}
