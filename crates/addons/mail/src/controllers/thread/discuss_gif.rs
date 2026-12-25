//! Port of `odoo/addons/mail/controllers/discuss/gif.py` (unit
//! mail-ctl-thread): `class DiscussGifController` — the GIF search proxy of
//! the discuss composer (Klipy API).
//!
//! `requests` (with `urllib3`'s retry errors) becomes `reqwest`; the
//! `requests.exceptions.HTTPError` of `raise_for_status()` and the
//! `MaxRetryError` of a timed-out / failed request both land on the same
//! warning and the same `BadRequest` as in Python.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use odoo::prelude::*;
use odoo_http::requestlib::{url_encode, Request};
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared;

/// `TENOR_CONTENT_FILTER = "medium"` (gif.py:11).
const TENOR_CONTENT_FILTER: &str = "medium";
/// `TENOR_GIF_LIMIT = 8` (gif.py:12).
const TENOR_GIF_LIMIT: i64 = 8;

/// This module carries no store handler.
pub fn store_handler_specs() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    Vec::new()
}

/// The werkzeug `BadRequest` (`raise BadRequest()` with no message).
fn bad_request() -> OdooError {
    OdooError::user(
        "400 Bad Request: The browser (or proxy) sent a request that this server could not understand.",
    )
}

/// `_request_gifs(self, endpoint)` (gif.py:18): the Klipy request; the JSON
/// body of the response (the Python returns the `requests.Response` and the
/// callers read `.json()`).
async fn _request_gifs(endpoint: &str) -> OdooResult<Value> {
    // `requests.get(f"https://api.klipy.com/v2/{endpoint}", timeout=3)`
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|err| OdooError::internal(format!("requests session: {err}")))?;
    let url = format!("https://api.klipy.com/v2/{endpoint}");
    let response = match client.get(&url).send().await {
        Ok(response) => response,
        // `except (urllib3.exceptions.MaxRetryError, requests.exceptions.HTTPError)`
        Err(_) => {
            log::error!(target: "odoo.addons.mail.controllers.discuss.gif", "Exceeded the request's maximum size for a searching term.");
            return Err(bad_request());
        }
    };
    // `response.raise_for_status()`
    if !response.status().is_success() {
        log::error!(target: "odoo.addons.mail.controllers.discuss.gif", "Exceeded the request's maximum size for a searching term.");
        return Err(bad_request());
    }
    let json: serde_json::Value = response
        .json()
        .await
        .map_err(|err| OdooError::internal(format!("response.json(): {err}")))?;
    Ok(Value::from_json(json))
}

/// The sudo `ir.config_parameter` lookups of the controller
/// (`request.env["ir.config_parameter"].sudo()`).
async fn klipy_enabled(req: &Request) -> OdooResult<bool> {
    shared::config_param_bool(&req.env()?, "discuss.use_klipy_api").await
}

/// `search(self, search_term, locale="en", country="US", position=None,
/// readonly=True)` (gif.py:33).
fn search_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        // sudo: ir.config_parameter - read keys are hard-coded and values are
        // only used for server requests
        if !klipy_enabled(req).await? {
            // the Python method returns None
            return Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?);
        }
        let env = req.env()?;
        let search_term = args.kwargs.req("search_term")?.clone();
        // `locale="en"`: the default of the handler signature
        let locale = args.kwargs.opt_str("locale")?.unwrap_or("en");
        let country = args.kwargs.opt_str("country")?.unwrap_or("US");
        let position = args.kwargs.opt("position")?.filter(Value::is_truthy);
        let mut query = Object::new();
        query.insert("q".into(), search_term);
        query.insert("key".into(), Value::from(shared::config_param_str(&env, "discuss.klipy_api_key").await?));
        query.insert("client_key".into(), Value::from(env.cr().dbname()));
        query.insert("limit".into(), Value::Int(TENOR_GIF_LIMIT));
        query.insert("contentfilter".into(), v!(TENOR_CONTENT_FILTER));
        query.insert("locale".into(), Value::from(locale));
        query.insert("country".into(), Value::from(country));
        query.insert("media_filter".into(), v!("tinygif"));
        query.insert("pos".into(), position.unwrap_or(Value::Null));
        // `response = self._request_gifs(f"search?{query_string}")`
        let json = _request_gifs(&format!("search?{}", url_encode(&query))).await?;
        // `if response: return response.json()`
        Ok(req.make_json_response(&json, Default::default(), None, 200).await?)
    })
}

