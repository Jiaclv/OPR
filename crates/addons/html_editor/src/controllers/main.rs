//! Port of `odoo/addons/html_editor/controllers/main.py` (unit
//! html_editor-ctl-main): the `HTML_Editor` controller and the module-level
//! attachment helpers, plus the `svg_utils.py` module it imports (one
//! submodule under `main/` per Python file).
//!
//! Per docs/HTTP_DESIGN.md §3 every `@route` becomes a handler function plus
//! a `Route` entry; the model calls go through `req.env()?.model(...)`
//! dynamically. The seams that need another crate or a dependency this addon
//! does not carry yet (the `requests` HTTP client, `base64`, `uuid`, the iap
//! and mail tools, the web icons, the assets bundle) keep their signatures
//! and are `todo!()` — see the status file for the full list.

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo::tokens::from_token;
use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_http::requestlib::Request;
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{route, BoxedHandler, Handler, Route, RouteArgs, RoutingOpts};
use odoo_http::stream::{Stream, StreamType, STATIC_CACHE_LONG};
use regex::Regex;

// The submodule files live in the `main/` directory; the explicit paths keep
// the module tree stable whether this file is declared by `controllers.rs`
// or included through a unit crate's `#[path]` (the same pattern as the
// models unit's `diff_utils.rs`).
#[path = "main/http_client.rs"]
pub mod http_client;
#[path = "main/media.rs"]
pub mod media;
#[path = "main/svg_utils.rs"]
pub mod svg_utils;
#[path = "main/url_utils.rs"]
pub mod url_utils;

use media::{
    attachment_create, get_existing_attachment, is_supported_image_mimetype, ret_object, ret_records,
    ret_value, uploaded_image_format_error,
};
use svg_utils::{get_shape_svg, make_shaped_image, update_svg_colors};
use url_utils::{urljoin, urlparse_path};

/// `DEFAULT_LIBRARY_ENDPOINT` (main.py:28).
pub const DEFAULT_LIBRARY_ENDPOINT: &str = "https://media-api.odoo.com";
/// `DEFAULT_OLG_ENDPOINT` (main.py:29).
pub const DEFAULT_OLG_ENDPOINT: &str = "https://olg.api.odoo.com";
/// `DEFAULT_OTS_ENDPOINT` (main.py:30).
pub const DEFAULT_OTS_ENDPOINT: &str = "https://ots.api.odoo.com";
/// `API_WEBSITE_IMAGES_URL` (main.py:31).
pub const API_WEBSITE_IMAGES_URL: &str = "https://website-image.api.odoo.com/images/";

// Regex definitions to apply speed modification in SVG files
// Note : These regex patterns are duplicated on the server side for
// background images that are part of a CSS rule "background-image: ...". The
// client-side regex patterns are used for images that are part of an
// "src" attribute with a base64 encoded svg in the <img> tag. Perhaps we should
// consider finding a solution to define them only once? The issue is that the
// regex patterns in Python are slightly different from those in JavaScript.

/// `CSS_ANIMATION_RULE_REGEX` (main.py:41). The `$` of the `separator`
/// group matches the end of the haystack (Python's `$` also matches before a
/// trailing newline — see the status file).
static CSS_ANIMATION_RULE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?P<declaration>animation(-duration)?:\s*.*?)(?P<value>(\d+(\.\d+)?)|(\.\d+))(?P<unit>ms|s)(?P<separator>\s|;|"|$)"#,
    )
    .unwrap()
});

/// `SVG_DUR_TIMECOUNT_VAL_REGEX` (main.py:47).
static SVG_DUR_TIMECOUNT_VAL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?P<attribute_name>\sdur="\s*)(?P<value>(\d+(\.\d+)?)|(\.\d+))(?P<unit>h|min|ms|s)?\s*""#,
    )
    .unwrap()
});

/// The `re.match` shape of `CSS_ANIMATION_RATIO_REGEX` (main.py:52) —
/// Python's `re.match` anchors at the start of the string.
static CSS_ANIMATION_RATIO_MATCH_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^--animation_ratio: (?P<ratio>\d*(\.\d+)?);").unwrap());

/// The `re.sub` shape of `CSS_ANIMATION_RATIO_REGEX` (main.py:52).
static CSS_ANIMATION_RATIO_SUB_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"--animation_ratio: (?P<ratio>\d*(\.\d+)?);").unwrap());

/// The `<svg .*>` tag regex of `replace_animation_duration` (main.py:224).
static SVG_TAG_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<svg .*>").unwrap());

/// The `^/\w+/static/` url regex of `prepare_attachment_url` (main.py:413).
static STATIC_URL_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/\w+/static/").unwrap());

/// The `\.(jpe?g|png|svg)$` name regex of the webp rename (main.py:436),
/// case-insensitive.
static IMAGE_EXT_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.(jpe?g|png|svg)$").unwrap());

/// The `\.webp$` name regex of the jpeg alt name (main.py:498).
static WEBP_EXT_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.webp$").unwrap());

/// The `^image/svg+xml(;.*)?$` mimetype regex of `shape` (main.py:598).
static SVG_MIMETYPE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^image/svg+xml(;.*)?$").unwrap());

/// The werkzeug `NotFound` description (`raise NotFound()` with no message).
const NOT_FOUND: &str = "404 Not Found: The requested URL was not found on the server. \
 If you entered the URL manually please check your spelling and try again.";

/// The werkzeug `BadRequest` description (`raise BadRequest()` with no
/// message). The port has no HTTP-400 error variant (the same gap as
/// `facade.abort`, unit http-core): the `UserError` (HTTP 422) carries it —
/// see the status file.
const BAD_REQUEST: &str =
    "400 Bad Request: The browser (or proxy) sent a request that this server could not understand.";

// ---------------------------------------------------------------------------
// Third-party seams (todo!() until the integrator wires them)
// ---------------------------------------------------------------------------

/// `base64.b64decode(data)` (main.py:4). The `base64` crate is in
/// `[workspace.dependencies]` but not in the addon's `Cargo.toml` yet.
fn b64decode(data: &str) -> OdooResult<Vec<u8>> {
    let _ = data;
    todo!("TODO(port): main.py:371 uses base64.b64decode — add `base64 = {{ workspace = true }}` to the addon Cargo.toml")
}

/// `str(uuid.uuid4())[:6]` (main.py:381). The `uuid` crate is in
/// `[workspace.dependencies]` but not in the addon's `Cargo.toml` yet.
fn uuid4_str_prefix() -> String {
    todo!("TODO(port): main.py:381 uses str(uuid.uuid4())[:6] — add `uuid = {{ workspace = true }}` to the addon Cargo.toml")
}

/// `iap_tools.iap_jsonrpc(url, params, timeout)` (main.py:688, main.py:712).
/// The port of `odoo.addons.iap.tools.iap_tools` lives in the iap crate
/// (unit iap-tls-iap_tools) which the html_editor crate does not depend on.
async fn iap_jsonrpc(_url: &str, _params: Object, _timeout: f64) -> OdooResult<Object> {
    todo!("TODO(port): main.py:688 uses iap_tools.iap_jsonrpc (unit iap-tls-iap_tools) — add the odoo_addon_iap dependency")
}

/// `link_preview.get_link_preview_from_url(preview_url)` (main.py:753). The
/// port lives in the mail crate (unit mail-tls-link_preview) which the
/// html_editor crate does not depend on.
async fn get_link_preview_from_url(_preview_url: &str) -> OdooResult<Value> {
    todo!("TODO(port): main.py:753 uses mail.tools.link_preview.get_link_preview_from_url (unit mail-tls-link_preview) — add the odoo_addon_mail dependency")
}

/// `search_icons(self.env, needle)` (main.py:842). The port lives in this
/// crate's tools unit (unit html_editor-tls-tools), which the unit crate of
/// this controller does not compile.
async fn search_icons(_env: &Environment, _needle: &str) -> OdooResult<Vec<String>> {
    todo!("TODO(port): main.py:842 uses html_editor.tools.search_icons (unit html_editor-tls-tools)")
}

/// `ICONS[name]['has_fill']` (main.py:841). The icons table lives in the web
/// crate (unit web-tls-icons).
fn icon_has_fill(_name: &str) -> OdooResult<bool> {
    todo!("TODO(port): main.py:841 uses web.icons.ICONS[name]['has_fill'] (unit web-tls-icons)")
}

// ---------------------------------------------------------------------------
// The shared helpers of the endpoints
// ---------------------------------------------------------------------------

/// The endpoint of one `@route` method, as a [`Handler`]: the plain wrapper
/// the `http_route!` macro builds around an `async fn(req, args)` body
/// (an `async fn` item does not coerce to the handler fn-pointer type; the
/// typed binding gives the closure its higher-ranked signature).
macro_rules! endpoint_of {
    ($function:path) => {{
        let handler: Handler = Arc::new(|req: &Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { $function(req, args).await })
        });
        handler
    }};
}

/// The `route` decorator with its `route_wrapper`, by hand (the `log` crate
/// the `http_route!` macro needs is not a dependency of this unit crate —
/// the same shape as bus-ctl-home): `accepted` is the parameter list of the
/// Python method (`filter_kwargs(endpoint, params)`), `None` for a method
/// taking a `**kw`.
fn make_route(
    paths: &'static [&'static str],
    routing: RoutingOpts,
    accepted: Option<&'static [&'static str]>,
    fname: &'static str,
    endpoint: Handler,
) -> Vec<Route> {
    let handler: Handler = Arc::new(move |req: &Request, mut args: RouteArgs| {
        if let Some(accepted) = accepted {
            // Python: `params = filter_kwargs(endpoint, params)` — only the
            // declared parameters reach the method, the others are dropped
            // with the route_wrapper warning.
            let mut params_ok = Object::new();
            let mut params_ko: Vec<String> = Vec::new();
            for (key, value) in std::mem::take(&mut args.kwargs) {
                if accepted.contains(&key.as_str()) {
                    params_ok.insert(key, value);
                } else {
                    params_ko.push(key);
                }
            }
            if !params_ko.is_empty() {
                odoo::netsvc::Logger::new("odoo.http")
                    .warning(format!("{fname} called ignoring args {params_ko:?}"));
            }
            args.kwargs = params_ok;
        }
        endpoint(req, args)
    });
    route(paths, routing, handler)
}

/// `_clean_context` (main.py:264): avoid allowed_company_ids which may
/// erroneously restrict based on website.
async fn _clean_context(req: &Request) -> OdooResult<()> {
    let mut context = req.env()?.context().clone();
    context.shift_remove("allowed_company_ids");
    req.update_env(None, Some(context), None)
}

/// A `Value` as a non-empty string (the shape the urls and b64 payloads of
/// the routes carry); a non-string is the TypeError of the Python handlers.
fn str_arg<'a>(value: &'a Value, what: &str) -> OdooResult<&'a str> {
    value
        .as_str()
        .ok_or_else(|| OdooError::internal(format!("expected str for {what}, got {}", value.type_name())))
}

/// A named parameter of the route: the converted path arguments when the
/// routing map matched, else the merged request params (the JSON-RPC
/// dispatcher merges the path arguments into the params object).
fn route_param<'a>(args: &'a RouteArgs, name: &str) -> Option<&'a Value> {
    args.path.get(name).or_else(|| args.kwargs.get(name))
}

