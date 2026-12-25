//! Port of `odoo/addons/mail/controllers/webmanifest.py` (unit
//! mail-ctl-thread): `class WebManifest(webmanifest.WebManifest)` — the mail
//! override of the web manifest, adding notification support to the service
//! worker for internal users.
//!
//! The route (`/web/manifest`, served by the `web` addon's `WebManifest`)
//! belongs to the web port (unit web-ctl-session); the mail override only
//! extends the `_get_service_worker_content` helper, exported here for the
//! integrator (see the status file).

use odoo::prelude::*;
use odoo_http::requestlib::Request;

use super::shared;

/// This module carries no store handler.
pub fn store_handler_specs() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    Vec::new()
}

/// This module has no routes: the `/web/manifest` route is the parent
/// controller's (`web/controllers/webmanifest.py`, unit web-ctl-session); the
/// mail override only extends the helper below.
pub fn defs() -> Vec<odoo_http::routing_map::Route> {
    Vec::new()
}

/// `_get_service_worker_content(self)` (webmanifest.py:11): the parent body
/// plus the mail notification support for internal users.
pub async fn _get_service_worker_content(req: &Request) -> OdooResult<String> {
    // `body = super()._get_service_worker_content()` — the web unit's helper
    let mut body = web_get_service_worker_content(req).await?;
    // Add notification support to the service worker if user but no public
    let is_internal = shared::ret_value(
        req.env()?.user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy();
    if is_internal {
        // `with file_open('mail/static/src/service_worker.js') as f: body += f.read()`
        let mut file = odoo_tools::misc::paths::file_open("mail/static/src/service_worker.js", "r", &[], &[])?;
        let mut content = String::new();
        std::io::Read::read_to_string(&mut file, &mut content)
            .map_err(|err| OdooError::internal(format!("reading mail/static/src/service_worker.js: {err}")))?;
        body += &content;
    }
    Ok(body)
}

/// `web.controllers.webmanifest.WebManifest._get_service_worker_content`
/// (unit web-ctl-session): the parent implementation of the helper.
async fn web_get_service_worker_content(_req: &Request) -> OdooResult<String> {
    todo!(
        "TODO(port): webmanifest.py:13 uses web.controllers.webmanifest.\
         WebManifest._get_service_worker_content (unit web-ctl-session)"
    )
}
