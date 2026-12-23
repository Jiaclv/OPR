//! Port of the Store/notification methods of `mail.message`
//! (`odoo/addons/mail/models/mail_message.py`, unit mail-mdl-mail_message_2):
//! the `_store_*` field-list builders (lines 1138-1473) and
//! `_notify_message_notification_update` (line 1475) / `_bus_channels`
//! (line 1505).
//!
//! The `_store_*` methods build the field list of
//! `odoo/addons/mail/tools/discuss.py::Store`, which has no Rust port yet:
//! their bodies are `todo!()` and their docstrings/shape are kept (the
//! parameters travel through `Params` like any other method).

use odoo::prelude::*;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{records_ids_eq, ret_value};

odoo_orm::method! {
    /// `_store_reaction_group_fields(self, res, *, content=None)`
    /// (mail_message.py:1138): Build field list to group reactions by content
    /// for each message.
    ///
    /// This is an optimization to avoid sending all reactions individually,
    /// which does not scale. The group is described by the model
    /// MessageReactions in the JS side, and it is linked through the field
    /// reactions of the message model.
    ///
    /// When content is empty, all reactions are included. When content is
    /// given, only the reactions matching this content are included. This is
    /// useful to avoid re-sending all groups in flows where only one group is
    /// impacted, like when adding or removing a reaction.
    pub(crate) async fn _store_reaction_group_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", null)?;
        let _content: Option<Value> = p.opt("content")?;
        p.done()?;
        // Python: `res.many("reactions", ...)` / `res.many("reaction_ids", ...)`
        // on the `mail.tools.discuss.Store` field list.
        todo!("TODO(port): mail_message.py:1138 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_store_message_fields(self, res, *, format_reply=True,
    /// chatter_fields=False, inbox_fields=False, followers=None)`
    /// (mail_message.py:1208).
    ///
    /// :param format_reply: if True, also get data about the parent message if it exists.
    ///     Only makes sense for discuss channel.
    /// :param inbox_fields: if True, also add inbox fields: followers of the current target for
    ///     each thread of each message as well as module icon and priority fields.
    ///     Only applicable if ``res.target`` is a specific user.
    /// :param chatter_fields: forwarded to _store_attachment_fields
    /// :param followers: if given, use this pre-computed list of followers instead of fetching
    ///     them. It lessen query count in some optimized use cases.
    ///     Only applicable if ``inbox_fields`` is True.
    pub(crate) async fn _store_message_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", null)?;
        let _format_reply: bool = p.get("format_reply", true)?;
        let _chatter_fields: Value = p.get("chatter_fields", Value::Bool(false))?;
        let _inbox_fields: Value = p.get("inbox_fields", Value::Bool(false))?;
        let _followers: Option<Value> = p.opt("followers")?;
        p.done()?;
        // Python: the `res.many` / `res.one` / `res.attr` / `res.extend`
        // calls on the Store field list (mail_message.py:1232-1416).
        todo!("TODO(port): mail_message.py:1208 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_store_message_link_previews_fields(self, res)` (mail_message.py:1418).
    pub(crate) async fn _store_message_link_previews_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", null)?;
        p.done()?;
        todo!("TODO(port): mail_message.py:1418 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_store_author_dynamic_fields(self, res)` (mail_message.py:1431).
    pub(crate) async fn _store_author_dynamic_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", null)?;
        p.done()?;
        todo!("TODO(port): mail_message.py:1431 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_store_partner_name_dynamic_fields(self, res)` (mail_message.py:1434).
    pub(crate) async fn _store_partner_name_dynamic_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", null)?;
        p.done()?;
        todo!("TODO(port): mail_message.py:1434 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_store_attachment_dynamic_fields(self, attachment_res)` (mail_message.py:1437).
    pub(crate) async fn _store_attachment_dynamic_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _attachment_res: Value = p.get("attachment_res", null)?;
        p.done()?;
        todo!("TODO(port): mail_message.py:1437 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_store_linked_messages_fields(self, res)` (mail_message.py:1441):
    /// Add the messages that are referenced by the current message's body to the given store.
    /// This method should only return message data that are not sensitive to be broadcasted to
    /// other users, as it doesn't check res.target by simplicity and the target might not
    /// necessarily have permission to read the linked messages.
    pub(crate) async fn _store_linked_messages_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", null)?;
        p.done()?;
        todo!("TODO(port): mail_message.py:1441 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_store_extra_fields(self, res, *, format_reply)` (mail_message.py:1457):
    /// an extension point — the body of the Python method is `pass`.
    pub(crate) async fn _store_extra_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", null)?;
        let _format_reply: bool = p.get("format_reply", true)?;
        p.done()?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_store_notification_fields(self, res)` (mail_message.py:1460):
    /// Returns the current messages and their corresponding notifications in
    /// the format expected by the web client.
    ///
    /// Notifications hold the information about each recipient of a message: if
    /// the message was successfully sent or if an exception or bounce occurred.
    pub(crate) async fn _store_notification_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", null)?;
        p.done()?;
        todo!("TODO(port): mail_message.py:1460 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_notify_message_notification_update(self)` (mail_message.py:1475):
    /// Send bus notifications to update status of notifications in the web
    /// client. Purpose is to send the updated status per author.
    pub(crate) async fn _notify_message_notification_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut messages = recs.env().model("mail.message");
        let record_by_message = super::tools::record_by_message_impl(recs).await?;
        for message in recs.iter() {
            // Check if user has access to the record before displaying a notification about it.
            // In case the user switches from one company to another, it might happen that they don't
            // have access to the record related to the notification. In this case, we skip it.
            // YTI FIXME: check allowed_company_ids if necessary
            // (mail_message.py:1481-1484)
            let record = record_by_message
                .iter()
                .find(|(key, _)| records_ids_eq(key, &message))
                .map(|(_, record)| record.clone());
            let Some(record) = record else { continue };
            let accessible = match async {
                let allowed = record.has_access("read").await?;
                if !allowed {
                    return Ok(false);
                }
                // `_dummy = record.display_name  # access anything to make sure record exists`
                record.get("display_name").await?;
                Ok::<bool, OdooError>(true)
            }
            .await
            {
                Ok(accessible) => accessible,
                // Python: `except MissingError: continue` — record has been
                // removed from db without cascading notif -> avoid crash at least
                Err(OdooError::MissingError(_)) => continue,
                Err(err) => return Err(err),
            };
            if accessible {
                messages = messages.concat_one(&message.clone())?;
            }
        }
        // Python: `messages_per_partner = defaultdict(lambda: self.env['mail.message'])`
        let mut messages_per_partner: Vec<(Records, Records)> = Vec::new();
        let is_public = ret_value(
            recs.env().user().call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();
        for message in messages.iter() {
            if !is_public {
                let partner = recs.env().user().recs("partner_id").await?;
                push_message_per_partner(&mut messages_per_partner, &partner, &message.clone())?;
            }
            let author_id = message.recs("author_id").await?;
            if !author_id.is_empty() {
                let users = author_id.with_context(vals! {"active_test": false}).recs("user_ids").await?;
                let mut all_public = true;
                for user in users.iter() {
                    let user_is_public =
                        ret_value(user.call("_is_public", &[], &Object::new()).await?, "res.users._is_public")?.is_truthy();
                    if !user_is_public {
                        all_public = false;
                        break;
                    }
                }
                // Python: `not any(user._is_public() for user in ...)`
                if !all_public {
                    push_message_per_partner(&mut messages_per_partner, &author_id, &message.clone())?;
                }
            }
        }
        for (partner, _partner_messages) in &messages_per_partner {
            // `if user := partner.main_user_id:` — the main user of the partner
            let user = partner.recs("main_user_id").await?;
            if user.is_empty() {
                continue;
            }
            // Python: `store = Store(bus_channel=user)
            //          user_messages = _partner_messages.with_user(user)._filtered_access('read')
            //          store.add(user_messages, "_store_notification_fields")`
            todo!("TODO(port): mail_message.py:1501 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
        }
        Ok(Ret::None)
    }
}

/// `messages_per_partner[partner] |= message`: the message joins the
/// partner's list (a fresh list on the first message, like the
/// `defaultdict(lambda: self.env['mail.message'])` of the Python code).
fn push_message_per_partner(messages_per_partner: &mut Vec<(Records, Records)>, partner: &Records, message: &Records) -> OdooResult<()> {
    match messages_per_partner.iter_mut().find(|(key, _)| records_ids_eq(key, partner)) {
        Some((_, messages)) => *messages = messages.union_one(message)?,
        None => messages_per_partner.push((partner.clone(), message.clone())),
    }
    Ok(())
}

odoo_orm::method! {
    /// `_bus_channels(self)` (mail_message.py:1505).
    pub(crate) async fn _bus_channels(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.env.user._bus_channels()`
        Ok(Ret::Value(ret_value(
            recs.env().user().call("_bus_channels", &[], &Object::new()).await?,
            "res.users._bus_channels",
        )?))
    }
}