/// The id carried by a `<model(...)>` path argument. The routing map of the
/// port gives the converter result: an id (`ModelConverter.to_python`, unit
/// base-ir-http) or the `[model, id]` pair of the cross-unit record
/// convention.
fn path_record_id(value: Option<&Value>) -> OdooResult<i64> {
    let id = match value {
        Some(Value::Array(pair)) => pair.get(1).and_then(Value::to_i64),
        Some(other) => other.to_i64(),
        None => None,
    };
    id.ok_or_else(|| OdooError::internal("expected an ir.attachment record path argument"))
}

/// `request.env[res_model].browse(res_id)` for the access checks of
/// `modify_image` — a falsy id browses the empty recordset, like the Python
/// `browse(False)`/`browse(0)`.
async fn browse_for_access(env: &Environment, res_model: &Value, res_id: &Value) -> OdooResult<Records> {
    let model = str_arg(res_model, "res_model")?;
    if res_id.is_truthy() {
        let id = res_id.to_i64().ok_or_else(|| {
            OdooError::internal(format!(
                "invalid literal for int() with base 10: {}",
                res_id.py_repr()
            ))
        })?;
        Ok(env.model(model).browse(id))
    } else {
        Ok(env.model(model).browse(()))
    }
}

/// The `image/svg+xml` (or the attachment's own mimetype) response of the
/// shape routes: `request.make_response(body, [('Content-type', mimetype),
/// ('Cache-control', 'max-age=STATIC_CACHE_LONG')])` — the `request` of the
/// Python method carries only the response factory, which the port builds
/// directly.
async fn shape_response(_req: &Request, body: impl Into<ResponseBody>, mimetype: &str) -> OdooResult<Response> {
    let mut response = Response::with(body, 200, Default::default());
    response
        .headers_mut()
        .insert("Content-Type", mimetype.try_into().expect("valid mimetype header value"));
    response.headers_mut().insert(
        "Cache-Control",
        format!("max-age={STATIC_CACHE_LONG}")
            .try_into()
            .expect("valid cache-control header value"),
    );
    Ok(response)
}

// ---------------------------------------------------------------------------
// HTML_Editor (main.py:150)
// ---------------------------------------------------------------------------

/// `HTML_Editor.replace_animation_duration` (main.py:152): replace animation
/// durations in SVG and CSS with modified values.
///
/// This function takes a speed value and an SVG string containing
/// animations. It uses regular expressions to find and replace the
/// duration values in both CSS animation rules and SVG duration attributes
/// based on the provided speed.
pub fn replace_animation_duration(shape_animation_speed: f64, svg: &str) -> String {
    let ratio = if shape_animation_speed >= 0.0 {
        1.0 + shape_animation_speed
    } else {
        1.0 / (1.0 - shape_animation_speed)
    };

    // Applying regex substitutions to modify animation speed in the
    // 'svg' variable.
    let svg = CSS_ANIMATION_RULE_REGEX
        .replace_all(svg, |caps: &regex::Captures| {
            // Extracting matched groups and calculating the new animation
            // duration based on ratio (the ratio is never zero, so the
            // Python `ratio or 1` never fires).
            let value = caps["value"].parse::<f64>().unwrap_or(0.0) / ratio;
            // Constructing and returning the modified CSS animation rule.
            format!(
                "{}{}{}{}",
                &caps["declaration"],
                Value::from(value).to_string(),
                &caps["unit"],
                &caps["separator"]
            )
        })
        .into_owned();
    let svg = SVG_DUR_TIMECOUNT_VAL_REGEX
        .replace_all(&svg, |caps: &regex::Captures| {
            // Calculating new duration based on ratio.
            let value = caps["value"].parse::<f64>().unwrap_or(0.0) / ratio;
            // Constructing and returning the modified SVG duration attribute
            // (`unit or "s"`).
            format!(
                "{}{}{}\"",
                &caps["attribute_name"],
                Value::from(value).to_string(),
                caps.name("unit").map(|unit| unit.as_str()).unwrap_or("s")
            )
        })
        .into_owned();
    // Create or modify the css variable --animation_ratio for future
    // purpose.
    if CSS_ANIMATION_RATIO_MATCH_REGEX.is_match(&svg) {
        CSS_ANIMATION_RATIO_SUB_REGEX
            .replace_all(&svg, |caps: &regex::Captures| {
                format!("--animation_ratio: {};", &caps["ratio"])
            })
            .into_owned()
    } else {
        let declaration = format!("--animation_ratio: {}", Value::from(ratio).to_string());
        let substitution = format!("$0\n\t<style>\n\t\t:root {{ \n\t\t\t{declaration};\n\t\t}}\n\t</style>");
        SVG_TAG_REGEX.replace_all(&svg, substitution.as_str()).into_owned()
    }
}

/// `HTML_Editor.remove` (main.py:232): removes a web-based image attachment
/// if it is used by no view (template). Returns a dict mapping attachments
/// which would not be removed (if any) mapped to the views preventing their
/// removal.
async fn remove_core(env: &Environment, ids: &[i64]) -> OdooResult<Object> {
    let attachment_model = env.model("ir.attachment");
    let views_model = env.model("ir.ui.view");
    let mut attachments_to_remove = attachment_model.clone();

    // views blocking removal of the attachment
    let mut removal_blocked_by = Object::new();

    for id in ids {
        let attachment = attachment_model.browse(*id);
        // in-document URLs are html-escaped, a straight search will not
        // find them
        let url = odoo_tools::misc::html_escape(&attachment.get("local_url").await?);
        let views = views_model
            .search(
                &v!([
                    v!("|"),
                    v!(["arch_db", "like", format!("\"{url}\"")]),
                    v!(["arch_db", "like", format!("'{url}'")]),
                ]),
                0,
                None,
                None,
            )
            .await?;

        if !views.is_empty() {
            // Python: `removal_blocked_by[attachment.id] = views.read(['name'])`
            // — the int key is serialized as a string by the JSON layer.
            let key = attachment.id()?.as_i64().unwrap_or(0).to_string();
            let names = views.read(Some(&["name"][..]), "_classic_read").await?;
            removal_blocked_by.insert(key, Value::from_vec(names));
        } else {
            // Python: `attachments_to_remove += attachment`
            attachments_to_remove = attachments_to_remove.concat_one(&attachment)?;
        }
    }
    if !attachments_to_remove.is_empty() {
        attachments_to_remove.unlink().await?;
    }
    Ok(removal_blocked_by)
}

/// The endpoint of `remove(ids, **kwargs)` (main.py:232).
async fn remove_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let ids = args
        .kwargs
        .get("ids")
        .and_then(Value::to_ids)
        .ok_or_else(|| OdooError::internal("remove() missing 1 required parameter: 'ids'"))?;
    _clean_context(req).await?;
    let removal_blocked_by = remove_core(&req.env()?, &ids).await?;
    req.make_json_response(&Value::Object(removal_blocked_by), Default::default(), None, 200)
        .await
}

/// The `["|", a, "|", b, c]` normalization of a `Domain.OR([...])`.
fn domain_or(items: Vec<Value>) -> Vec<Value> {
    let count = items.len();
    let mut out = Vec::with_capacity(2 * count.saturating_sub(1));
    for (index, item) in items.into_iter().enumerate() {
        if index + 1 < count {
            out.push(Value::from("|"));
        }
        out.push(item);
    }
    out
}

/// `_get_attachment_by_url` of `get_image_info` (main.py:281): find
/// attachment by url. There can be multiple matches because of default
/// snippet images referencing the same image in /static/, so we limit the
/// search and take the first readable one.
async fn get_attachment_by_url(env: &Environment, src: &str) -> OdooResult<Records> {
    // Python: `Domain.OR([Domain('mimetype', 'in', list(keys)), *[...]])`
    let mimetype_keys: Vec<Value> =
        media::SUPPORTED_IMAGE_MIMETYPES.iter().map(|(mimetype, _)| Value::from(*mimetype)).collect();
    let mut mimetype_or: Vec<Value> = vec![v!(["mimetype", "in", Value::from_vec(mimetype_keys)])];
    for (image_mimetype, _) in media::SUPPORTED_IMAGE_MIMETYPES {
        // Add mimetype with optional parameters: e.g `image/svg+xml; charset=utf-8`
        mimetype_or.push(v!(["mimetype", "=like", format!("{image_mimetype};%")]));
    }
    let mimetype_or = domain_or(mimetype_or);
    let url_or = domain_or(vec![
        v!(["url", "=like", src]),
        v!(["url", "=like", format!("{src}?%")]),
    ]);
    // Python: `Domain.AND([Domain('type', '=', 'binary'), url_or, mimetype_or])`
    let mut domain = vec![v!(["type", "=", "binary"])];
    domain.extend(url_or);
    domain.extend(mimetype_or);

    let found = env
        .model("ir.attachment")
        .sudo(true)
        .search(&Value::from_vec(domain), 0, Some(1000), Some("public desc, id"))
        .await?;
    let readable = ret_records(
        found
            .with_env(env.clone())
            .call("_filtered_access", &[v!("read")], &Object::new())
            .await?,
        "ir.attachment._filtered_access",
    )?;
    // Python: `[:1].with_prefetch()`
    let first = match readable.ids().first() {
        Some(id) => readable.browse([id.clone()]),
        None => readable,
    };
    Ok(first.with_prefetch(None))
}

/// `_extract_attachment_info` of `get_image_info` (main.py:305).
async fn extract_attachment_info(attachment: &Records) -> OdooResult<Value> {
    // Python: `original = (attachment.original_id or attachment)`
    let original = if attachment.get("original_id").await?.is_truthy() {
        attachment.recs("original_id").await?
    } else {
        attachment.clone()
    };
    let attachment_read = attachment
        .read(Some(&["id"][..]), "_classic_read")
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| OdooError::internal("attachment.read(['id']) gave no row"))?;
    let original_read = original
        .read(Some(&["id", "image_src", "mimetype"][..]), "_classic_read")
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| OdooError::internal("original.read(...) gave no row"))?;
    Ok(v!({"attachment": attachment_read, "original": original_read}))
}

/// The body of `get_image_info(src='', href_base='')` (main.py:270): this
/// route is used to determine the information of an attachment so that it
/// can be used as a base to modify it again (crop/optimization/filters).
async fn get_image_info_core(req: &Request, src: &str, href_base: &str) -> OdooResult<Value> {
    _clean_context(req).await?;
    let env = req.env()?;

    // Try to retrieve the original attachment based on the given url.
    let attachment = get_attachment_by_url(&env, src).await?;
    if !attachment.is_empty() {
        return extract_attachment_info(&attachment).await;
    }

    // If no match, then search by url *path*. To do so, the src is first
    // transformed into an absolute url in order to correctly handle relative
    // url that does not begin with a '/' and protocol relative url.
    let absolute_url = urljoin(href_base, src);
    let path = urlparse_path(&absolute_url);

    // Probably most common case: the standard '/web/image' route.
    // Note that as this controller receive *potentially* an absolute URL,
    // the checked path here could belong to an external website, so trying
    // to match an internal ir.attachment based on it would not make much
    // sense... but this is what we want to do. (main.py:323-352)
    if path.starts_with("/web/image") {
        // Python: `with contextlib.suppress(werkzeug.exceptions.NotFound, MissingError):`
        let via_ir_http: OdooResult<Option<Value>> = async {
            let matched = ret_value(
                env.model("ir.http")
                    .call("_match", &[v!(path.as_str())], &Object::new())
                    .await?,
                "ir.http._match",
            )?;
            // Python: `_, args = request.env['ir.http']._match(path)`
            let args = matched
                .idx(1)
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| OdooError::internal("ir.http._match did not return (endpoint, args)"))?;
            let kwargs = vals! {
                "xmlid": args.get("xmlid").cloned().unwrap_or(Value::Null),
                "res_model": args.get("model").cloned().unwrap_or(v!("ir.attachment")),
                "res_id": args.get("id").cloned().unwrap_or(Value::Null),
            };
            let record = ret_records(
                env.model("ir.binary").call("_find_record", &[], &kwargs).await?,
                "ir.binary._find_record",
            )?;
            if record.model_name() == "ir.attachment" {
                Ok(Some(extract_attachment_info(&record).await?))
            } else {
                Ok(None)
            }
        }
        .await;
        match via_ir_http {
            Ok(Some(result)) => return Ok(result),
            Ok(None) => {}
            // the suppressed NotFound / MissingError
            Err(e) if e.http_status() == 404 => {}
            Err(e) => return Err(e),
        }
    }

    // Probably not a standard case, for example:
    // - A relative src, wrongfully converted as absolute, whose path
    //   actually matches an attachment's url field.
    // - A protocol relative url or a relative url that does not begin with a
    //   `/`, whose path actually matches an attachment's url field.
    // Still possible and valid. And at least useful by compatibility.
    // (main.py:354-362)
    let attachment = get_attachment_by_url(&env, &path).await?;
    if !attachment.is_empty() {
        return extract_attachment_info(&attachment).await;
    }

    Ok(v!({"attachment": Value::Bool(false), "original": Value::Bool(false)}))
}

