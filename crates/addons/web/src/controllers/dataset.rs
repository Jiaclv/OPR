//! Port of `odoo/addons/web/controllers: dataset.py, domain.py, model.py,
//! action.py, view.py, vcard.py, profiling.py, pivot.py, report.py,
//! webclient.py` (unit web-ctl-dataset).
//!
//! One Rust module per Python file under [`dataset/`], each one exporting its
//! routes through `defs()`; this file concatenates them in the Python file
//! order (dataset.py, domain.py, model.py, action.py, view.py, vcard.py,
//! profiling.py, pivot.py, report.py, webclient.py) and carries the helpers
//! the submodules share.
//!
//! STATUS: partial — the gaps (`odoo.service.model.call_kw`, `utils.clean_action`,
//! the xlsx/zip writers, ...) are `todo!()` at their call site and listed in
//! `porting/status/web-ctl-dataset.md`.

/// Wrap one async handler into the boxed [`odoo_http::routing_map::Handler`]
/// shape of the routing map. (The `http_route!` macro belongs to unit
/// http-routing; this is the closure form it expands to — docs/HTTP_DESIGN.md
/// §3. The paths are written out because a `macro_rules!` expansion resolves
/// its names at the call site, and the macro must be defined before the
/// module declarations below to be in their textual scope.)
macro_rules! http_handler {
    ($name:ident) => {{
        let handler: odoo_http::routing_map::Handler = std::sync::Arc::new(
            |req: &odoo_http::requestlib::Request, args: odoo_http::routing_map::RouteArgs| {
                Box::pin(async move { $name(req, args).await })
            },
        );
        handler
    }};
}

#[path = "dataset/dataset.rs"]
pub mod dataset;
#[path = "dataset/domain.rs"]
pub mod domain;
#[path = "dataset/model.rs"]
pub mod model;
#[path = "dataset/action.rs"]
pub mod action;
#[path = "dataset/view.rs"]
pub mod view;
#[path = "dataset/vcard.rs"]
pub mod vcard;
#[path = "dataset/profiling.rs"]
pub mod profiling;
#[path = "dataset/pivot.rs"]
pub mod pivot;
#[path = "dataset/report.rs"]
pub mod report;
#[path = "dataset/webclient.rs"]
pub mod webclient;

use odoo::prelude::*;
use odoo_http::requestlib::{json_dumps, Request};
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Route, RouteArgs};
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

/// Every route of the unit, in the order of the Python files.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(dataset::defs());
    routes.extend(domain::defs());
    routes.extend(model::defs());
    routes.extend(action::defs());
    routes.extend(view::defs());
    routes.extend(vcard::defs());
    routes.extend(profiling::defs());
    routes.extend(pivot::defs());
    routes.extend(report::defs());
    routes.extend(webclient::defs());
    routes
}

//
// The helpers the controller submodules share.
//

