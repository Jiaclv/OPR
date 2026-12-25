//! Port of `odoo/addons/mail/controllers: attachment.py (351),
//! google_translate.py (94), guest.py (19), home.py (13), im_status.py (17),
//! link_preview.py (33), mail.py (464), mailbox.py (45),
//! message_reaction.py (31), messaging_menu.py (120), poll.py (115),
//! store.py (36)` (unit mail-ctl-attachment).
//!
//! One Python file = one submodule of this directory (`attachment/`), with
//! the routes of every file in the Python file order (the order of the unit
//! table) collected by [`defs`].
//!
//! The Python controllers extend each other (`AttachmentController
//! (ThreadController)`, `MailboxController(WebclientController)`, ...): the
//! port's controllers are free functions plus `Route` data, so the inherited
//! helpers of `thread.py` / `webclient.py` (unit mail-ctl-thread) are call
//! seams listed in the status file, and `web.icons.ICONS` is a seam for the
//! web port.

#[path = "attachment/shared.rs"]
pub mod shared;
#[path = "attachment/attachment.rs"]
pub mod attachment;
#[path = "attachment/google_translate.rs"]
pub mod google_translate;
#[path = "attachment/guest.rs"]
pub mod guest;
#[path = "attachment/home.rs"]
pub mod home;
#[path = "attachment/im_status.rs"]
pub mod im_status;
#[path = "attachment/link_preview.rs"]
pub mod link_preview;
#[path = "attachment/mail.rs"]
pub mod mail;
#[path = "attachment/mailbox.rs"]
pub mod mailbox;
#[path = "attachment/message_reaction.rs"]
pub mod message_reaction;
#[path = "attachment/messaging_menu.rs"]
pub mod messaging_menu;
#[path = "attachment/poll.rs"]
pub mod poll;
#[path = "attachment/store.rs"]
pub mod store;

/// Every route of the unit, in the Python file order (the order of the unit
/// table), the methods of each file in their decorator order.
pub fn defs() -> Vec<odoo_http::routing_map::Route> {
    let mut routes = Vec::new();
    routes.extend(attachment::defs());
    routes.extend(google_translate::defs());
    routes.extend(guest::defs());
    routes.extend(home::defs());
    routes.extend(im_status::defs());
    routes.extend(link_preview::defs());
    routes.extend(mail::defs());
    // mailbox.py defines no @route method of its own (store handlers only)
    routes.extend(message_reaction::defs());
    // messaging_menu.py defines no @route method of its own (store handlers only)
    routes.extend(poll::defs());
    routes.extend(store::defs());
    routes
}