/// The endpoint of `get_image_info(src='', href_base='')` (main.py:270).
async fn get_image_info_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let src = route_param(&args, "src").and_then(Value::as_str).unwrap_or_default().to_string();
    let href_base = route_param(&args, "href_base").and_then(Value::as_str).unwrap_or_default().to_string();
    let result = get_image_info_core(req, &src, &href_base).await?;
    req.make_json_response(&result, Default::default(), None, 200).await
}

/// The `{'error': ...}` JSON body the upload endpoints return instead of
/// raising (main.py:377, main.py:408).
async fn error_json_response(req: &Request, message: String) -> OdooResult<Response> {
    let result = v!({"error": message});
    req.make_json_response(&result, Default::default(), None, 200).await
}

/// The endpoint of `add_data(...)` (main.py:369).
async fn add_data_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let name = match route_param(&args, "name").and_then(Value::as_str) {
        Some(name) => name.to_string(),
        None => return Err(OdooError::internal("add_data() missing 1 required parameter: 'name'")),
    };
    let data = match route_param(&args, "data").and_then(Value::as_str) {
        Some(data) => data.to_string(),
        None => return Err(OdooError::internal("add_data() missing 1 required parameter: 'data'")),
    };
    let is_image = route_param(&args, "is_image").map(Value::is_truthy).unwrap_or(false);
    let quality = route_param(&args, "quality").and_then(Value::to_f64).unwrap_or(0.0);
    let width = route_param(&args, "width").and_then(Value::to_f64).unwrap_or(0.0);
    let height = route_param(&args, "height").and_then(Value::to_f64).unwrap_or(0.0);
    let res_id = route_param(&args, "res_id").cloned().unwrap_or(Value::Bool(false));
    let res_model = route_param(&args, "res_model").and_then(Value::as_str).unwrap_or("ir.ui.view").to_string();

    let data = b64decode(&data)?;
    let mut name = name;
    let mut data = Some(data);
    if is_image {
        let format_error_msg = uploaded_image_format_error();
        // Python: `try: ... except (ValueError, UserError) as e: return {'error': e.args[0]}`
        // — When UserError thrown, browser considers file input an image but
        // not recognized as such by PIL, eg .webp. The port's ValueError
        // stand-in is the internal error, so both are caught here (see the
        // status file).
        let processed: OdooResult<Option<Vec<u8>>> = async {
            let mimetype = odoo_tools::mimetypes::guess_mimetype(
                data.as_deref().unwrap_or_default(),
                "application/octet-stream",
            );
            if !is_supported_image_mimetype(&mimetype) {
                return Err(OdooError::user(format_error_msg.clone()));
            }
            if name.is_empty() {
                name = format!(
                    "{}-{}{}",
                    chrono::Local::now().naive_local().format("%Y%m%d%H%M%S"),
                    uuid4_str_prefix(),
                    media::supported_image_extension(&mimetype)
                        .expect("a supported mimetype has an extension"),
                );
            }
            // Python: `image_process(data, size=(width, height), quality=quality,
            // verify_resolution=True)`
            let width = width.max(0.0) as u32;
            let height = height.max(0.0) as u32;
            let quality = quality.clamp(0.0, 100.0) as u8;
            odoo_tools::image::image_process(
                data.as_deref().unwrap_or_default(),
                (width, height),
                true,
                quality,
                false,
                "",
                None,
                "",
                0,
            )
        }
        .await;
        match processed {
            Ok(processed) => data = processed,
            Err(e) => {
                return error_json_response(req, e.args().first().map(Value::to_string).unwrap_or_default())
                    .await
            }
        }
    }

    _clean_context(req).await?;
    let env = req.env()?;
    let attachment = attachment_create(
        &env.model("ir.attachment"),
        &name,
        data.as_deref(),
        None,
        &res_id,
        &res_model,
    )
    .await?;
    let info = ret_object(
        attachment.call("_get_media_info", &[], &Object::new()).await?,
        "ir.attachment._get_media_info",
    )?;
    req.make_json_response(&Value::Object(info), Default::default(), None, 200).await
}

/// The endpoint of `add_url(url, res_id=False, res_model='ir.ui.view',
/// **kwargs)` (main.py:394).
async fn add_url_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let url = match route_param(&args, "url").and_then(Value::as_str) {
        Some(url) => url.to_string(),
        None => return Err(OdooError::internal("add_url() missing 1 required parameter: 'url'")),
    };
    let res_id = route_param(&args, "res_id").cloned().unwrap_or(Value::Bool(false));
    let res_model = route_param(&args, "res_model").and_then(Value::as_str).unwrap_or("ir.ui.view").to_string();
    _clean_context(req).await?;
    let env = req.env()?;
    let attachment =
        attachment_create(&env.model("ir.attachment"), "", None, Some(&url), &res_id, &res_model).await?;
    let info = ret_object(
        attachment.call("_get_media_info", &[], &Object::new()).await?,
        "ir.attachment._get_media_info",
    )?;
    req.make_json_response(&Value::Object(info), Default::default(), None, 200).await
}

/// `prepare_attachment_url` of `modify_image` (main.py:410).
async fn prepare_attachment_url(attachment: &Records) -> OdooResult<()> {
    let url = str_arg(&attachment.get("url").await?, "attachment.url")?.to_string();
    // Don't keep url if modifying static attachment because static images
    // are only served from disk and don't fallback to attachments.
    if STATIC_URL_REGEX.is_match(&url) {
        attachment.set("url", Value::Null).await?;
    } else {
        // Uniquify url by adding a path segment with the id before the name.
        // This allows us to keep the unsplash url format so it still reacts
        // to the unsplash beacon.
        // Python: `url_fragments.insert(-1, str(attachment.id))`
        let mut url_fragments: Vec<String> = url.split('/').map(str::to_string).collect();
        let last = url_fragments.len().saturating_sub(1);
        url_fragments.insert(last, attachment.id()?.to_value().to_string());
        attachment.set("url", url_fragments.join("/")).await?;
    }
    Ok(())
}

/// `get_attachment_src` of `modify_image` (main.py:423).
async fn get_attachment_src(attachment: &Records) -> OdooResult<String> {
    if attachment.get("public").await?.is_truthy() {
        return Ok(attachment.get("image_src").await?.to_string());
    }
    attachment.call("generate_access_token", &[], &Object::new()).await?;
    Ok(format!(
        "{}?access_token={}",
        attachment.get("image_src").await?.to_string(),
        attachment.get("access_token").await?.to_string()
    ))
}

/// `get_or_create_modified_attachment` of `modify_image` (main.py:430).
/// `fields` is the attachment data being built (mutated like the Python
/// dict); `res_id` is the route parameter.
async fn get_or_create_modified_attachment(
    attachment: &Records,
    fields: &mut Object,
    res_id: &Value,
) -> OdooResult<Records> {
    let env = attachment.env();
    let res_model = str_arg(fields.req("res_model")?, "fields['res_model']")?.to_string();
    if res_model == "ir.ui.view" {
        fields.insert("res_id".to_string(), Value::Int(0));
    } else if res_id.is_truthy() {
        fields.insert("res_id".to_string(), res_id.clone());
    }
    if str_arg(fields.req("mimetype")?, "fields['mimetype']")? == "image/webp" {
        let name = str_arg(fields.req("name")?, "fields['name']")?;
        fields.insert(
            "name".to_string(),
            Value::from(IMAGE_EXT_REGEX.replace(name, ".webp").into_owned()),
        );
    }

    let existing = get_existing_attachment(&env.model("ir.attachment"), fields).await?;
    if let Some(existing) = existing {
        if !existing.get("url").await?.is_truthy() {
            return Ok(existing);
        }
    }
    // Restricted editors can handle attachments related to records to
    // which they have access.
    // Would user be able to read fields of original record?
    let attachment_res_model = attachment.get("res_model").await?;
    let attachment_res_id = attachment.get("res_id").await?;
    if attachment_res_model.is_truthy() && attachment_res_id.is_truthy() {
        browse_for_access(env, &attachment_res_model, &attachment_res_id)
            .await?
            .check_access("read")
            .await?;
    }

    // Would user be able to write fields of target record?
    // Rights check works with res_id=0 because browse(0) returns an
    // empty record set.
    browse_for_access(env, fields.req("res_model")?, fields.req("res_id")?)
        .await?
        .check_access("write")
        .await?;

    // Sudo because restricted editor will not be able to copy the record
    let new_attachment = attachment.sudo(true).copy(Some(fields.clone())).await?.sudo(false);
    // Override mimetype with SUPERUSER if it was forced to plain text
    let mimetype = str_arg(fields.req("mimetype")?, "fields['mimetype']")?.to_string();
    if new_attachment.get("mimetype").await? == v!("text/plain") && mimetype != "text/plain" {
        // Python: `any(request.env.user.has_group(group)
        //     for group in attachment._get_mimetype_exempt_groups())`
        let groups = ret_value(
            new_attachment.call("_get_mimetype_exempt_groups", &[], &Object::new()).await?,
            "ir.attachment._get_mimetype_exempt_groups",
        )?;
        let mut mimetype_exempt = false;
        if let Some(group_names) = groups.as_slice() {
            for group in group_names {
                if ret_value(
                    env.user().call("has_group", &[group.clone()], &Object::new()).await?,
                    "res.users.has_group",
                )?
                .is_truthy()
                {
                    mimetype_exempt = true;
                    break;
                }
            }
        }
        if !mimetype_exempt {
            env.model("ir.ui.view").sudo(false).check_access("write").await?;
        }
        new_attachment.with_user(SUPERUSER_ID).set("mimetype", mimetype).await?;
    }
    Ok(new_attachment)
}

