//! Port of `odoo/addons/portal/controllers/web.py` (unit portal-ctl-mail).
//!
//! The `Home` override of the web addon: a non-internal (share) user coming
//! to `/`, `/web`, `/odoo/...` or `/scoped_app/...` is redirected to the
//! customer portal `/my`, and the login redirect lands there too.
//!
//! STATUS: partial — `is_user_internal` / `_get_login_redirect_url` live in
//! `web/controllers/utils.py` (unit `web-ctl-session`), and the `super()`
//! calls of `index` / `web_client` in the web `Home` (same unit); the seams
//! are `todo!()`s.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};

/// `_web_client_readonly(rule, args)` (web/controllers/home.py:45): the four
/// web client paths are read/write. Kept as a local copy of the web unit's
/// predicate because a hand-built `Route` needs the `fn` pointer (see the
/// status file).
fn _web_client_readonly(_rule: &Route, _args: &RouteArgs) -> bool {
    false
}

/// `index(self, *args, **kw)` (web.py:13): a non-internal logged-in user is
/// redirected to `/my`.
async fn index(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let _ = (req, &args);
    todo!(
        "TODO(port): web.py:14 uses web.controllers.utils.is_user_internal \
         (unit web-ctl-session) and the super Home.index"
    )
}

/// `_login_redirect(uid, redirect=None)` (web.py:18): the login redirect of a
/// non-internal user is `/my`.
pub(crate) async fn _login_redirect(uid: i64, redirect: Option<&str>) -> OdooResult<String> {
    let _ = (uid, redirect);
    todo!(
        "TODO(port): web.py:19 uses web.controllers.utils.is_user_internal and \
         _get_login_redirect_url (unit web-ctl-session)"
    )
}

/// `web_client(self, s_action=None, **kw)` (web.py:24): a non-internal
/// logged-in user is redirected to `/my`.
async fn web_client(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let _ = (req, &args);
    todo!(
        "TODO(port): web.py:25 uses web.controllers.utils.is_user_internal \
         (unit web-ctl-session) and the super Home.web_client"
    )
}

/// The routes of web.py: the bare `@http.route()` overrides re-declare the
/// web `Home` routes they extend (the routing map merges the decorator
/// arguments along the chain and keeps the most-derived handler).
pub fn defs() -> Vec<Route> {
    vec![
        // @http.route()
        // (web/controllers/home.py: `@route('/', type='http', auth="none")`)
        Route {
            path: "/",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            // the default of the decorator for auth='none'
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(index),
        },
        // @http.route()
        // (web/controllers/home.py: `@route(['/web', '/odoo', '/odoo/<path:subpath>',
        //  '/scoped_app/<path:subpath>'], type='http', auth="none", readonly=_web_client_readonly)`)
        Route {
            path: "/web",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Dynamic(_web_client_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(web_client),
        },
        Route {
            path: "/odoo",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Dynamic(_web_client_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(web_client),
        },
        Route {
            path: "/odoo/<path:subpath>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Dynamic(_web_client_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(web_client),
        },
        Route {
            path: "/scoped_app/<path:subpath>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Dynamic(_web_client_readonly),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(web_client),
        },
    ]
}