/// `request.render(template, qcontext, lazy=True)`: the lazy QWeb render of
/// the controllers that answer with a template page.
///
/// NOTE(integrator): this is a seam, not a re-implementation —
/// `Request::render`'s future is not `Send` (http-core's `Response::render`
/// holds `&Response` across its await while `ResponseBody` carries an axum
/// body that is `!Sync`), so a `Handler` future cannot call it yet. Replace
/// this body with `req.render(template, qcontext, true).await` once
/// http-core's render is `Send` (and works, once ir.qweb exists).
async fn render_template(req: &Request, template: &str, qcontext: Option<Object>) -> OdooResult<Response> {
    let _ = (req, template, qcontext);
    todo!("TODO(port): request.render (http-core's Response::render future is not Send; waits for the ir.qweb engine)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, Readonly, RouteType};

    /// The route table of the unit: every `@route` of the ten Python files, in
    /// file and declaration order (path, methods, type, auth, readonly).
    #[test]
    fn test_defs_route_table() {
        let routes = defs();
        // (path, methods, type, auth, readonly) as the Python decorators have
        // them; `methods=[]` means "all methods" (the Python `methods=None`).
        let expected: &[(&str, &[&str], RouteType, Auth, bool)] = &[
            // dataset.py — DataSet
            ("/web/dataset/call_kw", &[], RouteType::JsonRpc, Auth::User, false),
            ("/web/dataset/call_kw/<path:path>", &[], RouteType::JsonRpc, Auth::User, false),
            ("/web/dataset/call_button", &[], RouteType::JsonRpc, Auth::User, false),
            ("/web/dataset/call_button/<path:path>", &[], RouteType::JsonRpc, Auth::User, false),
            // domain.py — DomainController
            ("/web/domain/validate", &[], RouteType::JsonRpc, Auth::User, false),
            // model.py — Model
            ("/web/model/get_definitions", &["POST"], RouteType::Http, Auth::User, false),
            // action.py — Action
            ("/web/action/load", &[], RouteType::JsonRpc, Auth::User, true),
            ("/web/action/run", &[], RouteType::JsonRpc, Auth::User, false),
            ("/web/action/load_breadcrumbs", &[], RouteType::JsonRpc, Auth::User, true),
            // view.py — View
            ("/web/view/edit_custom", &[], RouteType::JsonRpc, Auth::User, false),
            // vcard.py — Partner
            (
                "/web_enterprise/partner/<model(\"res.partner\"):partner>/vcard",
                &[],
                RouteType::Http,
                Auth::User,
                false,
            ),
            ("/web/partner/vcard", &[], RouteType::Http, Auth::User, false),
            // profiling.py — Profiling
            ("/web/set_profiling", &[], RouteType::Http, Auth::Public, false),
            ("/web/speedscope/<profile>", &[], RouteType::Http, Auth::User, true),
            ("/web/profile_config/<profile>", &[], RouteType::Http, Auth::User, true),
            // pivot.py — TableExporter
            ("/web/pivot/export_xlsx", &[], RouteType::Http, Auth::User, true),
            // report.py — ReportController
            ("/report/<converter>/<reportname>", &[], RouteType::Http, Auth::User, true),
            ("/report/<converter>/<reportname>/<docids>", &[], RouteType::Http, Auth::User, true),
            ("/report/barcode", &[], RouteType::Http, Auth::Public, true),
            ("/report/barcode/<barcode_type>/<path:value>", &[], RouteType::Http, Auth::Public, true),
            ("/report/download", &[], RouteType::Http, Auth::User, false),
            ("/report/get_pdf_engine_state", &[], RouteType::JsonRpc, Auth::User, true),
            // webclient.py — WebClient
            ("/web/webclient/bootstrap_translations", &[], RouteType::JsonRpc, Auth::None, true),
            ("/web/webclient/translations", &[], RouteType::Http, Auth::Public, true),
            ("/web/webclient/version_info", &[], RouteType::JsonRpc, Auth::None, true),
            ("/web/tests", &[], RouteType::Http, Auth::User, true),
            ("/web/bundle/<string:bundle_name>", &["GET"], RouteType::Http, Auth::Public, true),
            // webclient.py — ModelTranslations
            (
                "/web/translations/get_translation_for_field",
                &["POST"],
                RouteType::JsonRpc,
                Auth::User,
                true,
            ),
            (
                "/web/translations/save_translation_for_field",
                &["POST"],
                RouteType::JsonRpc,
                Auth::User,
                false,
            ),
        ];
        assert_eq!(routes.len(), expected.len(), "the route table changed");
        for (route, (path, methods, type_, auth, readonly)) in routes.iter().zip(expected) {
            assert_eq!(route.path, *path, "path out of order");
            assert_eq!(route.methods, *methods, "methods of {path}");
            assert_eq!(route.type_, *type_, "type of {path}");
            assert_eq!(route.auth, *auth, "auth of {path}");
            let route_readonly = match route.readonly {
                Readonly::Fixed(value) => value,
                Readonly::Dynamic(_) => false,
            };
            assert_eq!(route_readonly, *readonly, "readonly of {path}");
            // no route of this unit carries an explicit csrf/save_session
            assert_eq!(route.csrf, None, "csrf of {path}");
            assert_eq!(route.save_session, None, "save_session of {path}");
        }
    }

    /// The dynamic readonly of `dataset.py` (`_call_kw_readonly`): the only
    /// routes with a callable readonly of the unit.
    #[test]
    fn test_call_kw_readonly_routes() {
        let routes = defs();
        for route in routes.iter().take(4) {
            assert!(
                matches!(route.readonly, Readonly::Dynamic(_)),
                "{} carries a callable readonly",
                route.path,
            );
        }
        // ...and none of the others does
        for route in routes.iter().skip(4) {
            assert!(matches!(route.readonly, Readonly::Fixed(_)), "{}", route.path);
        }
    }

    /// The extra routing of the decorators (`website=True`, `sitemap=False`).
    #[test]
    fn test_routing_extras() {
        let routes = defs();
        for route in routes.iter() {
            let website = route.routing.get("website").map(Value::is_truthy).unwrap_or(false);
            let sitemap = route.routing.get("sitemap").map(Value::is_truthy);
            if route.path.starts_with("/report/<converter>") {
                assert!(website, "website=True on {}", route.path);
            } else {
                assert!(!website);
            }
            match route.path {
                "/web/set_profiling" | "/web/speedscope/<profile>" | "/web/profile_config/<profile>" => {
                    assert_eq!(sitemap, Some(false), "sitemap=False on {}", route.path);
                }
                _ => assert_eq!(sitemap, None, "no sitemap on {}", route.path),
            }
        }
    }

    /// The `merged_params` helper: the path arguments overlay the kwargs.
    #[test]
    fn test_merged_params() {
        let mut kwargs = Object::new();
        kwargs.insert("model".into(), Value::from("res.partner"));
        kwargs.insert("id".into(), Value::from(7));
        let mut path = Object::new();
        path.insert("id".into(), Value::from(42));
        let args = RouteArgs { path, kwargs };
        let params = merged_params(&args);
        assert_eq!(params.int("id").unwrap(), 42);
        assert_eq!(params.str("model").unwrap(), "res.partner");
    }

    /// The required-argument helpers: the `TypeError`-like error for a missing
    /// JSON-RPC parameter.
    #[test]
    fn test_required_arguments() {
        let params = v!({"model": "res.partner", "args": v!([1])});
        let params = params.as_object().unwrap();
        assert_eq!(required_string(params, "model", "call_kw").unwrap(), "res.partner");
        assert_eq!(required_array(params, "args", "call_kw").unwrap(), vec![Value::Int(1)]);
        assert!(matches!(
            required_string(params, "method", "call_kw"),
            Err(OdooError::Internal(_))
        ));
        assert!(matches!(
            required_object(params, "kwargs", "call_kw"),
            Err(OdooError::Internal(_))
        ));
        // a wrong type is a TypeError too
        assert!(matches!(
            required_array(params, "model", "call_kw"),
            Err(OdooError::Internal(_))
        ));
    }

    /// `ret_value`: `None` becomes `null`, a recordset its ids (the RPC
    /// serialization convention).
    #[test]
    fn test_ret_value_shapes() {
        assert!(ret_value(Ret::None).is_null());
        assert_eq!(ret_value(Ret::Value(Value::Int(3))), Value::Int(3));
    }

    /// The jsonrpc response shape: the JSON of the value, with the
    /// content-type of `make_json_response`.
    #[test]
    fn test_json_body_shape() {
        let data = json_dumps(&v!({"server_version": "20.0", "active": true}));
        // Python's json.dumps separators (', ' and ': ')
        assert!(data.contains(r#""server_version": "20.0""#), "{data}");
        assert!(data.contains(r#""active": true"#), "{data}");
    }

    /// `response_with_headers`: the header pairs of the pdf/text/barcode
    /// responses.
    #[test]
    fn test_response_with_headers() {
        let response = response_with_headers(
            "pdf-bytes",
            &[("Content-Type", "application/pdf"), ("Content-Length", "9")],
        )
        .unwrap();
        assert_eq!(response.status(), 200);
        let (status, headers, body) = response.into_parts();
        assert_eq!(status, 200);
        assert_eq!(headers.get("Content-Type").unwrap(), "application/pdf");
        assert_eq!(headers.get("Content-Length").unwrap(), "9");
        assert_eq!(body.as_bytes().unwrap().as_ref(), b"pdf-bytes");
    }
}

/// The parameters of one handler call: the query/form kwargs overlaid with the
/// path arguments (the dispatchers' `dict(request.params, **args)`).
fn merged_params(args: &RouteArgs) -> Object {
    let mut params = args.kwargs.clone();
    for (key, value) in &args.path {
        params.insert(key.clone(), value.clone());
    }
    params
}

/// The `TypeError` of a missing required argument (the Python function
/// binding raises one when the JSON-RPC params do not carry the parameter).
fn missing_argument(fname: &str, name: &str) -> OdooError {
    OdooError::internal(format!("{fname}() missing 1 required positional argument: '{name}'"))
}

/// A required argument of a handler (`args` or `**kw` of the Python method).
fn required_kw<'a>(params: &'a Object, name: &str, fname: &str) -> OdooResult<&'a Value> {
    params.get(name).ok_or_else(|| missing_argument(fname, name))
}

/// A required `str` argument.
fn required_string(params: &Object, name: &str, fname: &str) -> OdooResult<String> {
    String::from_value(required_kw(params, name, fname)?)
}

/// A required `list` argument.
fn required_array(params: &Object, name: &str, fname: &str) -> OdooResult<Vec<Value>> {
    Vec::<Value>::from_value(required_kw(params, name, fname)?)
}

/// A required `dict` argument.
fn required_object(params: &Object, name: &str, fname: &str) -> OdooResult<Object> {
    Object::from_value(required_kw(params, name, fname)?)
}

/// The recordset carried by a model-call result (`Records::call` returns a
/// `Ret`; the dynamic `Value` shape cannot hold a recordset).
fn ret_records(ret: Ret) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::Value(value) => Err(OdooError::internal(format!(
            "expected a recordset from the model call, got {} ({value})",
            value.type_name()
        ))),
        Ret::None => Err(OdooError::internal(
            "expected a recordset from the model call, got None",
        )),
    }
}

/// The dynamic result of a model `call`: a `None` becomes `null` and a
/// recordset becomes its ids (the RPC serialization convention,
/// docs/ORM_DESIGN.md §5).
fn ret_value(ret: Ret) -> Value {
    match ret {
        Ret::None => null,
        Ret::Value(value) => value,
        Ret::Records(records) => {
            Value::from(records.ids().iter().map(Id::to_value).collect::<Vec<_>>())
        }
    }
}

/// A `type='jsonrpc'` route returns a plain value in Python; the port's
/// handlers return a `Response`, so the result is serialized here (the
/// JSON-RPC envelope itself is applied by the dispatcher — docs/HTTP_DESIGN.md
/// §3). This is `Request::make_json_response` for a caller-provided empty
/// header set: the Content-Length is the byte length of the serialized JSON
/// and the content type `application/json; charset=utf-8`.
fn jsonrpc_result(req: &Request, result: &Value) -> OdooResult<Response> {
    let _ = req;
    let data = json_dumps(result);
    let mut response = Response::new(data);
    let length = response.data().map(|data| data.len()).unwrap_or(0);
    response.headers_mut().insert(
        "content-length",
        length
            .to_string()
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid Content-Length: {e}")))?,
    );
    response.headers_mut().insert(
        "content-type",
        "application/json; charset=utf-8"
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid Content-Type: {e}")))?,
    );
    Ok(response)
}

/// `request.make_response(data, headers=[...])`: a response body with the
/// given header pairs (`name`, `value`).
fn response_with_headers(
    data: impl Into<ResponseBody>,
    headers: &[(&'static str, &str)],
) -> OdooResult<Response> {
    let mut response = Response::new(data);
    for (name, value) in headers {
        let value = value
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid header {name:?}: {e}")))?;
        response.headers_mut().insert(*name, value);
    }
    Ok(response)
}
