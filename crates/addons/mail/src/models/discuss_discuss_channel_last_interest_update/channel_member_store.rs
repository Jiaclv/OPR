//! Port of the Store hooks of `discuss.channel.member`
//! (`odoo/addons/mail/models/discuss/discuss_channel_member.py` lines 349-538,
//! unit mail-mdl-discuss_discuss_channel_last_interest_update):
//! `_sync_field_names`, `_store_sync_extra_fields` and the `_store_*`
//! field-list builders.
//!
//! These methods build the field list of
//! `odoo/addons/mail/tools/discuss.py::Store`, which has no Rust port yet:
//! their bodies are `todo!()` and their docstrings/shape are kept (the `res`
//! parameter travels through `Params` like any other method, typed `Value`
//! until the Store tool lands).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

method! {
    /// `_sync_field_names(self, res)` (discuss_channel_member.py:349).
    pub async fn _sync_field_names(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `super()._sync_field_names(res)`
        cx.call_super(recs, args, kwargs).await?;
        // Python: the `res["channel_id", None].attr(...)` / `res[None].extend(...)` /
        // `res[None].one(...)` calls on the Store field list
        // (`discuss_channel_member.py:352-359`)
        todo!("TODO(port): discuss_channel_member.py:352 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_sync_extra_fields(self, res)` (discuss_channel_member.py:361).
    pub async fn _store_sync_extra_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `super()._store_sync_extra_fields(res)`
        cx.call_super(recs, args, kwargs).await?;
        // Python: `self._store_identifying_fields(res)`, the
        // `message_unread_counter_bus_id` attr and the `is_pinned` channel one
        // (`discuss_channel_member.py:363-368`)
        todo!("TODO(port): discuss_channel_member.py:363 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_avatar_card_fields(self, res)` (discuss_channel_member.py:472).
    pub async fn _store_avatar_card_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.attr("channel_id"); self._store_persona(res, partner_fields=..., guest_fields=...)`
        todo!("TODO(port): discuss_channel_member.py:472 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_guest_dynamic_fields(self, res)` (discuss_channel_member.py:488):
    /// the body of the Python method is `pass`.
    pub async fn _store_guest_dynamic_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_store_partner_dynamic_fields(self, res)` (discuss_channel_member.py:491):
    /// the body of the Python method is `pass`.
    pub async fn _store_partner_dynamic_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_store_persona_default_fields(self, res)` (discuss_channel_member.py:494).
    pub async fn _store_persona_default_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.attr("channel_id"); self._store_persona(res, partner_fields=..., guest_fields=...)`
        todo!("TODO(port): discuss_channel_member.py:494 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_identifying_fields(self, res)` (discuss_channel_member.py:508).
    pub async fn _store_identifying_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.attr("channel_id"); self._store_persona(res, partner_fields=[], guest_fields=[])`
        todo!("TODO(port): discuss_channel_member.py:508 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_persona(self, res, *, partner_fields, guest_fields)`
    /// (discuss_channel_member.py:512).
    pub async fn _store_persona(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        let _partner_fields: Value = p.get("partner_fields", Value::Null)?;
        let _guest_fields: Value = p.get("guest_fields", Value::Null)?;
        p.done()?;
        // Python: the two `res.one("partner_id" / "guest_id", ..., dynamic_fields=...,
        // predicate=..., sudo=True)` calls on the Store field list
        todo!("TODO(port): discuss_channel_member.py:512 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_seen_fields(self, res)` (discuss_channel_member.py:530).
    pub async fn _store_seen_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.attr("seen_message_id"); self._store_avatar_card_fields(res)`
        todo!("TODO(port): discuss_channel_member.py:530 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_member_fields(self, res)` (discuss_channel_member.py:534).
    pub async fn _store_member_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // sudo: discuss.channel.member - reading channel ownership related to a member is acceptable
        // Python: `res.attr("channel_role", sudo=True); res.extend([...]);
        //          self._store_persona_default_fields(res)`
        todo!("TODO(port): discuss_channel_member.py:534 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}