/// The `@route("/discuss/gif/search", type="jsonrpc", auth="user",
/// readonly=True)` route.
fn search() -> Vec<Route> {
    shared::make_route(
        &["/discuss/gif/search"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("readonly", true),
        // `def search(self, search_term, locale="en", country="US",
        //  position=None, readonly=True)`
        Some(&["search_term", "locale", "country", "position", "readonly"]),
        "<function odoo.addons.mail.controllers.discuss.gif.DiscussGifController.search>",
        shared::endpoint_of(search_endpoint),
    )
}

/// `categories(self, locale="en", country="US")` (gif.py:56).
fn categories_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        if !klipy_enabled(req).await? {
            return Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?);
        }
        let env = req.env()?;
        let locale = args.kwargs.opt_str("locale")?.unwrap_or("en");
        let country = args.kwargs.opt_str("country")?.unwrap_or("US");
        let mut query = Object::new();
        query.insert("key".into(), Value::from(shared::config_param_str(&env, "discuss.klipy_api_key").await?));
        query.insert("client_key".into(), Value::from(env.cr().dbname()));
        query.insert("limit".into(), Value::Int(TENOR_GIF_LIMIT));
        query.insert("contentfilter".into(), v!(TENOR_CONTENT_FILTER));
        query.insert("locale".into(), Value::from(locale));
        query.insert("country".into(), Value::from(country));
        let json = _request_gifs(&format!("categories?{}", url_encode(&query))).await?;
        Ok(req.make_json_response(&json, Default::default(), None, 200).await?)
    })
}