/// The endpoint of `modify_image(attachment, ...)` (main.py:400): creates a
/// modified copy of an attachment and returns its image_src to be inserted
/// into the DOM.
async fn modify_image_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let res_model = route_param(&args, "res_model").and_then(Value::as_str).map(str::to_string);
    let res_id = route_param(&args, "res_id").cloned().unwrap_or(Value::Null);
    let name = route_param(&args, "name").and_then(Value::as_str).map(str::to_string);
    let data = route_param(&args, "data").and_then(Value::as_str).map(str::to_string);
    let _original_id = route_param(&args, "original_id").cloned().unwrap_or(Value::Null);
    let mimetype = route_param(&args, "mimetype").and_then(Value::as_str).map(str::to_string);
    let alt_data = route_param(&args, "alt_data").and_then(Value::as_object).cloned();
    let alt_images = route_param(&args, "alt_images").and_then(Value::as_object).cloned();

    if let Some(mimetype) = &mimetype {
        if !is_supported_image_mimetype(mimetype) {
            return error_json_response(req, uploaded_image_format_error()).await;
        }
    }

    _clean_context(req).await?;
    let env = req.env()?;
    // Python: `attachment = request.env['ir.attachment'].browse(attachment.id)`
    // — the path argument is the `<model("ir.attachment")>` converter record.
    let attachment_id = path_record_id(route_param(&args, "attachment"))?;
    let attachment = env.model("ir.attachment").browse(attachment_id);

    // Python: `raw = b64decode(data) if data else attachment.raw`
    let raw_value = match data.filter(|data| !data.is_empty()) {
        Some(data) => Value::binary(b64decode(&data)?),
        None => attachment.get("raw").await?,
    };

    // Python: `{'original_id': attachment.id, 'raw': raw, 'type': 'binary',
    //     'res_model': res_model or 'ir.ui.view', 'mimetype': mimetype or
    //     attachment.mimetype, 'name': name or attachment.name, 'res_id': 0}`
    let attachment_mimetype = attachment.get("mimetype").await?;
    let attachment_name = attachment.get("name").await?;
    let mut fields = vals! {
        "original_id": attachment.id()?.to_value(),
        "raw": raw_value,
        "type": "binary",
        "res_model": res_model.unwrap_or_else(|| "ir.ui.view".to_string()),
        "mimetype": mimetype.clone().map(Value::from)
            .unwrap_or(if attachment_mimetype.is_truthy() { attachment_mimetype } else { Value::Null }),
        "name": name.clone().map(Value::from)
            .unwrap_or(if attachment_name.is_truthy() { attachment_name } else { Value::Null }),
        "res_id": Value::Int(0),
    };
    let attachment = get_or_create_modified_attachment(&attachment, &mut fields, &res_id).await?;

    // Python: `if alt_data:` — a non-empty dict
    if let Some(alt_data) = alt_data.filter(|alt_data| !alt_data.is_empty()) {
        for (size, per_type) in &alt_data {
            let per_type = per_type.as_object().cloned().unwrap_or_default();
            let mut reference_id = attachment.id()?.to_value();
            if per_type.get("image/webp").is_some_and(Value::is_truthy) {
                let attachment_name = attachment.get("name").await?;
                let resized = ret_records(
                    attachment
                        .call(
                            "create_unique",
                            &[Value::from_vec([Value::Object(vals! {
                                "name": attachment_name,
                                "description": format!("resize: {size}"),
                                "raw": per_type.get("image/webp").cloned().unwrap_or(Value::Null),
                                "res_id": reference_id.clone(),
                                "res_model": "ir.attachment",
                                "mimetype": "image/webp",
                            })])],
                            &Object::new(),
                        )
                        .await?,
                    "ir.attachment.create_unique",
                )?;
                let resized_record = resized
                    .iter()
                    .next()
                    .ok_or_else(|| OdooError::internal("create_unique gave no record for the webp resize"))?;
                reference_id = resized_record.id()?.to_value();
            }
            if per_type.get("image/jpeg").is_some_and(Value::is_truthy) {
                let name = str_arg(&attachment.get("name").await?, "attachment.name")?.to_string();
                attachment
                    .call(
                        "create_unique",
                        &[Value::from_vec([Value::Object(vals! {
                            "name": WEBP_EXT_REGEX.replace(&name, ".jpg").into_owned(),
                            "description": "format: jpeg",
                            "raw": per_type.get("image/jpeg").cloned().unwrap_or(Value::Null),
                            "res_id": reference_id.clone(),
                            "res_model": "ir.attachment",
                            "mimetype": "image/jpeg",
                        })])],
                        &Object::new(),
                    )
                    .await?;
            }
        }
    }

    if attachment.get("url").await?.is_truthy() {
        prepare_attachment_url(&attachment).await?;
    }

    let mut res = vals! {
        "original": get_attachment_src(&attachment).await?,
        "id": attachment.id()?.to_value(),
    };
    // Python: `if alt_images:` — a non-empty dict
    if let Some(alt_images) = alt_images.filter(|alt_images| !alt_images.is_empty()) {
        for (size, image_b64) in &alt_images {
            let image_b64 = str_arg(image_b64, "alt_images value")?;
            fields.insert("raw".to_string(), Value::binary(b64decode(image_b64)?));
            let variant_attachment =
                get_or_create_modified_attachment(&attachment, &mut fields, &res_id).await?;

            if variant_attachment.get("url").await?.is_truthy() {
                prepare_attachment_url(&variant_attachment).await?;
            }

            res.insert(size.clone(), Value::from(get_attachment_src(&variant_attachment).await?));
        }
    }

    req.make_json_response(&Value::Object(res), Default::default(), None, 200).await
}

/// The endpoint of `save_library_media(media)` (main.py:522): saves images
/// from the media library as new attachments, making them dynamic SVGs if
/// needed.
///
/// ```text
/// media = {
///     <media_id>: {
///         'query': 'space separated search terms',
///         'is_dynamic_svg': True/False,
///         'dynamic_colors': maps color names to their color,
///     }, ...
/// }
/// ```
async fn save_library_media_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let media = match route_param(&args, "media").and_then(Value::as_object) {
        Some(media) => media.clone(),
        None => return Err(OdooError::internal("save_library_media() missing 1 required parameter: 'media'")),
    };
    let env = req.env()?;
    if !ret_value(env.user().call("_is_internal", &[], &Object::new()).await?, "res.users._is_internal")?
        .is_truthy()
    {
        return Err(OdooError::access("Only internal users can save media to the library."));
    }
    let icp = env.model("ir.config_parameter").sudo(true);
    let endpoint_value = ret_value(
        icp.call("get_str", &[v!("html_editor.media_library_endpoint")], &Object::new()).await?,
        "ir.config_parameter.get_str",
    )?;
    let library_endpoint = match endpoint_value.as_str().filter(|endpoint| !endpoint.is_empty()) {
        Some(endpoint) => endpoint.to_string(),
        None => DEFAULT_LIBRARY_ENDPOINT.to_string(),
    };

    let media_ids = media.keys().cloned().collect::<Vec<_>>().join(",");
    let mut params = vals! {"media_ids": media_ids};
    params.insert(
        "dbuuid".to_string(),
        ret_value(
            icp.call("get_str", &[v!("database.uuid")], &Object::new()).await?,
            "ir.config_parameter.get_str",
        )?,
    );
    let response =
        http_client::post(&format!("{library_endpoint}/media-library/1/download_urls"), &params, None).await?;
    if response.status_code != http_client::CODES_OK {
        return Err(OdooError::internal("ERROR: couldn't get download urls from media library."));
    }

    let mut attachments: Vec<Value> = Vec::new();
    for (id, url) in response.json()?.as_object().cloned().unwrap_or_default() {
        let url = str_arg(&url, "media library download url")?.to_string();
        let download = http_client::get(&url, None).await?;
        // Python: `media[id]['query']` — a KeyError when the entry misses it
        let query = str_arg(
            media.get(&id).and_then(|entry| entry.get("query")).unwrap_or(&Value::Null),
            "media[id]['query']",
        )?;
        let name = format!("{query}_{}", url.split('/').next_back().unwrap_or_default());
        // Need to bypass security check to search/write image with mimetype image/svg+xml
        // ok because svgs come from whitelisted origin
        let ir_attachment = env.model("ir.attachment").with_user(SUPERUSER_ID);
        let attachment_data = vals! {
            "name": name,
            "mimetype": download.header("content-type").unwrap_or_default(),
            "public": true,
            "raw": Value::binary(download.content.clone()),
            "res_model": "ir.ui.view",
            "res_id": Value::Int(0),
        };
        let attachment = match get_existing_attachment(&ir_attachment, &attachment_data).await? {
            Some(attachment) => attachment,
            None => ir_attachment.create(vec![attachment_data.clone()]).await?,
        };
        if media
            .get(&id)
            .and_then(|entry| entry.get("is_dynamic_svg"))
            .map(Value::is_truthy)
            .unwrap_or(false)
        {
            // Python: `werkzeug.urls.url_encode(media[id]['dynamic_colors'])`
            let color_params = odoo_http::requestlib::url_encode(
                &media
                    .get(&id)
                    .and_then(|entry| entry.get("dynamic_colors"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default(),
            );
            // Python: `slug = request.env['ir.http']._slug` — the record
            // crosses the dynamic call as the [model, id] pair.
            let slug = ret_value(
                env.model("ir.http")
                    .call(
                        "_slug",
                        &[v!([v!(["ir.attachment", attachment.id()?.to_value()])])],
                        &Object::new(),
                    )
                    .await?,
                "ir.http._slug",
            )?;
            attachment
                .set(
                    "url",
                    format!("/html_editor/shape/illustration/{}?{}", slug.to_string(), color_params),
                )
                .await?;
        }
        let info = ret_object(
            attachment.call("_get_media_info", &[], &Object::new()).await?,
            "ir.attachment._get_media_info",
        )?;
        attachments.push(Value::Object(info));
    }

    req.make_json_response(&Value::from_vec(attachments), Default::default(), None, 200).await
}

/// The endpoint of `shape(module, filename, **kwargs)` (main.py:575):
/// returns a color-customized svg (background shape or illustration).
async fn shape_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let module = match route_param(&args, "module").and_then(Value::as_str) {
        Some(module) => module.to_string(),
        None => return Err(OdooError::internal("shape() missing 1 required parameter: 'module'")),
    };
    let filename = match route_param(&args, "filename").and_then(Value::as_str) {
        Some(filename) => filename.to_string(),
        None => return Err(OdooError::internal("shape() missing 1 required parameter: 'filename'")),
    };
    let kwargs = args.kwargs.clone();
    let env = req.env()?;

    let svg;
    if module == "illustration" {
        // Python: `unslug = request.env['ir.http']._unslug; ...
        // browse(unslug(filename)[1])` — the (xmlid, id) tuple
        let unslug = ret_value(
            env.model("ir.http").call("_unslug", &[v!(filename)], &Object::new()).await?,
            "ir.http._unslug",
        )?;
        let attachment_id = unslug
            .idx(1)
            .and_then(Value::to_i64)
            .ok_or_else(|| OdooError::internal("ir.http._unslug did not return (xmlid, id)"))?;
        let mut attachment = env.model("ir.attachment").sudo(true).browse(attachment_id);
        let request_path = req.path();
        // Python: `not attachment.exists() or attachment.type != 'binary' or
        // not attachment.public or not attachment.url.startswith(path)` —
        // the `or` chain short-circuits on the empty recordset.
        let needs_fallback = attachment.exists().await?.is_empty()
            || str_arg(&attachment.get("type").await?, "attachment.type")? != "binary"
            || !attachment.get("public").await?.is_truthy()
            || !str_arg(&attachment.get("url").await?, "attachment.url")?.starts_with(&request_path);
        if needs_fallback {
            // Fallback to URL lookup to allow using shapes that were
            // imported from data files.
            attachment = env
                .model("ir.attachment")
                .sudo(true)
                .search(
                    &v!([
                        v!(["type", "=", "binary"]),
                        v!(["public", "=", true]),
                        v!(["url", "=", request_path]),
                    ]),
                    0,
                    Some(1),
                    None,
                )
                .await?;
            if attachment.is_empty() {
                return Err(OdooError::missing(NOT_FOUND));
            }
        }

        let mimetype = str_arg(&attachment.get("mimetype").await?, "attachment.mimetype")?.to_string();
        if !SVG_MIMETYPE_REGEX.is_match(&mimetype) {
            // Python: `request.make_response(attachment.raw, [...])` — the
            // raw bytes, not decoded.
            let raw = attachment.get("raw").await?;
            let bytes = raw
                .as_binary()
                .map(|bytes| bytes.to_vec())
                .ok_or_else(|| OdooError::internal("attachment.raw did not return bytes"))?;
            return shape_response(req, bytes, &mimetype).await;
        }

        let raw = attachment.get("raw").await?;
        let bytes = raw
            .as_binary()
            .map(|bytes| bytes.to_vec())
            .ok_or_else(|| OdooError::internal("attachment.raw did not return bytes"))?;
        svg = String::from_utf8(bytes)
            .map_err(|e| OdooError::internal(format!("'utf-8' codec can't decode attachment.raw: {e}")))?;
    } else {
        // Used for compatibility
        let module = if module == "web_editor" { "html_builder".to_string() } else { module };
        svg = get_shape_svg(&module, &["shapes", &filename])?;
    }

    let (next_svg, options) = update_svg_colors(&env, &kwargs, &svg).await?;
    let mut svg = next_svg;
    let flip_value = options.get("flip").cloned().unwrap_or(Value::Bool(false));
    if flip_value.py_eq(&v!("x")) {
        svg = svg.replacen("<svg ", "<svg style=\"transform: scaleX(-1);\" ", 1);
    } else if flip_value.py_eq(&v!("y")) {
        svg = svg.replacen("<svg ", "<svg style=\"transform: scaleY(-1)\" ", 1);
    } else if flip_value.py_eq(&v!("xy")) {
        svg = svg.replacen("<svg ", "<svg style=\"transform: scale(-1)\" ", 1);
    }

    // Python: `float(options.get('shapeAnimationSpeed', 0.0))`
    let speed_value = options.get("shapeAnimationSpeed").cloned().unwrap_or(Value::Float(0.0));
    let shape_animation_speed = speed_value.to_f64().ok_or_else(|| {
        OdooError::internal(format!("could not convert string to float: '{}'", speed_value.py_repr()))
    })?;
    if shape_animation_speed != 0.0 {
        svg = replace_animation_duration(shape_animation_speed, &svg);
    }
    shape_response(req, svg, "image/svg+xml").await
}

