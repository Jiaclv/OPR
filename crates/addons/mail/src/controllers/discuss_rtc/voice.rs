//! Port of `odoo/addons/mail/controllers/discuss/voice.py` (unit
//! mail-ctl-discuss_rtc): `class VoiceController(http.Controller)` and its
//! single `@http.route` route.

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};
use odoo_tools::misc::file_open;

use super::shared::{endpoint_of, make_route};

/// `voice_worklet_processor(self)` (voice.py:11, `@http.route
/// ("/discuss/voice/worklet_processor", methods=["GET"], type="http",
/// auth="public", readonly=True)`).
fn voice_worklet_processor_endpoint<'a>(
    req: &'a Request,
    _args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        // `with file_open("mail/static/src/discuss/voice_message/worklets/processor.js", "rb") as f: data = f.read()`
        let mut file =
            file_open("mail/static/src/discuss/voice_message/worklets/processor.js", "rb", &[], &[])?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data)
            .map_err(|e| OdooError::internal(format!("cannot read processor.js: {e}")))?;
        let mut response = req.make_response(data, Default::default(), None, 200).await?;
        response.headers_mut().insert(
            "Content-Type",
            "application/javascript".try_into().expect("valid Content-Type value"),
        );
        Ok(response)
    })
}

/// The `@http.route("/discuss/voice/worklet_processor", methods=["GET"],
/// type="http", auth="public", readonly=True)` route of
/// `voice_worklet_processor`.
fn voice_worklet_processor() -> Vec<Route> {
    make_route(
        &["/discuss/voice/worklet_processor"],
        RoutingOpts::new()
            .set_option("methods", ["GET"])
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("readonly", true),
        // Python: `def voice_worklet_processor(self)` — no parameter at all
        Some(&[]),
        "<function odoo.addons.mail.controllers.discuss.voice.VoiceController.voice_worklet_processor>",
        endpoint_of(voice_worklet_processor_endpoint),
    )
}

/// The routes of `voice.py`, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(voice_worklet_processor());
    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The route metadata against the Python decorator: `@http.route
    /// ("/discuss/voice/worklet_processor", methods=["GET"], type="http",
    /// auth="public", readonly=True)`.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        assert_eq!(routes.len(), 1);
        let route = &routes[0];
        assert_eq!(route.path, "/discuss/voice/worklet_processor");
        assert_eq!(route.methods, &["GET"]);
        assert!(matches!(route.type_, odoo_http::routing_map::RouteType::Http));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));
        assert_eq!(route.cors, None);
        assert!(matches!(route.readonly, odoo_http::routing_map::Readonly::Fixed(true)));
    }
}