/// The `@route("/discuss/gif/categories", type="jsonrpc", auth="user",
/// readonly=True)` route.
fn categories() -> Vec<Route> {
    shared::make_route(
        &["/discuss/gif/categories"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("readonly", true),
        // `def categories(self, locale="en", country="US")`
        Some(&["locale", "country"]),
        "<function odoo.addons.mail.controllers.discuss.gif.DiscussGifController.categories>",
        shared::endpoint_of(categories_endpoint),
    )
}

/// `add_favorite(self, tenor_gif_id)` (gif.py:76).
fn add_favorite_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        if !klipy_enabled(req).await? {
            return Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?);
        }
        let tenor_gif_id = args.kwargs.req("tenor_gif_id")?.clone();
        req.env()?
            .model("discuss.gif.favorite")
            .call("create", &[vals! {"tenor_gif_id": tenor_gif_id}.into()], &Object::new())
            .await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@route("/discuss/gif/add_favorite", type="jsonrpc", auth="user")`
/// route.
fn add_favorite() -> Vec<Route> {
    shared::make_route(
        &["/discuss/gif/add_favorite"],
        RoutingOpts::new().set_option("type", "jsonrpc").set_option("auth", "user"),
        Some(&["tenor_gif_id"]),
        "<function odoo.addons.mail.controllers.discuss.gif.DiscussGifController.add_favorite>",
        shared::endpoint_of(add_favorite_endpoint),
    )
}

/// `_gif_posts(self, ids)` (gif.py:83): the posts of the given GIF ids.
async fn _gif_posts(req: &Request, ids: &[String]) -> OdooResult<Value> {
    let env = req.env()?;
    let mut query = Object::new();
    query.insert("ids".into(), Value::from(ids.join(",")));
    query.insert("key".into(), Value::from(shared::config_param_str(&env, "discuss.klipy_api_key").await?));
    query.insert("client_key".into(), Value::from(env.cr().dbname()));
    query.insert("media_filter".into(), v!("tinygif"));
    let json = _request_gifs(&format!("posts?{}", url_encode(&query))).await?;
    // `return response.json()["results"]`
    json.get("results")
        .cloned()
        .ok_or_else(|| OdooError::internal("KeyError: 'results' (gif posts response)"))
}

/// `get_favorites(self, offset=0)` (gif.py:99).
fn get_favorites_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        if !klipy_enabled(req).await? {
            return Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?);
        }
        let env = req.env()?;
        // `offset=0`: the default of the handler signature
        let offset = args.kwargs.opt_int("offset")?.unwrap_or(0);
        let user_id = env.user().id()?.to_value();
        // `search(..., limit=20, offset=offset)`
        let tenor_gif_ids = env
            .model("discuss.gif.favorite")
            .search(&shared::domain([shared::leaf("create_uid", "=", user_id)]), offset, Some(20), None)
            .await?;
        let gif_ids = tenor_gif_ids.mapped("tenor_gif_id").await?;
        // `if not tenor_gif_ids.mapped("tenor_gif_id"): return ([],)` — the
        // Python returns a 1-tuple, which serializes as a 1-element array
        let empty_pair = Value::from_vec(vec![Value::Array(Vec::new())]);
        if !gif_ids.iter().any(Value::is_truthy) {
            return Ok(req.make_json_response(&empty_pair, Default::default(), None, 200).await?);
        }
        let ids: Vec<String> = gif_ids
            .iter()
            .filter_map(|id| id.as_str().map(str::to_string))
            .collect();
        // `return (self._gif_posts(...) or [],)`
        let posts = if ids.is_empty() { Value::Bool(false) } else { _gif_posts(req, &ids).await? };
        let payload = if posts.is_truthy() { Value::from_vec(vec![posts]) } else { empty_pair };
        Ok(req.make_json_response(&payload, Default::default(), None, 200).await?)
    })
}

/// The `@route("/discuss/gif/favorites", type="jsonrpc", auth="user",
/// readonly=True)` route.
fn get_favorites() -> Vec<Route> {
    shared::make_route(
        &["/discuss/gif/favorites"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("readonly", true),
        // `def get_favorites(self, offset=0)`
        Some(&["offset"]),
        "<function odoo.addons.mail.controllers.discuss.gif.DiscussGifController.get_favorites>",
        shared::endpoint_of(get_favorites_endpoint),
    )
}

/// `remove_favorite(self, tenor_gif_id)` (gif.py:112).
fn remove_favorite_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        if !klipy_enabled(req).await? {
            return Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?);
        }
        let env = req.env()?;
        let tenor_gif_id = args.kwargs.req("tenor_gif_id")?.clone();
        let user_id = env.user().id()?.to_value();
        let favorites = env
            .model("discuss.gif.favorite")
            .search(
                &shared::domain([
                    shared::leaf("create_uid", "=", user_id),
                    shared::leaf("tenor_gif_id", "=", tenor_gif_id),
                ]),
                0,
                None,
                None,
            )
            .await?;
        favorites.call("unlink", &[], &Object::new()).await?;
        Ok(req.make_json_response(&Value::Null, Default::default(), None, 200).await?)
    })
}

/// The `@route("/discuss/gif/remove_favorite", type="jsonrpc", auth="user")`
/// route.
fn remove_favorite() -> Vec<Route> {
    shared::make_route(
        &["/discuss/gif/remove_favorite"],
        RoutingOpts::new().set_option("type", "jsonrpc").set_option("auth", "user"),
        Some(&["tenor_gif_id"]),
        "<function odoo.addons.mail.controllers.discuss.gif.DiscussGifController.remove_favorite>",
        shared::endpoint_of(remove_favorite_endpoint),
    )
}

/// The routes of `discuss/gif.py`, in the decorator order.
pub fn defs() -> Vec<Route> {
    let mut defs = Vec::new();
    defs.extend(search());
    defs.extend(categories());
    defs.extend(add_favorite());
    defs.extend(get_favorites());
    defs.extend(remove_favorite());
    defs
}