/// The endpoint of `image_shape(module, filename, img_key, **kwargs)`
/// (main.py:631).
async fn image_shape_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let module = match route_param(&args, "module").and_then(Value::as_str) {
        Some(module) => module.to_string(),
        None => return Err(OdooError::internal("image_shape() missing 1 required parameter: 'module'")),
    };
    let filename = match route_param(&args, "filename").and_then(Value::as_str) {
        Some(filename) => filename.to_string(),
        None => return Err(OdooError::internal("image_shape() missing 1 required parameter: 'filename'")),
    };
    let img_key = match route_param(&args, "img_key").and_then(Value::as_str) {
        Some(img_key) => img_key.to_string(),
        None => return Err(OdooError::internal("image_shape() missing 1 required parameter: 'img_key'")),
    };
    let env = req.env()?;
    // Used for compatibility
    let module = if module == "web_editor" { "html_builder".to_string() } else { module };
    let svg = get_shape_svg(&module, &["image_shapes", &filename])?;

    let record = ret_records(
        env.model("ir.binary").call("_find_record", &[v!(img_key)], &Object::new()).await?,
        "ir.binary._find_record",
    )?;
    // Python: `stream = request.env['ir.binary']._get_image_stream_from(record)` —
    // the record crosses the dynamic call as the [model, id] pair, the
    // stream as an `odoo::tokens` object token.
    let stream_value = ret_value(
        env.model("ir.binary")
            .call(
                "_get_image_stream_from",
                &[v!([record.model_name(), record.id()?.to_value()])],
                &Object::new(),
            )
            .await?,
        "ir.binary._get_image_stream_from",
    )?;
    let stream = from_token::<Stream>(&stream_value)
        .ok_or_else(|| OdooError::internal("ir.binary._get_image_stream_from did not return a Stream token"))?;
    if matches!(stream.type_, StreamType::Url) {
        return stream.get_response(req, None, None, None).await;
    }

    let image = stream.read()?;
    let mimetype = record.get("mimetype").await?.to_string();
    let svg = make_shaped_image(&env, &svg, &image, &mimetype, &args.kwargs).await?;
    shape_response(req, svg, "image/svg+xml").await
}

/// The endpoint of `image_shape_url(module, filename, image_url=None,
/// **kwargs)` (main.py:650): return a shape SVG filled with the image found
/// at ``image_url``.
///
/// :param str module: module containing the shape SVG
/// :param str filename: shape SVG path inside the module image shapes
/// :param str image_url: URL of an image hosted on the website images API
/// :return: HTTP response containing the generated SVG
async fn image_shape_url_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let module = match route_param(&args, "module").and_then(Value::as_str) {
        Some(module) => module.to_string(),
        None => {
            return Err(OdooError::internal("image_shape_url() missing 1 required parameter: 'module'"))
        }
    };
    let filename = match route_param(&args, "filename").and_then(Value::as_str) {
        Some(filename) => filename.to_string(),
        None => {
            return Err(OdooError::internal("image_shape_url() missing 1 required parameter: 'filename'"))
        }
    };
    let image_url = route_param(&args, "image_url").and_then(Value::as_str).unwrap_or_default().to_string();
    if image_url.is_empty() || !image_url.starts_with(API_WEBSITE_IMAGES_URL) {
        return Err(OdooError::user(BAD_REQUEST));
    }
    let env = req.env()?;
    let svg = get_shape_svg(&module, &["image_shapes", &filename])?;

    // Python: `try: response = requests.get(image_url, timeout=10);
    // response.raise_for_status() except requests.RequestException: NotFound()`
    let response = match http_client::get(&image_url, Some(10.0)).await {
        Ok(response) => match response.raise_for_status() {
            Ok(()) => response,
            Err(_) => return Err(OdooError::missing(NOT_FOUND)),
        },
        Err(_) => return Err(OdooError::missing(NOT_FOUND)),
    };
    let mimetype = response.header("Content-Type").unwrap_or_default().to_string();
    let image = response.content.clone();
    if !is_supported_image_mimetype(&mimetype) {
        return Err(OdooError::user(BAD_REQUEST));
    }
    let svg = make_shaped_image(&env, &svg, &image, &mimetype, &args.kwargs).await?;
    shape_response(req, svg, "image/svg+xml").await
}

/// The endpoint of `generate_text(prompt, conversation_history)`
/// (main.py:680).
async fn generate_text_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let prompt = match route_param(&args, "prompt").and_then(Value::as_str) {
        Some(prompt) => prompt.to_string(),
        None => return Err(OdooError::internal("generate_text() missing 1 required parameter: 'prompt'")),
    };
    let conversation_history = route_param(&args, "conversation_history").cloned().unwrap_or(Value::Null);
    let env = req.env()?;
    if !ret_value(env.user().call("_is_internal", &[], &Object::new()).await?, "res.users._is_internal")?
        .is_truthy()
    {
        return Err(OdooError::access("Only internal users can use AI text generation."));
    }
    // Python: `try: ... except requests.RequestException: UserError("Oops, ...")`
    // — the port maps every error of the seam onto the unreachable-AI
    // UserError (the seam cannot separate RequestException from the iap
    // protocol errors yet — see the status file).
    let attempted = (|| async {
        let icp = env.model("ir.config_parameter").sudo(true);
        let endpoint_value = ret_value(
            icp.call("get_str", &[v!("html_editor.olg_api_endpoint")], &Object::new()).await?,
            "ir.config_parameter.get_str",
        )?;
        let olg_api_endpoint = match endpoint_value.as_str().filter(|endpoint| !endpoint.is_empty()) {
            Some(endpoint) => endpoint.to_string(),
            None => DEFAULT_OLG_ENDPOINT.to_string(),
        };
        let database_id = ret_value(
            icp.call("get_str", &[v!("database.uuid")], &Object::new()).await?,
            "ir.config_parameter.get_str",
        )?;
        // Python: `conversation_history or []`
        let history =
            if conversation_history.is_truthy() { conversation_history.clone() } else { v!([]) };
        iap_jsonrpc(
            &format!("{olg_api_endpoint}/api/olg/1/chat"),
            vals! {
                "prompt": prompt,
                "conversation_history": history,
                "database_id": database_id,
            },
            30.0,
        )
        .await
    })()
    .await;
    let response = match attempted {
        Ok(response) => response,
        Err(_) => return Err(OdooError::user("Oops, it looks like our AI is unreachable!")),
    };
    let status = str_arg(response.get("status").unwrap_or(&Value::Null), "response['status']")?;
    if status == "success" {
        let content = response.get("content").cloned().unwrap_or(Value::Null);
        req.make_json_response(&content, Default::default(), None, 200).await
    } else if status == "error_prompt_too_long" {
        Err(OdooError::user("Sorry, your prompt is too long. Try to say it in fewer words."))
    } else if status == "limit_call_reached" {
        Err(OdooError::user(
            "You have reached the maximum number of requests for this service. Try again later.",
        ))
    } else {
        Err(OdooError::user("Sorry, we could not generate a response. Please try again later."))
    }
}

/// The endpoint of `google_translate(originalText, targetLang)`
/// (main.py:704).
async fn google_translate_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let original_text = match route_param(&args, "originalText").and_then(Value::as_str) {
        Some(text) => text.to_string(),
        None => {
            return Err(OdooError::internal("google_translate() missing 1 required parameter: 'originalText'"))
        }
    };
    let target_lang = match route_param(&args, "targetLang").and_then(Value::as_str) {
        Some(lang) => lang.to_string(),
        None => {
            return Err(OdooError::internal("google_translate() missing 1 required parameter: 'targetLang'"))
        }
    };
    let env = req.env()?;
    if !ret_value(env.user().call("_is_internal", &[], &Object::new()).await?, "res.users._is_internal")?
        .is_truthy()
    {
        return Err(OdooError::access("Only internal users can use the translation service."));
    }
    // Python: `try: ... except requests.RequestException: UserError("Oops, ...")`
    let attempted = (|| async {
        let icp = env.model("ir.config_parameter").sudo(true);
        let gtl_api_endpoint = DEFAULT_OTS_ENDPOINT.to_string();
        let db_uuid = ret_value(
            icp.call("get_str", &[v!("database.uuid")], &Object::new()).await?,
            "ir.config_parameter.get_str",
        )?;
        iap_jsonrpc(
            &format!("{gtl_api_endpoint}/api/html_editor_translate/1/google_translate"),
            vals! {
                "original_text": original_text,
                "target_lang": target_lang,
                "db_uuid": db_uuid,
            },
            30.0,
        )
        .await
    })()
    .await;
    let response = match attempted {
        Ok(response) => response,
        Err(_) => {
            return Err(OdooError::user("Oops, it looks like google translation service is unreachable!"))
        }
    };
    let status = str_arg(response.get("status").unwrap_or(&Value::Null), "response['status']")?;
    if status == "success" {
        let result = vals! {
            "translated_text": response.get("translated_text").cloned().unwrap_or(Value::Null),
            "isError": false,
        };
        req.make_json_response(&Value::Object(result), Default::default(), None, 200).await
    } else if status == "limit_call_reached" {
        Err(OdooError::user(
            "You have reached the maximum number of requests for this service. Try again later.",
        ))
    } else if status == "text_too_long" {
        Err(OdooError::user(
            "The text you are trying to translate is too long. Please select less text and try it again.",
        ))
    } else {
        Err(OdooError::user("Sorry, we could not translate the text. Please try again later."))
    }
}

