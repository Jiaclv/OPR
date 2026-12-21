//! Stand-ins, on [`Environment`], for the request-facing helpers of
//! `odoo/http/requestlib.py` (docs/HTTP_DESIGN.md §2).
//!
//! In Python these live on `odoo.http.request` (the `Request` object), not on
//! the environment. They are placed here because the task of the porting unit
//! lists them with the environment; the real types (`Request`, `Response`,
//! the session) belong to the `odoo-http` crate, which sits **above**
//! `odoo-orm` and cannot be a dependency of it (docs/PORTING_GUIDE.md §14).
//!
//! Deliberate choice: the response-producing helpers keep `todo!()`
//! signatures instead of a local `HttpResponse` struct. A minimal response
//! type here would duplicate `odoo_http::Response` (status/headers/body and
//! its rendering machinery) and drift away from it; the ORM-side call sites
//! rather wait for unit http-core to provide the real methods. The pure
//! helpers that only need the environment (`update_env`, `update_context`)
//! are implemented.

use odoo::prelude::*;

use crate::environments::Environment;
use crate::records::{ContextReplace, IntoContext};

impl Environment {
    /// `Request.update_env(env=None, user=None, context=None, su=None)`
    /// (requestlib.py): replace or tweak the request environment. On the
    /// environment, this is `Environment.__call__` — see
    /// [`Environment::derived`].
    pub fn update_env(
        &self,
        user: Option<i64>,
        context: Option<Object>,
        su: Option<bool>,
    ) -> OdooResult<Environment> {
        self.derived(user, context, su)
    }

    /// `Request.update_context(context=None, **kwargs)` (requestlib.py):
    /// replace the context with ``context`` when given, else merge
    /// ``kwargs`` into the current context — the same shapes as
    /// [`crate::records::IntoContext`].
    pub fn update_context(&self, updates: impl IntoContext) -> OdooResult<Environment> {
        let context = updates.into_context(self.context());
        self.derived(None, Some(context), None)
    }

    /// `Request.update_context(ContextReplace(context))`: replace the whole
    /// context (the `update_context({...})` form).
    pub fn replace_context(&self, context: Object) -> OdooResult<Environment> {
        self.derived(None, Some(ContextReplace(context).into_context(self.context())), None)
    }

    /// `Request.bearer_readonly`: whether the request carried a bearer token
    /// making it readonly. Needs the request/session (unit http-core).
    pub fn bearer_readonly(&self) -> bool {
        let _ = self;
        todo!("TODO(port): requestlib.py bearer_readonly (unit http-core)")
    }

    /// `Request.best_lang`: the best language for the request out of its
    /// cookies/headers/session (unit http-core).
    pub fn best_lang(&self) -> String {
        let _ = self;
        todo!("TODO(port): requestlib.py best_lang (unit http-core)")
    }

    /// `Request.default_context`: the default evaluation context from the
    /// session and the http params (unit http-core).
    pub fn default_context(&self) -> Object {
        let _ = self;
        todo!("TODO(port): requestlib.py default_context (unit http-core)")
    }

    /// `Request.default_lang`: the default language code for rendering
    /// (unit http-core).
    pub fn default_lang(&self) -> String {
        let _ = self;
        todo!("TODO(port): requestlib.py default_lang (unit http-core)")
    }

    /// `Request.get_http_params()`: the request arguments from the query
    /// string or the body (unit http-core).
    pub fn get_http_params(&self) -> OdooResult<Object> {
        let _ = self;
        todo!("TODO(port): requestlib.py get_http_params (unit http-core)")
    }

    /// `Request.get_json_data()`: the JSON body of the request (unit
    /// http-core).
    pub fn get_json_data(&self) -> OdooResult<Value> {
        let _ = self;
        todo!("TODO(port): requestlib.py get_json_data (unit http-core)")
    }

    /// `Request.cookies`: the request cookies (unit http-core).
    pub fn cookies(&self) -> Object {
        let _ = self;
        todo!("TODO(port): requestlib.py cookies (unit http-core)")
    }

    /// `Request.csrf_token(...)`: the CSRF token of the session (unit
    /// http-core).
    pub fn csrf_token(&self, _time_limit: Option<i64>) -> OdooResult<String> {
        let _ = self;
        todo!("TODO(port): requestlib.py csrf_token (unit http-core)")
    }

    /// `Request.validate_csrf(csrf_token)`: validate the CSRF token (unit
    /// http-core).
    pub fn validate_csrf(&self, csrf_token: &str) -> OdooResult<()> {
        let _ = (self, csrf_token);
        todo!("TODO(port): requestlib.py validate_csrf (unit http-core)")
    }

    /// `Request.make_response(...)`: build the response (unit http-core).
    ///
    /// Not given a local `HttpResponse` type on purpose: the response type
    /// and its rendering belong to odoo-http, and a parallel struct here
    /// would drift from it (see the module documentation).
    pub fn make_response(&self, _status: i64, _headers: Object, _content: Value) -> OdooResult<Value> {
        let _ = self;
        todo!("TODO(port): requestlib.py make_response (unit http-core)")
    }

    /// `Request.make_json_response(...)`: build a JSON response (unit
    /// http-core).
    pub fn make_json_response(&self, _data: Value, _headers: Object, _status: i64) -> OdooResult<Value> {
        let _ = self;
        todo!("TODO(port): requestlib.py make_json_response (unit http-core)")
    }

    /// `Request.not_found(...)`: a 404 response (unit http-core).
    pub fn not_found(&self, _description: Option<String>) -> OdooResult<Value> {
        let _ = self;
        todo!("TODO(port): requestlib.py not_found (unit http-core)")
    }

    /// `Request.redirect(location, ...)`: a redirect response (unit
    /// http-core).
    pub fn redirect(&self, _location: &str, _use_301: bool) -> OdooResult<Value> {
        let _ = self;
        todo!("TODO(port): requestlib.py redirect (unit http-core)")
    }

    /// `Request.render(template, ...)`: render a QWeb template (unit
    /// http-core; the QWeb engine itself is another unit).
    pub fn render(&self, _template: &str, _qweb_context: Option<Object>) -> OdooResult<Value> {
        let _ = self;
        todo!("TODO(port): requestlib.py render (unit http-core; QWeb engine)")
    }

    /// `Request.reroute(path)`: reroute the request to another path (unit
    /// http-core).
    pub fn reroute(&self, _path: &str) -> OdooResult<()> {
        let _ = self;
        todo!("TODO(port): requestlib.py reroute (unit http-core)")
    }
}
