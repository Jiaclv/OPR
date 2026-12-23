//! The Store-driven methods of `mail.thread` (`mail_thread.py:5108-5117` and
//! `:5324-5449`): `message_get_followers`, `_store_message_followers_fields`,
//! `_store_thread_fields` and `_store_target`.
//!
//! The `_store_*` methods build the field list of
//! `odoo/addons/mail/tools/discuss.py::Store`, which has no Rust port yet:
//! their bodies are `todo!()` and their docstrings/shape are kept (the
//! parameters travel through `Params` like any other method), like the ported
//! `mail.message` store methods.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::db_id;

method! {
    /// `message_get_followers(self, after=None, limit=100,
    /// filter_recipients=False)` (mail_thread.py:5108), `@api.readonly`.
    pub async fn message_get_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _after: Option<Value> = p.opt("after")?;
        let _limit: i64 = p.get("limit", 100)?;
        let _filter_recipients: bool = p.get("filter_recipients", false)?;
        p.done()?;
        // Python: `Store().add(self, "_store_message_followers_fields",
        //          fields_params={"after": after, "limit": limit,
        //          "filter_recipients": filter_recipients}, as_thread=True)`
        todo!("TODO(port): mail_thread.py:5110 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

method! {
    /// `_store_message_followers_fields(self, res, after=None, limit=100,
    /// filter_recipients=False, reset=False)` (mail_thread.py:5117).
    pub async fn _store_message_followers_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _after: Option<Value> = p.opt("after")?;
        let _limit: i64 = p.get("limit", 100)?;
        let _filter_recipients: bool = p.get("filter_recipients", false)?;
        let _reset: bool = p.get("reset", false)?;
        p.done()?;
        // Python: `res.many("recipients" if filter_recipients else "followers",
        //          "_store_follower_fields", value=followers_by_thread,
        //          mode="REPLACE" if reset else "ADD")` on the Store field list
        todo!("TODO(port): mail_thread.py:5138 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

method! {
    /// `_store_thread_fields(self, res, *, request_list, **kwargs)`
    /// (mail_thread.py:5324): the field extractors of the thread data.
    pub async fn _store_thread_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _request_list: Value = p.get("request_list", Value::Null)?;
        let _ = p.remaining();
        p.done()?;
        // Python: the `res.attr` / `res.one` / `res.many` / `res.append` calls
        // on the Store field list (mail_thread.py:5325-5435): access rights,
        // activities, attachments, contact fields, default subject, follower
        // and recipient counts, display name, pinned messages, scheduled
        // messages and suggested recipients.
        todo!("TODO(port): mail_thread.py:5325 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

method! {
    /// `_store_target(self)` (mail_thread.py:5449): the `(target, key)` pair
    /// the Store keeps for the thread. The recordset travels as its id in the
    /// pair (`False` when empty), like every recordset inside a tuple
    /// (contract §14).
    pub async fn _store_target(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let target = match recs.ids().first() {
            Some(id) => Value::Int(db_id(id)?),
            None => Value::Bool(false),
        };
        Ok(Ret::Value(v!([target, "thread"])))
    }
}