/// The endpoint of `get_ice_servers()` (main.py:728).
async fn get_ice_servers_endpoint(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let servers = ret_value(
        env.model("mail.ice.server").call("_get_ice_servers", &[], &Object::new()).await?,
        "mail.ice.server._get_ice_servers",
    )?;
    req.make_json_response(&servers, Default::default(), None, 200).await
}

/// The endpoint of `bus_broadcast(model_name, field_name, res_id, bus_data)`
/// (main.py:732).
async fn bus_broadcast_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let model_name = match route_param(&args, "model_name").and_then(Value::as_str) {
        Some(name) => name.to_string(),
        None => return Err(OdooError::internal("bus_broadcast() missing 1 required parameter: 'model_name'")),
    };
    let field_name = match route_param(&args, "field_name").and_then(Value::as_str) {
        Some(name) => name.to_string(),
        None => return Err(OdooError::internal("bus_broadcast() missing 1 required parameter: 'field_name'")),
    };
    let res_id = route_param(&args, "res_id").cloned().unwrap_or(Value::Null);
    let bus_data = route_param(&args, "bus_data").cloned().unwrap_or(Value::Null);
    let env = req.env()?;

    // Python: `document = request.env[model_name].browse([res_id])` then
    // `(request.db, ..., int(res_id))` — a non-number is the `int()` error.
    let res_id_int = res_id.to_i64().ok_or_else(|| {
        OdooError::internal(format!("invalid literal for int() with base 10: {}", res_id.py_repr()))
    })?;
    let document = env.model(&model_name).browse([res_id_int]);

    document.check_access("read").await?;
    document.check_access("write").await?;
    // Python: `if field := document._fields.get(field_name):`
    if let Some(field) = document.class().field(&field_name) {
        document.check_field_access(field, "read").await?;
        document.check_field_access(field, "write").await?;
    }

    // Python: `(request.db, 'editor_collaboration', model_name, field_name,
    // int(res_id))` — `request.db` of a request without a database travels
    // as `False` (the same shape the tools unit uses).
    let db_value = req.db().map(Value::from).unwrap_or(Value::Bool(false));
    let base_channel = Value::from_vec([
        db_value,
        v!("editor_collaboration"),
        Value::from(model_name.clone()),
        Value::from(field_name.clone()),
        Value::Int(res_id_int),
    ]);
    // Python: `for data in bus_data if isinstance(bus_data, list) else [bus_data]:`
    let datas: Vec<Value> = match bus_data.as_slice() {
        Some(items) => items.to_vec(),
        None => vec![bus_data],
    };
    for data in datas {
        let mut data = match data.as_object() {
            Some(data) => data.clone(),
            None => {
                return Err(OdooError::internal(format!(
                    "expected a dict for the bus_data items, got {}",
                    data.type_name()
                )))
            }
        };
        data.insert("model_name".to_string(), Value::from(model_name.clone()));
        data.insert("field_name".to_string(), Value::from(field_name.clone()));
        data.insert("res_id".to_string(), res_id.clone());
        // Python: `if to_peer_id := data.get('toPeerId'): channel =
        // (*base_channel, str(to_peer_id)) else: channel = base_channel`
        let channel = match data.get("toPeerId").filter(|peer| peer.is_truthy()) {
            Some(to_peer_id) => {
                // Python: `channel = (*base_channel, str(to_peer_id))`
                let mut channel = base_channel.as_slice().unwrap_or_default().to_vec();
                channel.push(Value::from(to_peer_id.to_string()));
                Value::from_vec(channel)
            }
            None => base_channel.clone(),
        };
        env.model("bus.bus")
            .call("_sendone", &[channel, v!("editor_collaboration"), Value::Object(data)], &Object::new())
            .await?;
    }
    // Python: the method returns None
    req.make_json_response(&Value::Null, Default::default(), None, 200).await
}

/// `link_preview_metadata(preview_url)` (main.py:751), the
/// `/html_editor/link_preview_external` route.
async fn link_preview_metadata_core(_req: &Request, preview_url: &str) -> OdooResult<Value> {
    let mut link_preview_data = get_link_preview_from_url(preview_url).await?;
    if link_preview_data.is_truthy() {
        // Python: `if link_preview_data.get('og_description'):`
        let description = link_preview_data.get("og_description").cloned().unwrap_or(Value::Null);
        if description.is_truthy() {
            // Python: `html.fromstring(...).text_content()`
            let text = str_arg(&description, "og_description")?;
            let (dom, root, _) = odoo_tools::mail::fromstring(text)?;
            if let Some(data) = link_preview_data.as_object_mut() {
                data.insert("og_description".to_string(), Value::from(dom.text_content(root)));
            }
        }
    }
    Ok(link_preview_data)
}

async fn link_preview_metadata_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let preview_url = match route_param(&args, "preview_url").and_then(Value::as_str) {
        Some(url) => url.to_string(),
        None => {
            return Err(OdooError::internal(
                "link_preview_metadata() missing 1 required parameter: 'preview_url'",
            ))
        }
    };
    let result = link_preview_metadata_core(req, &preview_url).await?;
    req.make_json_response(&result, Default::default(), None, 200).await
}

/// The endpoint of `link_preview_metadata_internal(preview_url)`
/// (main.py:758), the `/html_editor/link_preview_internal` route.
async fn link_preview_metadata_internal_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let preview_url = match route_param(&args, "preview_url").and_then(Value::as_str) {
        Some(url) => url.to_string(),
        None => {
            return Err(OdooError::internal(
                "link_preview_metadata_internal() missing 1 required parameter: 'preview_url'",
            ))
        }
    };
    // Python wraps the body in `try:` with `except MissingError` and
    // `except Exception` — the port runs it as an inner result and maps the
    // errors the same way (the port's NotFound and MissingError are both the
    // MissingError kind — see the status file).
    let attempted: OdooResult<Value> = async {
        let env = req.env()?;
        let actions_model = env.model("ir.actions.actions");
        let context = env.context().clone();
        let parsed_path = urlparse_path(&preview_url);
        let words: Vec<&str> = parsed_path.trim_matches('/').split('/').collect();
        let last_segment = words.last().copied().unwrap_or_default();

        // Python: `last_segment.isnumeric()` — the ASCII digits (the record
        // ids are ASCII; Python's isnumeric() accepts unicode digits too —
        // see the status file).
        let is_numeric = !last_segment.is_empty() && last_segment.chars().all(|c| c.is_ascii_digit());
        let is_odoo_path = parsed_path.starts_with("/odoo")
            || parsed_path.starts_with("/web")
            || parsed_path.starts_with("/@/");
        if !(is_numeric && is_odoo_path) {
            // this could be a frontend or an external page
            let link_preview_data = link_preview_metadata_core(req, &preview_url).await?;
            let mut result = Object::new();
            if link_preview_data.is_truthy() {
                let description =
                    link_preview_data.get("og_description").cloned().unwrap_or(Value::Null);
                if description.is_truthy() {
                    result.insert("description".to_string(), description);
                }
            }
            return Ok(Value::Object(result));
        }

        // Python: `record_id = int(words.pop()); action_name = words.pop()`
        let mut words = words;
        let record_id_str = words.pop().unwrap_or_default();
        let record_id = record_id_str.parse::<i64>().map_err(|_| {
            OdooError::internal(format!("invalid literal for int() with base 10: '{record_id_str}'"))
        })?;
        let action_name = words.pop().unwrap_or_default().to_string();

        let model = if (action_name.starts_with("m-") || action_name.contains('.'))
            && env.contains_model(&action_name)
            && !env.try_model(&action_name)?.class().meta.abstract_
        {
            // if path format is `odoo/<model>/<record_id>` so we use
            // `action_name` as model name. Python: `model_name =
            // action_name.removeprefix('m-')`
            let model_name = action_name.strip_prefix("m-").unwrap_or(&action_name).to_string();
            env.model(&model_name).with_context(ContextReplace(context.clone()))
        } else {
            let action = actions_model
                .sudo(true)
                .search(&v!([v!(["path", "=", action_name.as_str()])]), 0, None, None)
                .await?;
            if action.is_empty() {
                return Ok(v!({"error_msg": format!(
                    "Action {action_name} not found, link preview is not available, please check your url is correct"
                )}));
            }
            let action_type = action.get("type").await?.to_string();
            if action_type != "ir.actions.act_window" {
                return Ok(v!({"other_error_msg": format!(
                    "Action {action_name} is not a window action, link preview is not available"
                )}));
            }
            let action_sudo = env.model(&action_type).sudo(true).browse([action.id()?]);
            let res_model =
                str_arg(&action_sudo.get("res_model").await?, "action.res_model")?.to_string();
            env.model(&res_model).with_context(ContextReplace(context.clone()))
        };

        let record = model.browse([record_id]);

        // Python: `'description' if 'description' in record else None` —
        // `in` on a recordset tests the fields of the model.
        let description_field = record.class().field("description").map(|_| "description");
        let name_field = if record.class().field("link_preview_name").is_some() {
            "link_preview_name"
        } else {
            "display_name"
        };

        let mut read_fields: Vec<&str> = Vec::new();
        if let Some(description_field) = description_field {
            read_fields.push(description_field);
        }
        read_fields.push(name_field);
        record.read(Some(read_fields.as_slice()), "_classic_read").await?;

        let mut result = Object::new();
        result.insert(name_field.to_string(), record.get(name_field).await?);

        if let Some(description_field) = description_field {
            let description = record.get(description_field).await?;
            let text = if description.is_truthy() {
                let html_text = str_arg(&description, "description")?;
                let (dom, root, _) = odoo_tools::mail::fromstring(html_text)?;
                Value::from(dom.text_content(root))
            } else {
                v!("")
            };
            result.insert(description_field.to_string(), text);
        }

        Ok(Value::Object(result))
    }
    .await;
    match attempted {
        Ok(result) => req.make_json_response(&result, Default::default(), None, 200).await,
        Err(e) if e.exception_type() == "MissingError" => {
            let result = v!({"error_msg": format!(
                "Link preview is not available because {e}, please check if your url is correct"
            )});
            req.make_json_response(&result, Default::default(), None, 200).await
        }
        // catch all other exceptions and return the error message to display
        // in the console but not blocking the flow
        Err(e) => {
            let result = v!({"other_error_msg": e.to_string()});
            req.make_json_response(&result, Default::default(), None, 200).await
        }
    }
}

