//! Port of the `_store_*` methods of `ResUsers`
//! (`odoo/addons/mail/models/res_users.py`, unit mail-mdl-res_role): the
//! field lists the discuss `Store` reads on a user.
//!
//! The `res` parameter of every method is a `mail.tools.discuss.Store.FieldList`
//! in Python; the Store tool (`mail/tools/discuss.py`, mail tools unit) has no
//! Rust type yet, so the parameter is typed `Value` and the bodies stay
//! `todo!()` (same convention as `_store_follower_fields` of unit
//! mail-mdl-mail_followers). The `value=` recordset arguments of the Python
//! code travel through a dynamic call as ids (contract §13).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

method! {
    /// `_store_init_global_fields(self, res)` (res_users.py:451).
    pub async fn _store_init_global_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users.py:451 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_init_fields(self, res)` (res_users.py:478).
    pub async fn _store_init_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users.py:478 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_main_user_fields(self, res)` (res_users.py:491).
    pub async fn _store_main_user_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users.py:491 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_im_status_fields(self, res)` (res_users.py:494).
    pub async fn _store_im_status_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users.py:494 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_manual_im_status_fields(self, res)` (res_users.py:499).
    pub async fn _store_manual_im_status_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users.py:499 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_user_fields(self, res)` (res_users.py:502).
    pub async fn _store_user_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users.py:502 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_avatar_card_fields(self, res)` (res_users.py:592).
    pub async fn _store_avatar_card_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): res_users.py:592 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// An empty `res.users` recordset over a bare registry.
    fn test_users_recs() -> Records {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("res_users_store", Vec::new());
        let class = ModelClass::new("res.users", super::super::users::ResUsers.meta());
        registry.set_model("res.users", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("res.users")
    }

    /// The `MethodFn` of a registered `_store_*` method.
    fn store_fn(name: &str) -> odoo_orm::method::MethodFn {
        super::super::users::ResUsers
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    #[tokio::test]
    #[should_panic(expected = "TODO(port): res_users.py:491")]
    async fn test_store_main_user_fields_stays_a_todo() {
        let recs = test_users_recs();
        let store = store_fn("_store_main_user_fields");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = odoo_orm::method::MethodCtx::new(chain, 0);
        let _ = store(&recs, &[v!(["active"])], &Object::new(), &mut cx).await;
    }
}
