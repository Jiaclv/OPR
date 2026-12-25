//! Port of `odoo/addons/mail/controllers/mailbox.py` (unit
//! mail-ctl-attachment): `class MailboxController(WebclientController)` — the
//! message bookmarks and their store handlers.
//!
//! The Python class extends `WebclientController` (webclient.py, unit
//! mail-ctl-thread): `_get_message_with_access` is a call seam, and the
//! store handlers register through the ported `tools/store_handler`
//! registry (see the status file for the registration seam).

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::records::Records;

use crate::tools::discuss::fields::{FieldItem, Fields};
use crate::tools::discuss::Store;

/// The command triple of the `odoo.fields.Command` helpers (`Command.link(id)`
/// = `(LINK, id, 0)`, `Command.unlink(id)` = `(UNLINK, id, 0)`).
fn command_value(command: Command, id: i64) -> Value {
    Value::from_vec([Value::Int(command.code()), Value::Int(id), Value::Int(0)])
}

/// `MailboxController._update_bookmark(cls, store, message_id, bookmarked)`
/// (mailbox.py:13).
pub async fn _update_bookmark(
    env: &Environment,
    store: &Store,
    message_id: &Value,
    bookmarked: bool,
) -> OdooResult<()> {
    let mut bookmark_messages = env.model("mail.message");
    // `if message := cls._get_message_with_access(message_id, mode="read"):`
    if let Some(message) = _get_message_with_access(env, message_id, "read").await? {
        let partner_id = env.user().get("partner_id").await?.to_i64().unwrap_or_default();
        let command =
            command_value(if bookmarked { Command::Link } else { Command::Unlink }, partner_id);
        // sudo: mail.message - users can bookmark messages they can read
        message.sudo(true).set("bookmarked_partner_ids", Value::from_vec([command])).await?;
        bookmark_messages = bookmark_messages.union_one(&message)?;
    }
    _send_bookmark_update(env, store, &bookmark_messages).await
}

/// `WebclientController._get_message_with_access(self, message_id, *,
/// mode="read", **kwargs)` — the inherited helper of `webclient.py` (unit
/// mail-ctl-thread), the message recordset the current persona may read.
pub async fn _get_message_with_access(
    _env: &Environment,
    _message_id: &Value,
    _mode: &str,
) -> OdooResult<Option<Records>> {
    todo!("TODO(port): mailbox.py:15 uses webclient.py:_get_message_with_access (unit mail-ctl-thread)")
}

/// `MailboxController._send_bookmark_update(cls, store, messages)`
/// (mailbox.py:23).
pub async fn _send_bookmark_update(
    env: &Environment,
    store: &Store,
    messages: &Records,
) -> OdooResult<()> {
    if messages.is_empty() {
        return Ok(());
    }
    let bus_store = Store::new(Some(&env.user()), None, None, None).await?;
    let fields = Fields::List(vec![FieldItem::Name("is_bookmarked".to_string())]);
    for cur_store in [store, &bus_store] {
        cur_store.add(Some(messages), fields.clone(), false, None, false).await?;
    }
    Ok(())
}

/// `MailboxController.store_add_bookmark(self, store, message_id)`
/// (mailbox.py:31) (`@store_handler("add_bookmark", readonly=False)`).
pub async fn store_add_bookmark(
    env: &Environment,
    store: &Store,
    message_id: &Value,
) -> OdooResult<()> {
    _update_bookmark(env, store, message_id, true).await
}

/// `MailboxController.store_remove_bookmark(self, store, message_id)`
/// (mailbox.py:35) (`@store_handler("remove_bookmark", readonly=False)`).
pub async fn store_remove_bookmark(
    env: &Environment,
    store: &Store,
    message_id: &Value,
) -> OdooResult<()> {
    _update_bookmark(env, store, message_id, false).await
}

/// `MailboxController.store_remove_all_bookmarks(self, store)` (mailbox.py:39)
/// (`@store_handler("remove_all_bookmarks", readonly=False)`).
pub async fn store_remove_all_bookmarks(env: &Environment, store: &Store) -> OdooResult<()> {
    // sudo: mail.message - users can remove their bookmarks
    let messages_su = env
        .model("mail.message")
        .sudo(true)
        .search_fetch(&v!([v!(["is_bookmarked", "=", true])]), None, 0, None, None)
        .await?;
    let partner_id = env.user().get("partner_id").await?.to_i64().unwrap_or_default();
    let command = command_value(Command::Unlink, partner_id);
    messages_su.set("bookmarked_partner_ids", Value::from_vec([command])).await?;
    _send_bookmark_update(env, store, &messages_su).await
}

/// The `@store_handler` registrations of the class body (mailbox.py:30, 34,
/// 38): Python registers through the `StoreHandlerMethod.__set_name__` hook
/// at import; the port keeps the registrations for the integrator to run once
/// at startup, on the registry of `tools/store_handler`:
///
/// ```text
/// registry.add("add_bookmark", "store_add_bookmark", audience="internal", readonly=False)
/// registry.add("remove_bookmark", "store_remove_bookmark", audience="internal", readonly=False)
/// registry.add("remove_all_bookmarks", "store_remove_all_bookmarks", audience="internal", readonly=False)
/// ```
///
/// The unit crate does not compile `tools/store_handler` (the `tools.rs`
/// aggregator belongs to the integrator), so the registration itself is a
/// `todo!` seam (see the status file).
#[allow(dead_code, unused_variables)]
pub fn register_store_handlers() -> OdooResult<()> {
    todo!(
        "TODO(port): mailbox.py:30/34/38 registers the store handlers on \
         mail.tools.store_handler.store_handler_registry (present in the real crate; \
         unit mail-tls-store_handler)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command triples of the bookmarks: `Command.link(id)` and
    /// `Command.unlink(id)` as the Python builds them.
    #[test]
    fn command_triples() {
        assert_eq!(command_value(Command::Link, 7), v!([4, 7, 0]));
        assert_eq!(command_value(Command::Unlink, 7), v!([3, 7, 0]));
        // the codes of the odoo fields commands
        assert_eq!(Command::Link.code(), 4);
        assert_eq!(Command::Unlink.code(), 3);
    }
}