/// The endpoint of `media_library_search(**params)` (main.py:819).
async fn media_library_search_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    if !ret_value(env.user().call("_is_internal", &[], &Object::new()).await?, "res.users._is_internal")?
        .is_truthy()
    {
        return Err(OdooError::access("Only internal users can search the media library."));
    }
    let icp = env.model("ir.config_parameter").sudo(true);
    let endpoint_value = ret_value(
        icp.call("get_str", &[v!("html_editor.media_library_endpoint")], &Object::new()).await?,
        "ir.config_parameter.get_str",
    )?;
    let endpoint = match endpoint_value.as_str().filter(|endpoint| !endpoint.is_empty()) {
        Some(endpoint) => endpoint.to_string(),
        None => DEFAULT_LIBRARY_ENDPOINT.to_string(),
    };
    let mut params = args.kwargs.clone();
    params.insert(
        "dbuuid".to_string(),
        ret_value(
            icp.call("get_str", &[v!("database.uuid")], &Object::new()).await?,
            "ir.config_parameter.get_str",
        )?,
    );
    let response = http_client::post(&format!("{endpoint}/media-library/1/search"), &params, Some(5.0)).await?;
    if response.status_code == http_client::CODES_OK
        && response.header("content-type") == Some("application/json")
    {
        let json = response.json()?;
        req.make_json_response(&json, Default::default(), None, 200).await
    } else {
        let result = v!({"error": response.status_code});
        req.make_json_response(&result, Default::default(), None, 200).await
    }
}

/// The endpoint of `icons_search(needle='')` (main.py:832): search icons by
/// name and tags.
///
/// :param str needle: the search term. When empty, every icon is returned,
///     which also provides a plain list of all available icons.
/// :returns: a list of ``{name, has_fill}`` dicts, tags excluded.
async fn icons_search_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let needle = args.kwargs.opt_str("needle")?.unwrap_or_default().to_string();
    let env = req.env()?;
    let mut icons: Vec<Value> = Vec::new();
    for name in search_icons(&env, &needle).await? {
        let has_fill = icon_has_fill(&name)?;
        icons.push(v!({"name": name, "has_fill": has_fill}));
    }
    req.make_json_response(&Value::from_vec(icons), Default::default(), None, 200).await
}

// ---------------------------------------------------------------------------
// The routes of the file, in the order of the Python decorators
// ---------------------------------------------------------------------------

