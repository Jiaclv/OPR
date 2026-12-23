//! The Store-driven methods of `discuss.channel` (discuss_channel.py:1674,
//! 1677-1783, 1913-1915, 2074-2079): `_store_target`,
//! `_store_rtc_update_fields`, `_store_channel_fields`,
//! `open_chat_window_action`, `_store_message_update_extra_fields` and
//! `_store_open_chat_window_fields`.
//!
//! These methods build the field lists of
//! `odoo/addons/mail/tools/discuss.py::Store`, which has no Rust port yet:
//! their bodies are `todo!()` and their shape is kept (the parameters travel
//! through `Params` like any other method), like the ported `mail.thread`
//! store methods (`mail_thread_5/store.rs`).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::db_id;

method! {
    /// `_store_target(self)` (discuss_channel.py:1674): the `(target, key)`
    /// pair the Store keeps for the channel. Python returns `(self, None)`;
    /// the recordset travels as its id (`False` when empty), like every
    /// recordset inside a tuple (contract §14).
    pub async fn _store_target(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let target = match recs.ids().first() {
            Some(id) => Value::Int(db_id(id)?),
            None => Value::Bool(false),
        };
        Ok(Ret::Value(v!([target, null])))
    }
}

method! {
    /// `_store_rtc_update_fields(self, res, *, added=None, removed=None)`
    /// (discuss_channel.py:1677): the ADD/DELETE updates of the rtc session
    /// members in a Store field list.
    pub async fn _store_rtc_update_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _added: Value = p.get("added", Value::Null)?;
        let _removed: Value = p.get("removed", Value::Null)?;
        p.done()?;
        // Python: `res.many("rtc_session_ids", "_store_rtc_session_fields",
        //          mode="ADD", value=added)` and
        //          `res.many("rtc_session_ids", [], mode="DELETE", value=removed)`
        todo!("TODO(port): discuss_channel.py:1679 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

method! {
    /// `_store_channel_fields(self, res)` (discuss_channel.py:1683): the
    /// field extractors of the channel header data.
    pub async fn _store_channel_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: the `res.attr` / `res.one` / `res.many` calls of
        // discuss_channel.py:1687-1783 — the members/prefetch logic, the
        // avatar and category fields, the meeting flags and the
        // is_for_current_user branch (bus last id, self member data).
        todo!("TODO(port): discuss_channel.py:1687 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

method! {
    /// `open_chat_window_action(self)` (discuss_channel.py:1913): return an
    /// action the web client can use to open this channel.
    pub async fn open_chat_window_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `Store().add(self, "_store_open_chat_window_fields").get_client_action()`
        todo!("TODO(port): discuss_channel.py:1915 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

method! {
    /// `_store_message_update_extra_fields(self, res)`
    /// (discuss_channel.py:2074): the extra fields of a message update on a
    /// channel (the parent thread link).
    pub async fn _store_message_update_extra_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.one("parent_id", "_store_message_fields")`
        todo!("TODO(port): discuss_channel.py:2075 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

method! {
    /// `_store_open_chat_window_fields(self, res)` (discuss_channel.py:2077):
    /// the channel fields plus the `open_chat_window` flag.
    pub async fn _store_open_chat_window_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `self._store_channel_fields(res); res.attr("open_chat_window", True)`
        todo!("TODO(port): discuss_channel.py:2078 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}
