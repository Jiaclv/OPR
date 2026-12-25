//! Port of `odoo/addons/portal/controllers/message_reaction.py` (unit
//! portal-ctl-mail).
//!
//! The `PortalMessageReactionController` override: the author of a reaction
//! posted through the portal can be the portal partner resolved from the
//! thread's `pid` / `hash` / `token` parameters.
//!
//! STATUS: partial — the `super()` target lives in the mail addon's
//! controllers (unit `mail-controllers`) and `get_portal_partner` in unit
//! `portal-tls-utils`; both seams are `todo!()`s. This file has no `@route`
//! of its own.

use odoo::prelude::*;
use odoo_orm::records::Records;

/// `_get_reaction_author(message, **kwargs)` (message_reaction.py:9): the
/// (partner, guest) pair the reaction is posted as. When the super pair has
/// no partner and the message is attached to a record, the portal partner of
/// the thread (resolved through `hash` / `pid` / `token`) replaces the guest.
pub(crate) async fn _get_reaction_author(
    message: &Records,
    kwargs: &Object,
) -> OdooResult<(Records, Records)> {
    let _ = (message, kwargs);
    todo!(
        "TODO(port): message_reaction.py:10 uses \
         mail.controllers.message_reaction.MessageReactionController.\
         _get_reaction_author (unit mail-controllers) and \
         odoo.addons.portal.utils.get_portal_partner (unit portal-tls-utils)"
    )
}