/// The `@route('/html_editor/attachment/remove', type='jsonrpc', auth='user',
/// website=True)` route of `remove`.
fn remove_route() -> Vec<Route> {
    make_route(
        &["/html_editor/attachment/remove"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("website", true),
        // Python: `def remove(self, ids, **kwargs)`
        None,
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.remove>",
        endpoint_of!(remove_endpoint),
    )
}

/// The `@route(['/web_editor/get_image_info', '/html_editor/get_image_info'],
/// type='jsonrpc', auth='user', website=True)` route of `get_image_info`.
fn get_image_info_route() -> Vec<Route> {
    make_route(
        &["/web_editor/get_image_info", "/html_editor/get_image_info"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("website", true),
        // Python: `def get_image_info(self, src='', href_base='')`
        Some(&["src", "href_base"]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.get_image_info>",
        endpoint_of!(get_image_info_endpoint),
    )
}

/// The `@route(['/web_editor/attachment/add_data',
/// '/html_editor/attachment/add_data'], type='jsonrpc', auth='user',
/// methods=['POST'], website=True)` route of `add_data`.
fn add_data_route() -> Vec<Route> {
    make_route(
        &["/web_editor/attachment/add_data", "/html_editor/attachment/add_data"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("methods", ["POST"])
            .set_option("website", true),
        // Python: `def add_data(self, name, data, is_image, quality=0,
        // width=0, height=0, res_id=False, res_model='ir.ui.view', **kwargs)`
        None,
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.add_data>",
        endpoint_of!(add_data_endpoint),
    )
}

/// The `@route(['/web_editor/attachment/add_url',
/// '/html_editor/attachment/add_url'], type='jsonrpc', auth='user',
/// methods=['POST'], website=True)` route of `add_url`.
fn add_url_route() -> Vec<Route> {
    make_route(
        &["/web_editor/attachment/add_url", "/html_editor/attachment/add_url"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("methods", ["POST"])
            .set_option("website", true),
        // Python: `def add_url(self, url, res_id=False,
        // res_model='ir.ui.view', **kwargs)`
        None,
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.add_url>",
        endpoint_of!(add_url_endpoint),
    )
}

/// The `@route(['/web_editor/modify_image/<model("ir.attachment"):attachment>',
/// '/html_editor/modify_image/<model("ir.attachment"):attachment>'],
/// type="jsonrpc", auth="user", website=True)` route of `modify_image`.
fn modify_image_route() -> Vec<Route> {
    make_route(
        &[
            "/web_editor/modify_image/<model(\"ir.attachment\"):attachment>",
            "/html_editor/modify_image/<model(\"ir.attachment\"):attachment>",
        ],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("website", true),
        // Python: `def modify_image(self, attachment, res_model=None,
        // res_id=None, name=None, data=None, original_id=None, mimetype=None,
        // alt_data=None, alt_images=None)` — no `**kwargs`
        Some(&[
            "attachment",
            "res_model",
            "res_id",
            "name",
            "data",
            "original_id",
            "mimetype",
            "alt_data",
            "alt_images",
        ]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.modify_image>",
        endpoint_of!(modify_image_endpoint),
    )
}

/// The `@route(['/web_editor/save_library_media',
/// '/html_editor/save_library_media'], type='jsonrpc', auth='user',
/// methods=['POST'])` route of `save_library_media`.
fn save_library_media_route() -> Vec<Route> {
    make_route(
        &["/web_editor/save_library_media", "/html_editor/save_library_media"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("methods", ["POST"]),
        // Python: `def save_library_media(self, media)`
        Some(&["media"]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.save_library_media>",
        endpoint_of!(save_library_media_endpoint),
    )
}

/// The `@route(['/web_editor/shape/<module>/<path:filename>',
/// '/html_editor/shape/<module>/<path:filename>'], type='http',
/// auth="public", website=True)` route of `shape`.
fn shape_route() -> Vec<Route> {
    make_route(
        &["/web_editor/shape/<module>/<path:filename>", "/html_editor/shape/<module>/<path:filename>"],
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("website", true),
        // Python: `def shape(self, module, filename, **kwargs)`
        None,
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.shape>",
        endpoint_of!(shape_endpoint),
    )
}

/// The `@route(['/web_editor/image_shape/<string:img_key>/<module>/<path:filename>',
/// '/html_editor/image_shape/<string:img_key>/<module>/<path:filename>'],
/// type='http', auth="public", website=True)` route of `image_shape`.
fn image_shape_route() -> Vec<Route> {
    make_route(
        &[
            "/web_editor/image_shape/<string:img_key>/<module>/<path:filename>",
            "/html_editor/image_shape/<string:img_key>/<module>/<path:filename>",
        ],
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("website", true),
        // Python: `def image_shape(self, module, filename, img_key, **kwargs)`
        None,
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.image_shape>",
        endpoint_of!(image_shape_endpoint),
    )
}

/// The `@route('/html_editor/image_shape_url/<module>/<path:filename>',
/// type='http', auth="user", website=True)` route of `image_shape_url`.
fn image_shape_url_route() -> Vec<Route> {
    make_route(
        &["/html_editor/image_shape_url/<module>/<path:filename>"],
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "user")
            .set_option("website", true),
        // Python: `def image_shape_url(self, module, filename, image_url=None, **kwargs)`
        None,
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.image_shape_url>",
        endpoint_of!(image_shape_url_endpoint),
    )
}

/// The `@route(["/web_editor/generate_text", "/html_editor/generate_text"],
/// type="jsonrpc", auth="user")` route of `generate_text`.
fn generate_text_route() -> Vec<Route> {
    make_route(
        &["/web_editor/generate_text", "/html_editor/generate_text"],
        RoutingOpts::new().set_option("type", "jsonrpc").set_option("auth", "user"),
        // Python: `def generate_text(self, prompt, conversation_history)`
        Some(&["prompt", "conversation_history"]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.generate_text>",
        endpoint_of!(generate_text_endpoint),
    )
}

/// The `@route(["/web_editor/google_translate",
/// "/html_editor/google_translate"], type="jsonrpc", auth="user")` route of
/// `google_translate`.
fn google_translate_route() -> Vec<Route> {
    make_route(
        &["/web_editor/google_translate", "/html_editor/google_translate"],
        RoutingOpts::new().set_option("type", "jsonrpc").set_option("auth", "user"),
        // Python: `def google_translate(self, originalText, targetLang)`
        Some(&["originalText", "targetLang"]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.google_translate>",
        endpoint_of!(google_translate_endpoint),
    )
}

/// The `@route(["/web_editor/get_ice_servers",
/// "/html_editor/get_ice_servers"], type='jsonrpc', auth="user")` route of
/// `get_ice_servers`.
fn get_ice_servers_route() -> Vec<Route> {
    make_route(
        &["/web_editor/get_ice_servers", "/html_editor/get_ice_servers"],
        RoutingOpts::new().set_option("type", "jsonrpc").set_option("auth", "user"),
        // Python: `def get_ice_servers(self)` — no parameter at all
        Some(&[]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.get_ice_servers>",
        endpoint_of!(get_ice_servers_endpoint),
    )
}

/// The `@route(["/web_editor/bus_broadcast",
/// "/html_editor/bus_broadcast"], type='jsonrpc', auth="user")` route of
/// `bus_broadcast`.
fn bus_broadcast_route() -> Vec<Route> {
    make_route(
        &["/web_editor/bus_broadcast", "/html_editor/bus_broadcast"],
        RoutingOpts::new().set_option("type", "jsonrpc").set_option("auth", "user"),
        // Python: `def bus_broadcast(self, model_name, field_name, res_id, bus_data)`
        Some(&["model_name", "field_name", "res_id", "bus_data"]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.bus_broadcast>",
        endpoint_of!(bus_broadcast_endpoint),
    )
}

/// The `@route('/html_editor/link_preview_external', type="jsonrpc",
/// auth="public", methods=['POST'])` route of `link_preview_metadata`.
fn link_preview_metadata_route() -> Vec<Route> {
    make_route(
        &["/html_editor/link_preview_external"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("methods", ["POST"]),
        // Python: `def link_preview_metadata(self, preview_url)`
        Some(&["preview_url"]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.link_preview_metadata>",
        endpoint_of!(link_preview_metadata_endpoint),
    )
}

/// The `@route('/html_editor/link_preview_internal', type="jsonrpc",
/// auth="user", methods=['POST'])` route of `link_preview_metadata_internal`.
fn link_preview_metadata_internal_route() -> Vec<Route> {
    make_route(
        &["/html_editor/link_preview_internal"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("methods", ["POST"]),
        // Python: `def link_preview_metadata_internal(self, preview_url)`
        Some(&["preview_url"]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.link_preview_metadata_internal>",
        endpoint_of!(link_preview_metadata_internal_endpoint),
    )
}

/// The `@route(['/html_editor/media_library_search'], type='jsonrpc',
/// auth="user", website=True)` route of `media_library_search`.
fn media_library_search_route() -> Vec<Route> {
    make_route(
        &["/html_editor/media_library_search"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("website", true),
        // Python: `def media_library_search(self, **params)`
        None,
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.media_library_search>",
        endpoint_of!(media_library_search_endpoint),
    )
}

/// The `@route('/html_editor/icons_search', type='jsonrpc', auth='user',
/// readonly=True)` route of `icons_search`.
fn icons_search_route() -> Vec<Route> {
    make_route(
        &["/html_editor/icons_search"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "user")
            .set_option("readonly", true),
        // Python: `def icons_search(self, needle='')`
        Some(&["needle"]),
        "<function odoo.addons.html_editor.controllers.main.HTML_Editor.icons_search>",
        endpoint_of!(icons_search_endpoint),
    )
}

/// The routes of this file, in the order of the Python decorators, for
/// `controllers::defs()`.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(remove_route());
    routes.extend(get_image_info_route());
    routes.extend(add_data_route());
    routes.extend(add_url_route());
    routes.extend(modify_image_route());
    routes.extend(save_library_media_route());
    routes.extend(shape_route());
    routes.extend(image_shape_route());
    routes.extend(image_shape_url_route());
    routes.extend(generate_text_route());
    routes.extend(google_translate_route());
    routes.extend(get_ice_servers_route());
    routes.extend(bus_broadcast_route());
    routes.extend(link_preview_metadata_route());
    routes.extend(link_preview_metadata_internal_route());
    routes.extend(media_library_search_route());
    routes.extend(icons_search_route());
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, Readonly, RouteType};

    /// The routes of the unit, in the Python decorator order, with the
    /// metadata of each `@route`.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        let get = |path: &str| routes.iter().find(|route| route.path == path);

        // @route('/html_editor/attachment/remove', type='jsonrpc', auth='user', website=True)
        let route = get("/html_editor/attachment/remove").expect("remove route");
        assert!(route.methods.is_empty());
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));
        assert_eq!(route.routing.get("website"), Some(&Value::Bool(true)));

        // @route(['/web_editor/get_image_info', '/html_editor/get_image_info'],
        //     type='jsonrpc', auth='user', website=True)
        let route = get("/web_editor/get_image_info").expect("get_image_info route");
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));
        let route = get("/html_editor/get_image_info").expect("get_image_info second path");
        assert!(matches!(route.type_, RouteType::JsonRpc));

        // @route(['/web_editor/attachment/add_data',
        //     '/html_editor/attachment/add_data'], type='jsonrpc', auth='user',
        //     methods=['POST'], website=True)
        for path in ["/web_editor/attachment/add_data", "/html_editor/attachment/add_data"] {
            let route = get(path).expect("add_data route");
            assert_eq!(route.methods, &["POST"]);
            assert!(matches!(route.type_, RouteType::JsonRpc));
            assert!(matches!(route.auth, Auth::User));
            assert_eq!(route.routing.get("website"), Some(&Value::Bool(true)));
        }

        // @route(['/web_editor/attachment/add_url',
        //     '/html_editor/attachment/add_url'], same decorator)
        for path in ["/web_editor/attachment/add_url", "/html_editor/attachment/add_url"] {
            let route = get(path).expect("add_url route");
            assert_eq!(route.methods, &["POST"]);
            assert!(matches!(route.auth, Auth::User));
        }

        // @route(['/web_editor/modify_image/<model("ir.attachment"):attachment>',
        //     '/html_editor/modify_image/...'], type="jsonrpc", auth="user", website=True)
        for path in [
            "/web_editor/modify_image/<model(\"ir.attachment\"):attachment>",
            "/html_editor/modify_image/<model(\"ir.attachment\"):attachment>",
        ] {
            let route = get(path).expect("modify_image route");
            assert!(matches!(route.type_, RouteType::JsonRpc));
            assert!(matches!(route.auth, Auth::User));
            assert_eq!(route.routing.get("website"), Some(&Value::Bool(true)));
        }

        // @route(['/web_editor/save_library_media',
        //     '/html_editor/save_library_media'], type='jsonrpc', auth='user',
        //     methods=['POST']) — no website flag
        for path in ["/web_editor/save_library_media", "/html_editor/save_library_media"] {
            let route = get(path).expect("save_library_media route");
            assert_eq!(route.methods, &["POST"]);
            assert!(matches!(route.auth, Auth::User));
            assert_eq!(route.routing.get("website"), None);
        }

        // @route(['/web_editor/shape/<module>/<path:filename>', ...],
        //     type='http', auth="public", website=True)
        for path in
            ["/web_editor/shape/<module>/<path:filename>", "/html_editor/shape/<module>/<path:filename>"]
        {
            let route = get(path).expect("shape route");
            assert!(matches!(route.type_, RouteType::Http));
            assert!(matches!(route.auth, Auth::Public));
            assert_eq!(route.routing.get("website"), Some(&Value::Bool(true)));
        }

        // @route(['/web_editor/image_shape/<string:img_key>/<module>/<path:filename>',
        //     ...], type='http', auth="public", website=True)
        let route = get("/web_editor/image_shape/<string:img_key>/<module>/<path:filename>")
            .expect("image_shape route");
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));

        // @route('/html_editor/image_shape_url/<module>/<path:filename>',
        //     type='http', auth="user", website=True)
        let route = get("/html_editor/image_shape_url/<module>/<path:filename>")
            .expect("image_shape_url route");
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::User));

        // @route(["/web_editor/generate_text", "/html_editor/generate_text"],
        //     type="jsonrpc", auth="user") — no website flag
        for path in ["/web_editor/generate_text", "/html_editor/generate_text"] {
            let route = get(path).expect("generate_text route");
            assert!(matches!(route.type_, RouteType::JsonRpc));
            assert!(matches!(route.auth, Auth::User));
            assert_eq!(route.routing.get("website"), None);
        }

        // @route(["/web_editor/google_translate", "/html_editor/google_translate"],
        //     type="jsonrpc", auth="user")
        let route = get("/web_editor/google_translate").expect("google_translate route");
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));

        // @route(["/web_editor/get_ice_servers", "/html_editor/get_ice_servers"],
        //     type='jsonrpc', auth="user")
        let route = get("/web_editor/get_ice_servers").expect("get_ice_servers route");
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));

        // @route(["/web_editor/bus_broadcast", "/html_editor/bus_broadcast"],
        //     type='jsonrpc', auth="user")
        let route = get("/web_editor/bus_broadcast").expect("bus_broadcast route");
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));

        // @route('/html_editor/link_preview_external', type="jsonrpc",
        //     auth="public", methods=['POST'])
        let route = get("/html_editor/link_preview_external").expect("link preview external route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::Public));

        // @route('/html_editor/link_preview_internal', type="jsonrpc",
        //     auth="user", methods=['POST'])
        let route = get("/html_editor/link_preview_internal").expect("link preview internal route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.auth, Auth::User));

        // @route(['/html_editor/media_library_search'], type='jsonrpc',
        //     auth="user", website=True)
        let route = get("/html_editor/media_library_search").expect("media_library_search route");
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));
        assert_eq!(route.routing.get("website"), Some(&Value::Bool(true)));

        // @route('/html_editor/icons_search', type='jsonrpc', auth='user',
        //     readonly=True)
        let route = get("/html_editor/icons_search").expect("icons_search route");
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));
        assert!(matches!(route.readonly, Readonly::Fixed(true)));

        // the file order of the decorators (multi-path routes list their
        // paths in the Python order)
        let paths: Vec<&str> = routes.iter().map(|route| route.path).collect();
        assert_eq!(
            paths,
            vec![
                "/html_editor/attachment/remove",
                "/web_editor/get_image_info",
                "/html_editor/get_image_info",
                "/web_editor/attachment/add_data",
                "/html_editor/attachment/add_data",
                "/web_editor/attachment/add_url",
                "/html_editor/attachment/add_url",
                "/web_editor/modify_image/<model(\"ir.attachment\"):attachment>",
                "/html_editor/modify_image/<model(\"ir.attachment\"):attachment>",
                "/web_editor/save_library_media",
                "/html_editor/save_library_media",
                "/web_editor/shape/<module>/<path:filename>",
                "/html_editor/shape/<module>/<path:filename>",
                "/web_editor/image_shape/<string:img_key>/<module>/<path:filename>",
                "/html_editor/image_shape/<string:img_key>/<module>/<path:filename>",
                "/html_editor/image_shape_url/<module>/<path:filename>",
                "/web_editor/generate_text",
                "/html_editor/generate_text",
                "/web_editor/google_translate",
                "/html_editor/google_translate",
                "/web_editor/get_ice_servers",
                "/html_editor/get_ice_servers",
                "/web_editor/bus_broadcast",
                "/html_editor/bus_broadcast",
                "/html_editor/link_preview_external",
                "/html_editor/link_preview_internal",
                "/html_editor/media_library_search",
                "/html_editor/icons_search",
            ]
        );
    }

    /// `replace_animation_duration` against values produced by running the
    /// Python source (main.py:152-230).
    #[test]
    fn test_replace_animation_duration() {
        let (speed, svg) = (
            1.0,
            "<svg viewBox=\"0 0 10 10\"><rect style=\"animation: 2s linear; animation-duration: 500ms\"/></svg>",
        );
        assert_eq!(
            replace_animation_duration(speed, svg),
            "<svg viewBox=\"0 0 10 10\"><rect style=\"animation: 1.0s linear; animation-duration: 250.0ms\"/></svg>\n\t<style>\n\t\t:root { \n\t\t\t--animation_ratio: 2.0;\n\t\t}\n\t</style>"
        );

        let (speed, svg) = (
            -0.5,
            "<svg><animate dur=\" 4s\"/><animate dur=\"600ms\"/><animate dur=\" 2min\"/></svg>",
        );
        assert_eq!(
            replace_animation_duration(speed, svg),
            "<svg><animate dur=\" 6.0s\"/><animate dur=\"900.0ms\"/><animate dur=\" 3.0min\"/></svg>"
        );

        // a bare `<svg>` tag has no space: the `<svg .*>` regex does not
        // match it (main.py:224), so no style block is appended
        let (speed, svg) = (0.0, "<svg><rect dur=\" 1.5s\"/></svg>");
        assert_eq!(replace_animation_duration(speed, svg), "<svg><rect dur=\" 1.5s\"/></svg>");

        let (speed, svg) = (0.5, "<svg><rect style=\"animation: 1.25s; animation-duration:.5s\"/></svg>");
        assert_eq!(
            replace_animation_duration(speed, svg),
            "<svg><rect style=\"animation: 0.8333333333333334s; animation-duration:0.3333333333333333s\"/></svg>"
        );

        // the `--animation_ratio` declaration is rewritten in place
        let (speed, svg) = (
            1.0,
            "<svg style=\"x\"><style>:root { --animation_ratio: 1; }</style></svg>",
        );
        assert_eq!(
            replace_animation_duration(speed, svg),
            "<svg style=\"x\"><style>:root { --animation_ratio: 1; }</style></svg>\n\t<style>\n\t\t:root { \n\t\t\t--animation_ratio: 2.0;\n\t\t}\n\t</style>"
        );
    }

    /// The `<model(...)>` path argument carries an id (the converter) or the
    /// `[model, id]` record pair of the cross-unit convention.
    #[test]
    fn test_path_record_id() {
        assert_eq!(path_record_id(Some(&v!(7))).unwrap(), 7);
        assert_eq!(path_record_id(Some(&v!(["ir.attachment", 7]))).unwrap(), 7);
        assert_eq!(path_record_id(Some(&v!(["ir.attachment", v!("7")]))).unwrap(), 7);
        assert!(path_record_id(None).is_err());
        assert!(path_record_id(Some(&v!("not-a-number"))).is_err());
    }

    /// The `["|", a, "|", b, c]` normalization of `Domain.OR`.
    #[test]
    fn test_domain_or() {
        assert_eq!(domain_or(vec![v!("a")]), vec![v!("a")]);
        assert_eq!(domain_or(vec![v!("a"), v!("b")]), vec![v!("|"), v!("a"), v!("b")]);
        assert_eq!(
            domain_or(vec![v!("a"), v!("b"), v!("c")]),
            vec![v!("|"), v!("a"), v!("|"), v!("b"), v!("c")]
        );
    }
}
