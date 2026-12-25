//! Port of `odoo/addons/mail/controllers: discuss/rtc.py (269),
//! discuss/search.py (71), discuss/settings.py (50), discuss/voice.py (19)`
//! (unit mail-ctl-discuss_rtc).
//!
//! One Python file = one submodule of this directory (`discuss_rtc/`), with
//! the routes of every file in the Python file order collected by [`defs`].
//! The `@mail_route` routes (and the `@route` + `@add_guest_to_context` pair
//! of `session_call_notify`, which is the same stack) are built with
//! [`shared::make_mail_route`]; the plain `@route`s use
//! [`shared::make_route`]. The models are reached dynamically
//! (`req.env()?.model(..).call(..)`), and the `Store` is the ported
//! `tools/discuss` one.

#[path = "discuss_rtc/shared.rs"]
pub mod shared;
#[path = "discuss_rtc/rtc.rs"]
pub mod rtc;
#[path = "discuss_rtc/search.rs"]
pub mod search;
#[path = "discuss_rtc/settings.rs"]
pub mod settings;
#[path = "discuss_rtc/voice.rs"]
pub mod voice;

use odoo_http::routing_map::Route;

/// Every route of the unit, in the Python file order (rtc.py, search.py,
/// settings.py, voice.py), the methods of each file in their decorator order.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(rtc::defs());
    routes.extend(search::defs());
    routes.extend(settings::defs());
    routes.extend(voice::defs());
    routes
}
