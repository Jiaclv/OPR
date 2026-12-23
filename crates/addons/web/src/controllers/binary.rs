//! Port of `odoo/addons/web/controllers/binary.py` (unit web-ctl-binary).
//!
//! The Python `Controller` classes become a set of routes (`defs()`) plus
//! one handler function per controller method (docs/HTTP_DESIGN.md §3); the
//! export controllers of `export.py` live in the [`export`] submodule.
//!
//! The Stream-returning model calls (`ir.binary._get_stream_from`,
//! `_get_image_stream_from`, `ir.qweb._get_asset_bundle`,
//! `ir.attachment._to_http_stream`) answer object tokens
//! (`odoo::tokens::to_token`), taken back here with
//! `odoo::tokens::from_token` (docs/ORM_DESIGN.md §11).

#[path = "binary/export.rs"]
pub mod export;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_http::requestlib::{json_dumps, Request};
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Handler, Readonly, Route, RouteArgs, RouteType};
use odoo_http::stream::{Stream, DEFAULT_STREAM_CSP, STATIC_CACHE_LONG};
use odoo_orm::method::Ret;
use odoo_tools::binary::{BinaryBytes, BinaryValue};
use odoo_tools::misc::lang::str2bool;
use odoo_tools::misc::paths::{file_open, file_path};
use odoo_tools::useragents::UserAgentParser;
use unicode_normalization::UnicodeNormalization;

/// Python `_logger = logging.getLogger(__name__)`.
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new(LOGGER)
}

/// The Python logger name (`__name__`).
const LOGGER: &str = "odoo.addons.web.controllers.binary";

/// `ANY_UNIQUE` of `base/models/assetsbundle.py` (the wildcard asset version).
const ANY_UNIQUE: &str = "_______"; // '_' * 7

/// `api.SUPERUSER_ID`.
const SUPERUSER_ID: i64 = 1;

/// The `xls_rowmax` of an xlsxwriter worksheet (`worksheet.xls_rowmax`).
pub const XLS_ROWMAX: usize = 1_048_576;

/// The `xls_colmax` of an xlsxwriter worksheet (`worksheet.xls_colmax`).
pub const XLS_COLMAX: usize = 16_384;

/// The `xls_strmax` of an xlsxwriter worksheet (`worksheet.xls_strmax`).
pub const XLS_STRMAX: usize = 32_767;

/// `BAD_X_SENDFILE_ERROR`: the error logged when `/web/filestore` is hit
/// while `--x-sendfile` is enabled (the `{{`/`}}` are the Python `format`
/// escapes for literal braces).
const BAD_X_SENDFILE_ERROR: &str = "\
Odoo is running with --x-sendfile but is receiving /web/filestore requests.

With --x-sendfile enabled, NGINX should be serving the
/web/filestore route, however Odoo is receiving the
request.

This usually indicates that NGINX is badly configured,
please make sure the /web/filestore location block exists
in your configuration file and that it is similar to:

    location /web/filestore {{
        internal;
        alias {data_dir}/filestore;
    }}
";

/// `clean(name)`: remove the `<` characters of an uploaded file name.
pub fn clean(name: &str) -> String {
    // Python: `name.replace('\x3c', '')` ('\x3c' is '<')
    name.replace('<', "")
}

/// The parameters of one handler call: the query/form kwargs overlaid with
/// the path arguments (the dispatchers' `dict(request.params, **args)`).
fn merged_params(args: &RouteArgs) -> Object {
    let mut params = args.kwargs.clone();
    for (key, value) in &args.path {
        params.insert(key.clone(), value.clone());
    }
    params
}

/// The truthiness of an optional parameter (absent means `False`, like the
/// Python keyword defaults).
fn param_truthy(params: &Object, key: &str) -> bool {
    params.get(key).map(Value::is_truthy).unwrap_or(false)
}

/// The recordset carried by a model-call result (`Records::call` returns a
/// `Ret`; the dynamic `Value` shape cannot hold a recordset).
fn ret_records(ret: Ret) -> OdooResult<odoo_orm::records::Records> {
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

/// The value carried by a model-call result.
fn ret_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::Records(records) => Err(OdooError::internal(format!(
            "expected a value from the model call, got a recordset of {}",
            records.model_name()
        ))),
        Ret::None => Err(OdooError::internal(
            "expected a value from the model call, got None",
        )),
    }
}

/// The `(model, ids)` pair standing for a recordset argument of the
/// `ir.binary` methods (the calling convention of the base crate, for the
/// `record` a `Records::call` cannot carry — docs/ORM_DESIGN.md §14).
fn record_arg(record: &odoo_orm::records::Records) -> OdooResult<Value> {
    Ok(v!([record.model_name(), Value::from_vec(record.int_ids()?)]))
}

/// The `Stream` behind an object token (`odoo::tokens::to_token` on the model
/// side of the Stream-returning methods).
fn stream_from_token(value: &Value) -> OdooResult<Stream> {
    odoo::tokens::from_token::<Stream>(value)
        .map(|stream| (*stream).clone())
        .ok_or_else(|| {
            OdooError::internal(format!("expected a Stream token, got {}", value.py_repr()))
        })
}

/// `request.httprequest.user_agent.browser == 'safari'` (the parser is the
/// port of `odoo/tools/_vendor/useragents.py`).
fn is_safari(req: &Request) -> bool {
    match req.header("user-agent") {
        Some(user_agent) => UserAgentParser::new().parse(&user_agent).browser == Some("safari"),
        None => false,
    }
}

/// A `type='jsonrpc'` route returns a plain value in Python; the port's
/// handlers return a `Response`, so the result is serialized here (the
/// JSON-RPC envelope itself is applied by the dispatcher — see the status
/// file).
async fn jsonrpc_result(_req: &Request, result: &Value) -> OdooResult<Response> {
    let data = json_dumps(result);
    let mut response = Response::new(data);
    // `make_json_response`: the Content-Length is the byte length of the
    // serialized JSON; `application/json` when the caller gave no type.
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

/// Wrap one async handler into the boxed [`Handler`] shape of the routing map.
macro_rules! http_handler {
    ($name:ident) => {{
        let handler: Handler =
            Arc::new(|req: &Request, args: RouteArgs| Box::pin(async move { $name(req, args).await }));
        handler
    }};
}

/// The routes of this unit, in the order of the Python files (`binary.py`
/// first, then `export.py` through the [`export`] submodule).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();

    // Binary.content_filestore
    routes.push(Route {
        path: "/web/filestore/<path:_path>",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(content_filestore),
    });

    // Binary.content_common — the seven paths of the Python decorator, in order
    for path in [
        "/web/content",
        "/web/content/<string:xmlid>",
        "/web/content/<string:xmlid>/<string:filename>",
        "/web/content/<int:id>",
        "/web/content/<int:id>/<string:filename>",
        "/web/content/<string:model>/<int:id>/<string:field>",
        "/web/content/<string:model>/<int:id>/<string:field>/<string:filename>",
    ] {
        routes.push(Route {
            path,
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(content_common),
        });
    }

    // Binary.content_assets
    routes.push(Route {
        path: "/web/assets/<string:unique>/<string:filename>",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::Public,
        csrf: None,
        readonly: Readonly::Fixed(true),
        save_session: Some(false),
        cors: None,
        routing: Object::new(),
        handler: http_handler!(content_assets),
    });

    // Binary.content_image — the seventeen paths of the Python decorator
    for path in [
        "/web/image",
        "/web/image/<string:xmlid>",
        "/web/image/<string:xmlid>/<string:filename>",
        "/web/image/<string:xmlid>/<int:width>x<int:height>",
        "/web/image/<string:xmlid>/<int:width>x<int:height>/<string:filename>",
        "/web/image/<string:model>/<int:id>/<string:field>",
        "/web/image/<string:model>/<int:id>/<string:field>/<string:filename>",
        "/web/image/<string:model>/<int:id>/<string:field>/<int:width>x<int:height>",
        "/web/image/<string:model>/<int:id>/<string:field>/<int:width>x<int:height>/<string:filename>",
        "/web/image/<int:id>",
        "/web/image/<int:id>/<string:filename>",
        "/web/image/<int:id>/<int:width>x<int:height>",
        "/web/image/<int:id>/<int:width>x<int:height>/<string:filename>",
        "/web/image/<int:id>-<string:unique>",
        "/web/image/<int:id>-<string:unique>/<string:filename>",
        "/web/image/<int:id>-<string:unique>/<int:width>x<int:height>",
        "/web/image/<int:id>-<string:unique>/<int:width>x<int:height>/<string:filename>",
    ] {
        routes.push(Route {
            path,
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: Some(false),
            cors: None,
            routing: Object::new(),
            handler: http_handler!(content_image),
        });
    }

    // Binary.upload_attachment
    routes.push(Route {
        path: "/web/binary/upload_attachment",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(upload_attachment),
    });

    // Binary.company_logo
    for path in ["/web/binary/company_logo", "/logo", "/logo.png"] {
        routes.push(Route {
            path,
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: Some("*"),
            routing: Object::new(),
            handler: http_handler!(company_logo),
        });
    }

    // Binary.get_fonts
    for path in ["/web/sign/get_fonts", "/web/sign/get_fonts/<string:fontname>"] {
        routes.push(Route {
            path,
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(get_fonts),
        });
    }

    routes.extend(export::defs());
    routes
}

/// `content_filestore(_path)`: `/web/filestore` is served by NGINX when
/// `--x-sendfile` is enabled; the application itself always answers 404.
async fn content_filestore(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    if odoo::config::config().x_sendfile {
        // pylint: disable=logging-format-interpolation
        _logger().error(
            BAD_X_SENDFILE_ERROR
                .replace("{{", "{")
                .replace("}}", "}")
                .replace(
                    "{data_dir}",
                    &odoo::config::config().data_dir().to_string_lossy(),
                ),
        );
    }
    // Python: `raise request.not_found()`
    Err(req.not_found(None))
}

/// `content_common(xmlid=None, model='ir.attachment', id=None, field='raw',
/// filename=None, filename_field='name', mimetype=None, unique=False,
/// download=False, access_token=None, nocache=False)`: the main `/web/content`
/// route, streaming the file of an attachment or of a model's binary field.
async fn content_common(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let xmlid = params.opt_str("xmlid")?;
    let model = params.opt_string("model")?.unwrap_or_else(|| "ir.attachment".into());
    let id = match params.get("id") {
        // Python: `id and int(id)`
        Some(value) if value.is_truthy() => value.to_i64(),
        _ => None,
    };
    let field = params.opt_string("field")?.unwrap_or_else(|| "raw".into());
    let filename = params.opt_string("filename")?;
    let filename_field = params.opt_string("filename_field")?.unwrap_or_else(|| "name".into());
    let mimetype = params.opt_string("mimetype")?;
    let unique = param_truthy(&params, "unique");
    let download = str2bool(params.get("download").unwrap_or(&Value::Bool(false)), None)?;
    let access_token = params.opt_str("access_token")?;
    let nocache = param_truthy(&params, "nocache");

    // `with replace_exceptions(UserError, by=request.not_found()):`
    let mut stream = match find_content_stream(
        req,
        xmlid,
        &model,
        id,
        &field,
        filename,
        &filename_field,
        mimetype,
        download,
        access_token,
    )
    .await
    {
        Ok(stream) => stream,
        Err(exc) if exc.is_user_error() => return Err(req.not_found(None)),
        Err(exc) => return Err(exc),
    };

    // send_file_kwargs = {'as_attachment': download}
    // if unique: immutable + max_age = STATIC_CACHE_LONG
    if unique {
        stream.max_age = Some(STATIC_CACHE_LONG);
    }
    if nocache {
        stream.max_age = None;
    }
    let immutable = unique;
    stream
        .get_response(req, Some(download), Some(immutable), Some(DEFAULT_STREAM_CSP))
        .await
}

/// The body of the `replace_exceptions` block of `content_common`: find the
/// record and build its stream.
#[allow(clippy::too_many_arguments)]
async fn find_content_stream(
    req: &Request,
    xmlid: Option<&str>,
    model: &str,
    id: Option<i64>,
    field: &str,
    filename: Option<String>,
    filename_field: &str,
    mimetype: Option<String>,
    download: bool,
    access_token: Option<&str>,
) -> OdooResult<Stream> {
    let env = req.env()?;
    let record = ret_records(
        env.model("ir.binary")
            .call(
                "_find_record",
                &[
                    xmlid.map(Value::from).unwrap_or(null),
                    Value::from(model),
                    id.map(Value::from).unwrap_or(null),
                    access_token.map(Value::from).unwrap_or(null),
                ],
                &vals! {"field": field},
            )
            .await?,
    )?;
    // Python: `record.with_context(download_attachments=download)` — the
    // record argument of the port re-browses on the environment of the call
    // (see `record_arg`), so the context rides on the `ir.binary` recordset.
    let ir_binary = env.model("ir.binary").with_context(vals! {"download_attachments": download});

    // Python: `stream = request.env['ir.binary']._get_stream_from(record, field,
    //     filename, filename_field, mimetype)` — the model method answers an
    // object token (`odoo::tokens::to_token`), taken back here.
    let stream_value = ret_value(
        ir_binary
            .call(
                "_get_stream_from",
                &[
                    record_arg(&record)?,
                    Value::from(field),
                    filename.clone().map(Value::from).unwrap_or(null),
                    Value::from(filename_field),
                    mimetype.clone().map(Value::from).unwrap_or(null),
                ],
                &Object::new(),
            )
            .await?,
    )?;
    let mut stream = stream_from_token(&stream_value)?;
    if req.http_args().get("access_token").is_some() {
        stream.public = true;
    }
    Ok(stream)
}

/// `content_assets(filename=None, unique=ANY_UNIQUE, nocache=False,
/// assets_params=None)`: serve a compiled asset bundle attachment.
async fn content_assets(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let filename = params.opt_string("filename")?.unwrap_or_default();
    let mut unique = params.get("unique").cloned().unwrap_or(Value::from(ANY_UNIQUE));
    let nocache = param_truthy(&params, "nocache");
    // Python: `assets_params = assets_params or {}; assert isinstance(assets_params, dict)`
    let assets_params = match params.get("assets_params") {
        Some(Value::Object(object)) if !object.is_empty() => object.clone(),
        Some(other) if other.is_truthy() => {
            return Err(OdooError::internal(format!(
                "assert isinstance(assets_params, dict): got {}",
                other.type_name()
            )))
        }
        _ => Object::new(),
    };

    let env = req.env()?; // readonly
    let debug_assets = unique.as_str() == Some("debug");
    let mut stream: Option<Stream> = None;

    if unique.as_str() == Some("any") || unique.as_str() == Some("%") {
        unique = Value::from(ANY_UNIQUE);
    }
    if unique.as_str() != Some("debug") {
        let url = ret_value(
            env.model("ir.asset")
                .call(
                    "_get_asset_bundle_url",
                    &[Value::from(&filename), unique.clone(), Value::Object(assets_params.clone())],
                    &Object::new(),
                )
                .await?,
        )?;
        let url = url.as_str().unwrap_or_default();
        // assert not '%' in url
        if url.contains('%') {
            return Err(OdooError::internal("assert not '%' in url"));
        }
        let domain = v!([
            v!(["public", "=", true]),
            v!(["url", "!=", false]),
            v!(["url", "=like", url]),
            v!(["res_model", "=", "ir.ui.view"]),
            v!(["res_id", "=", 0]),
            v!(["create_uid", "=", SUPERUSER_ID]),
        ]);
        let attachment = ret_records(
            env.model("ir.attachment")
                .sudo(true)
                .call("search", &[domain], &vals! {"limit": 1})
                .await?,
        )?;
        if !attachment.is_empty() {
            // Python: `stream = env['ir.binary']._get_stream_from(attachment, 'raw', filename)`
            // — the model method answers an object token (see
            // `find_content_stream`).
            let stream_value = ret_value(
                env.model("ir.binary")
                    .call(
                        "_get_stream_from",
                        &[record_arg(&attachment)?, v!("raw"), Value::from(&filename)],
                        &Object::new(),
                    )
                    .await?,
            )?;
            stream = Some(stream_from_token(&stream_value)?);
        }
    }

    let mut stream = match stream {
        Some(stream) => stream,
        None => {
            // try to generate one
            let rw_cr = if env.cr().is_readonly() {
                // reset state to detect newly generated assets
                let cr = env.cr().clone();
                cr.rollback().await?;
                env.registry().cursor(false).await?
            } else {
                // if we don't have a replica, the cursor is not readonly, use the same one to avoid a rollback
                env.cr().clone()
            };
            // Python: `rw_env = api.Environment(rw_cr, env.user.id, request.env.context)`
            let rw_env = odoo_orm::environments::Environment::new(
                rw_cr,
                *env.user()
                    .int_ids()?
                    .first()
                    .ok_or_else(|| OdooError::missing("no user id on this environment"))?,
                req.context()?,
                false,
                env.registry().clone(),
            )?;
            let mut generated: Option<Stream> = None;

            if filename.ends_with(".map") {
                _logger().warning(format!(
                    ".map should have been generated through debug assets, (version {unique} most likely outdated)"
                ));
                return Err(req.not_found(None));
            }
            // The generation runs under `except ValueError` in Python; the
            // port maps `ValueError` to `OdooError::Internal`.
            let parsed = match rw_env
                .model("ir.asset")
                .call(
                    "_parse_bundle_name",
                    &[Value::from(&filename), Value::from(debug_assets)],
                    &Object::new(),
                )
                .await
            {
                Ok(ret) => ret,
                Err(exc) => {
                    _logger().warning(format!("Parsing asset bundle {filename} has failed: {exc}"));
                    return Err(req.not_found(None));
                }
            };
            let parsed = match parsed {
                Ret::Value(value) => match value {
                    Value::Array(items) | Value::Tuple(items) if items.len() == 4 => items,
                    other => {
                        return Err(OdooError::internal(format!(
                            "_parse_bundle_name must return a 4-tuple, got {}",
                            other.type_name()
                        )))
                    }
                },
                Ret::Records(_) | Ret::None => {
                    return Err(OdooError::internal(
                        "_parse_bundle_name must return a 4-tuple",
                    ))
                }
            };
            let [bundle_name, rtl, asset_type, autoprefix] = parsed.as_slice() else {
                unreachable!("checked above")
            };
            let css = asset_type.as_str() == Some("css");
            let js = asset_type.as_str() == Some("js");
            let binary = asset_type.as_str() == Some("binary");
            let extension = match filename.rsplit_once('.') {
                Some((_, extension)) => extension.to_string(),
                None => String::new(),
            };
            let asset_type = if binary { Value::from(extension) } else { asset_type.clone() };

            // Python: `bundle = rw_env['ir.qweb']._get_asset_bundle(bundle_name,
            //     css=css, js=js, binary=binary, debug_assets=debug_assets,
            //     rtl=rtl, autoprefix=autoprefix, assets_params=assets_params)`
            // — the model method answers the bundle as an object token
            // (`odoo::tokens::to_token`), taken back here.
            let bundle_value = ret_value(
                rw_env
                    .model("ir.qweb")
                    .call(
                        "_get_asset_bundle",
                        &[bundle_name.clone()],
                        &vals! {
                            "css": css,
                            "js": js,
                            "binary": binary,
                            "debug_assets": debug_assets,
                            "rtl": rtl.clone(),
                            "autoprefix": autoprefix.clone(),
                            "assets_params": Value::Object(assets_params.clone()),
                        },
                    )
                    .await?,
            )?;
            let bundle_arc =
                odoo::tokens::from_token::<odoo_addon_base::models::assetsbundle::AssetsBundle>(&bundle_value)
                    .ok_or_else(|| {
                        OdooError::internal(
                            "ir.qweb._get_asset_bundle did not return an AssetsBundle token",
                        )
                    })?;
            // the bundle is only used here: forget the token and take the
            // bundle out (`css()` of the port takes `&mut self`, like the
            // Python method mutates its bundle)
            odoo::tokens::release_token(&bundle_value);
            let mut bundle = Arc::try_unwrap(bundle_arc).map_err(|_| {
                OdooError::internal("the AssetsBundle token is still held elsewhere")
            })?;
            let asset_type = asset_type.as_str().unwrap_or_default().to_string();

            // check if the version matches. If not, redirect to the last version
            if !debug_assets
                && unique.as_str() != Some(ANY_UNIQUE)
                && unique.as_str() != Some(bundle.get_version(&asset_type).await?.as_str())
            {
                return req.redirect(&bundle.get_link(&asset_type).await?, 303, true).await;
            }
            let attachment = if css && !bundle.stylesheets.is_empty() {
                Some(bundle.css().await?)
            } else if js && !bundle.javascripts.is_empty() {
                Some(bundle.js().await?)
            } else if binary && !bundle.binaries.is_empty() {
                Some(bundle.bin(&asset_type).await?)
            } else {
                None
            };
            if let Some(attachment) = attachment.filter(|attachment| !attachment.is_empty()) {
                // Python: `stream = rw_env['ir.binary']._get_stream_from(
                //     attachment, 'raw', filename)` (see above).
                let stream_value = ret_value(
                    rw_env
                        .model("ir.binary")
                        .call(
                            "_get_stream_from",
                            &[record_arg(&attachment)?, v!("raw"), Value::from(&filename)],
                            &Object::new(),
                        )
                        .await?,
                )?;
                generated = Some(stream_from_token(&stream_value)?);
            }

            // Python: `if stream is None: raise request.not_found()`
            match generated {
                Some(stream) => stream,
                None => return Err(req.not_found(None)),
            }
        }
    };

    // send_file_kwargs = {'as_attachment': False, 'content_security_policy': None}
    if unique.is_truthy() && unique.as_str() != Some("debug") {
        stream.immutable = true;
        stream.max_age = Some(STATIC_CACHE_LONG);
    }
    if nocache {
        stream.max_age = None;
    }
    // `content_security_policy=None` disables the header.
    stream.get_response(req, Some(false), None, None).await
}

/// `content_image(xmlid=None, model='ir.attachment', id=None, field='raw',
/// filename_field='name', filename=None, mimetype=None, unique=False,
/// download=False, width=0, height=0, crop=False, access_token=None,
/// nocache=False)`: `/web/image`, a (resized) image of a binary field.
async fn content_image(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let xmlid = params.opt_str("xmlid")?;
    let model = params.opt_string("model")?.unwrap_or_else(|| "ir.attachment".into());
    let id = match params.get("id") {
        // Python: `id and int(id)`
        Some(value) if value.is_truthy() => value.to_i64(),
        _ => None,
    };
    let field = params.opt_string("field")?.unwrap_or_else(|| "raw".into());
    let filename_field = params.opt_string("filename_field")?.unwrap_or_else(|| "name".into());
    let filename = params.opt_string("filename")?;
    let mimetype = params.opt_string("mimetype")?;
    let unique = param_truthy(&params, "unique");
    let download = str2bool(params.get("download").unwrap_or(&Value::Bool(false)), None)?;
    // Python: `width=int(width), height=int(height)` (0 by default)
    let width = params.opt_int("width")?.unwrap_or(0);
    let height = params.opt_int("height")?.unwrap_or(0);
    let crop = params.get("crop").cloned().unwrap_or(Value::Bool(false));
    let access_token = params.opt_str("access_token")?;
    let nocache = param_truthy(&params, "nocache");

    let env = req.env()?;
    let mut stream = match async {
        let record = ret_records(
            env.model("ir.binary")
                .call(
                    "_find_record",
                    &[
                        xmlid.map(Value::from).unwrap_or(null),
                        Value::from(&model),
                        id.map(Value::from).unwrap_or(null),
                        access_token.map(Value::from).unwrap_or(null),
                    ],
                    &vals! {"field": field.as_str()},
                )
                .await?,
        )?;
        // Python: `record.with_context(download_attachments=download)` — the
        // context rides on the `ir.binary` recordset (see `find_content_stream`).
        let ir_binary = env.model("ir.binary").with_context(vals! {"download_attachments": download});
        // Python: `stream = request.env['ir.binary']._get_image_stream_from(record,
        //     field, filename=..., filename_field=..., mimetype=..., width=int(width),
        //     height=int(height), crop=crop)` — the model method answers an object
        // token (see `find_content_stream`).
        let stream_value = ret_value(
            ir_binary
                .call(
                    "_get_image_stream_from",
                    &[record_arg(&record)?, Value::from(&field)],
                    &vals! {
                        "filename": filename.clone().map(Value::from).unwrap_or(null),
                        "filename_field": filename_field.as_str(),
                        "mimetype": mimetype.clone().map(Value::from).unwrap_or(null),
                        "width": width,
                        "height": height,
                        "crop": crop.clone(),
                    },
                )
                .await?,
        )?;
        let mut stream = stream_from_token(&stream_value)?;
        if req.http_args().get("access_token").is_some() {
            stream.public = true;
        }
        Ok::<Stream, OdooError>(stream)
    }
    .await
    {
        Ok(stream) => stream,
        Err(exc) if exc.is_user_error() => {
            if download {
                return Err(req.not_found(None));
            }
            // Use the ratio of the requested field_name instead of "raw"
            let (mut width, mut height) = (width, height);
            if (width, height) == (0, 0) {
                let (w, h) = odoo_tools::image::image_guess_size_from_field_name(&field);
                width = w as i64;
                height = h as i64;
            }
            // Python: `record = request.env.ref('web.image_placeholder').sudo()`
            let record = env
                .ref_("web.image_placeholder", true)
                .await?
                .ok_or_else(|| OdooError::internal("web.image_placeholder not found"))?
                .sudo(true);
            let ir_binary = env.model("ir.binary").with_context(vals! {"download_attachments": download});
            // Python: `stream = request.env['ir.binary']._get_image_stream_from(
            //     record, 'raw', width=int(width), height=int(height), crop=crop)`
            // (see above).
            let stream_value = ret_value(
                ir_binary
                    .call(
                        "_get_image_stream_from",
                        &[record_arg(&record)?, v!("raw")],
                        &vals! {
                            "width": width,
                            "height": height,
                            "crop": crop,
                        },
                    )
                    .await?,
            )?;
            let mut stream = stream_from_token(&stream_value)?;
            stream.public = false;
            stream
        }
        Err(exc) => return Err(exc),
    };

    // send_file_kwargs = {'as_attachment': download}
    if unique {
        stream.max_age = Some(STATIC_CACHE_LONG);
    }
    if nocache {
        stream.max_age = None;
    }
    let immutable = unique;
    stream
        .get_response(req, Some(download), Some(immutable), Some(DEFAULT_STREAM_CSP))
        .await
}

/// `upload_attachment(model, id, ufile)`: store the uploaded files as
/// attachments of `model`, answering a JSON list.
async fn upload_attachment(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    // Python signature: `upload_attachment(self, model, id, ufile)` — a
    // missing `model` / `id` is a `TypeError`, mapped to an internal error.
    let model = params.string("model")?;
    let id = params.int("id")?;

    // Python: `files = request.httprequest.files.getlist('ufile')` — every
    // uploaded file of the multipart body named `ufile`, in order
    // (`Request::get_http_files`).
    let files = req.get_http_files("ufile").await?;

    let model_recs = req.env()?.model("ir.attachment");
    let mut result: Vec<Value> = Vec::new();
    for ufile in files {
        let mut filename = ufile
            .get("filename")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if is_safari(req) {
            // Safari sends NFD UTF-8 (where é is composed by 'e' and [accent])
            // we need to send it the same stuff, otherwise it'll fail
            // Python: `unicodedata.normalize('NFD', ufile.filename)`
            filename = filename.nfd().collect::<String>();
        }

        let mimetype = ufile.get("content_type").cloned().unwrap_or(null);
        // Python: `Model._upload_file(ufile, {...})` — the port's `_upload_file`
        // takes the file as a binary value (the `file` argument convention of
        // the base crate); the `filename`/`content_type` travel in the vals.
        let file_data = ufile.get("data").cloned().unwrap_or_else(|| Value::binary(Vec::new()));
        let uploaded = async {
            let attachment = ret_records(
                model_recs
                    .call(
                        "_upload_file",
                        &[file_data, vals!({
                            "name": filename.clone(),
                            "mimetype": mimetype,
                            "res_model": model.clone(),
                            "res_id": id,
                        }).into()],
                        &Object::new(),
                    )
                    .await?,
            )?;
            attachment.call("_post_add_create", &[], &Object::new()).await?;
            Ok(attachment)
        };
        match uploaded.await {
            Err(exc) if matches!(exc, OdooError::AccessError(_)) => {
                result.push(Value::Object(vals!({
                    "error": "You are not allowed to upload an attachment here.",
                })));
            }
            Err(exc) => {
                result.push(Value::Object(vals!({"error": "Something horrible happened"})));
                _logger().error(format!(
                    "Fail to upload attachment {}: {}",
                    ufile.get("filename").and_then(Value::as_str).unwrap_or_default(),
                    exc
                ));
            }
            Ok(attachment) => {
                result.push(Value::Object(vals!({
                    "filename": clean(&filename),
                    "mimetype": attachment.get("mimetype").await?,
                    "id": attachment.get("id").await?,
                    "size": attachment.get("file_size").await?,
                })));
            }
        }
    }
    // Python: `return json.dumps(args)` — a JSON *string*, i.e. a plain
    // (text/html) body of the werkzeug response.
    Ok(Response::new(json_dumps(&Value::Array(result))))
}

/// `company_logo(dbname=None, **kw)`: the company logo (`/logo.png`), with
/// fallbacks up to the plain Odoo logo.
async fn company_logo(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let imgname = "logo";
    let imgext = ".png";
    let dbname = req.db();

    if dbname.is_none() {
        let stream = Stream::from_path("web/static/img/logo.png", &[], false)?;
        stream.get_response(req, None, None, Some(DEFAULT_STREAM_CSP)).await
    } else {
        let response: OdooResult<Response> = async {
            // Python: `request.env(user=request.session.uid or api.SUPERUSER_ID, su=True)`
            let session_uid = req.session().0.opt_int("uid")?.filter(|uid| *uid != 0).unwrap_or(SUPERUSER_ID);
            let env = req.env()?.derived(Some(session_uid), None, Some(true))?;
            let attachment_model = env.model("ir.attachment");
            let company_ids = match params.get("company") {
                Some(company) => {
                    // Python: `company_ids = [int(company_id)]`
                    let company_id = company.to_i64().ok_or_else(|| {
                        OdooError::internal(format!("int() argument must be a number, got {company}"))
                    })?;
                    Value::Array(vec![Value::Int(company_id)])
                }
                None => {
                    // keeping a single query
                    // Python: `attachment.env.user._as_query(ordered=False)
                    //     .subselect(SQL('company_id'))` — the pieces exist
                    // (`Records::_as_query`, `Query::subselect`) but the
                    // resulting SQL cannot travel as a domain-leaf `Value` in
                    // `search_fetch` (the ORM's domain convention carries
                    // queries as tokens, not SQL): the leaf needs an SQL token.
                    let _ = attachment_model.env().user();
                    todo!("TODO(port): binary.py:274 builds res_id IN subselect(SQL('company_id')) — the domain leaf convention needs a token for an SQL right-hand value (odoo-orm)")
                }
            };
            let attachment = ret_records(
                attachment_model
                    .call(
                        "search_fetch",
                        &[v!([
                            v!(["res_model", "=", "res.company"]),
                            v!(["res_field", "=", "logo_web"]),
                            v!(["res_id", "in", company_ids]),
                        ])],
                        &vals! {"limit": 1},
                    )
                    .await?,
            )?;
            if !attachment.is_empty() {
                // Python: `stream = attachment._to_http_stream()` — the model
                // method answers an object token (see `find_content_stream`).
                let stream_value = ret_value(attachment.call("_to_http_stream", &[], &Object::new()).await?)?;
                let mut stream = stream_from_token(&stream_value)?;
                let mimetype = attachment.get("mimetype").await?.to_string();
                let download_ext = if mimetype.contains("/svg") { ".svg" } else { imgext };
                stream.download_name = Some(format!("{imgname}{download_ext}"));
                stream.public = true;
                Ok(stream.get_response(req, None, None, Some(DEFAULT_STREAM_CSP)).await?)
            } else {
                let stream = Stream::from_path("web/static/img/nologo.png", &[], false)?;
                Ok(stream.get_response(req, None, None, Some(DEFAULT_STREAM_CSP)).await?)
            }
        }
        .await;
        match response {
            Ok(response) => Ok(response),
            Err(exc) => {
                // `except Exception:  # noqa: BLE001`
                _logger().warning(format!(
                    "While retrieving the company logo, using the Odoo logo instead: {exc}"
                ));
                let stream = Stream::from_path(&format!("web/static/img/{imgname}{imgext}"), &[], false)?;
                stream.get_response(req, None, None, Some(DEFAULT_STREAM_CSP)).await
            }
        }
    }
}

/// `get_fonts(fontname=None)`: return a list of base64 encoded fonts.
///
/// Those fonts will be proposed to the user when creating a signature
/// using mode 'auto'.
///
/// :return: base64 encoded fonts
/// :rtype: list
async fn get_fonts(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let fontname = params.opt_str("fontname")?;
    let supported_exts = [".ttf", ".otf", ".woff", ".woff2"];
    let mut fonts: Vec<Value> = Vec::new();
    let fonts_directory = file_path("web/static/fonts/sign", &[], &[], true)?;

    /// `base64.b64encode(font_file.read())` of one font file.
    fn read_font(path: &std::path::Path, filter_ext: &[&str]) -> OdooResult<Value> {
        let mut font_file = file_open(&path.to_string_lossy(), "rb", filter_ext, &[])?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut font_file, &mut data)?;
        Ok(Value::Str(BinaryBytes::new(data, "").to_base64()))
    }

    if let Some(fontname) = fontname {
        let font_path = fonts_directory.join(fontname);
        fonts.push(read_font(&font_path, &supported_exts)?);
    } else {
        let mut font_filenames: Vec<String> = std::fs::read_dir(&fonts_directory)
            .map_err(|e| OdooError::internal(format!("cannot list {fonts_directory:?}: {e}")))?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|filename| supported_exts.iter().any(|ext| filename.ends_with(ext)))
            .collect();
        font_filenames.sort();
        for filename in font_filenames {
            fonts.push(read_font(&fonts_directory.join(&filename), &supported_exts)?);
        }
    }
    jsonrpc_result(req, &Value::Array(fonts)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::stream::content_disposition;

    /// `clean`: the `<` characters of uploaded names are dropped.
    #[test]
    fn test_clean() {
        assert_eq!(clean("hello.txt"), "hello.txt");
        assert_eq!(clean("<svg onload=alert(1)>"), "svg onload=alert(1)>");
        assert_eq!(clean("a<b<c"), "abc");
        assert_eq!(clean(""), "");
    }

    /// The Safari branch of `upload_attachment` (binary.py:231):
    /// `unicodedata.normalize('NFD', filename)` decomposes the accented
    /// characters (é 'e' + combining accent) and leaves everything else as is.
    #[test]
    fn test_nfd_normalize() {
        use unicode_normalization::UnicodeNormalization;
        // é -> e + U+0301, like Python's NFD
        assert_eq!("café.txt".nfd().collect::<String>(), "cafe\u{301}.txt");
        // a full name with accents, as an uploaded file name
        assert_eq!(
            "R\u{e9}sum\u{e9} (final).pdf".nfd().collect::<String>(),
            "Re\u{301}sume\u{301} (final).pdf"
        );
        // ASCII and CJK names pass through NFD unchanged
        assert_eq!("report_2026.pdf".nfd().collect::<String>(), "report_2026.pdf");
        assert_eq!("\u{4f60}\u{597d}.txt".nfd().collect::<String>(), "\u{4f60}\u{597d}.txt");
        // NFC input is decomposed, not composed (ñ -> n + U+0303)
        assert_eq!("\u{f1}".nfd().collect::<String>(), "n\u{303}");
    }

    /// The rendered `BAD_X_SENDFILE_ERROR` (the `format` escapes).
    #[test]
    fn test_bad_x_sendfile_error() {
        let message = BAD_X_SENDFILE_ERROR
            .replace("{{", "{")
            .replace("}}", "}")
            .replace("{data_dir}", "/tmp/odoo");
        assert!(message.contains("Odoo is running with --x-sendfile"), "{message}");
        assert!(message.contains("location /web/filestore {"), "{message}");
        assert!(message.contains("alias /tmp/odoo/filestore;"), "{message}");
        assert!(!message.contains("{{"), "{message}");
    }

    /// The `(model, ids)` pair standing for a recordset argument (the calling
    /// convention of `ir.binary`), and the `Stream` token round-trip of
    /// `stream_from_token`.
    #[test]
    fn test_record_arg_and_stream_token() {
        use odoo_http::stream::StreamType;
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::{ModelClass, ModelMeta};
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("test_web_binary_record_arg", Vec::new());
        registry.set_model("ir.attachment", Arc::new(ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"))));
        let env = Environment::detached(Arc::new(registry));
        let attachment = env.model("ir.attachment").browse(vec![4, 8]);

        let value = record_arg(&attachment).unwrap();
        assert_eq!(value, v!(["ir.attachment", v!([4, 8])]));

        // a Stream answers as an object token and comes back whole
        let stream = Stream::new(StreamType::Data, Some(b"hi".to_vec()), None, None).unwrap();
        let token = odoo::tokens::to_token(stream);
        assert!(odoo::tokens::is_token(&token));
        let stream = stream_from_token(&token).unwrap();
        assert_eq!(stream.read().unwrap(), b"hi");
        // not a token (or of another type): an internal error, not a stream
        assert!(stream_from_token(&v!({"a": 1})).is_err());
        assert!(stream_from_token(&odoo::tokens::to_token(7u8)).is_err());
        odoo::tokens::release_token(&token);
    }

    /// The `content_disposition` of a download (the header `base()` sets).
    #[test]
    fn test_content_disposition() {
        assert_eq!(
            content_disposition("Sales (sale.order).csv", "attachment").unwrap(),
            "attachment; filename*=UTF-8''Sales%20%28sale.order%29.csv"
        );
    }

    /// `merged_params`: the path arguments overlay the query/form kwargs.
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

    /// The routes of `defs()`, in order, against the `@route` decorators of
    /// the Python files (`binary.py` then `export.py`).
    #[test]
    fn test_defs() {
        let routes = defs();
        let expected: &[(&str, RouteType, Auth, bool, Option<bool>, Option<&str>)] = &[
            ("/web/filestore/<path:_path>", RouteType::Http, Auth::None, false, None, None),
            ("/web/content", RouteType::Http, Auth::Public, true, None, None),
            ("/web/content/<string:xmlid>", RouteType::Http, Auth::Public, true, None, None),
            ("/web/content/<string:xmlid>/<string:filename>", RouteType::Http, Auth::Public, true, None, None),
            ("/web/content/<int:id>", RouteType::Http, Auth::Public, true, None, None),
            ("/web/content/<int:id>/<string:filename>", RouteType::Http, Auth::Public, true, None, None),
            ("/web/content/<string:model>/<int:id>/<string:field>", RouteType::Http, Auth::Public, true, None, None),
            ("/web/content/<string:model>/<int:id>/<string:field>/<string:filename>", RouteType::Http, Auth::Public, true, None, None),
            ("/web/assets/<string:unique>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<string:xmlid>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<string:xmlid>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<string:xmlid>/<int:width>x<int:height>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<string:xmlid>/<int:width>x<int:height>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<string:model>/<int:id>/<string:field>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<string:model>/<int:id>/<string:field>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<string:model>/<int:id>/<string:field>/<int:width>x<int:height>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<string:model>/<int:id>/<string:field>/<int:width>x<int:height>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<int:id>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<int:id>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<int:id>/<int:width>x<int:height>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<int:id>/<int:width>x<int:height>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<int:id>-<string:unique>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<int:id>-<string:unique>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<int:id>-<string:unique>/<int:width>x<int:height>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/image/<int:id>-<string:unique>/<int:width>x<int:height>/<string:filename>", RouteType::Http, Auth::Public, true, Some(false), None),
            ("/web/binary/upload_attachment", RouteType::Http, Auth::User, false, None, None),
            ("/web/binary/company_logo", RouteType::Http, Auth::None, false, None, Some("*")),
            ("/logo", RouteType::Http, Auth::None, false, None, Some("*")),
            ("/logo.png", RouteType::Http, Auth::None, false, None, Some("*")),
            ("/web/sign/get_fonts", RouteType::JsonRpc, Auth::None, false, None, None),
            ("/web/sign/get_fonts/<string:fontname>", RouteType::JsonRpc, Auth::None, false, None, None),
            // export.py
            ("/web/export/formats", RouteType::JsonRpc, Auth::User, true, None, None),
            ("/web/export/get_fields", RouteType::JsonRpc, Auth::User, true, None, None),
            ("/web/export/namelist", RouteType::JsonRpc, Auth::User, true, None, None),
            ("/web/export/csv", RouteType::Http, Auth::User, false, None, None),
            ("/web/export/xlsx", RouteType::Http, Auth::User, false, None, None),
        ];
        assert_eq!(routes.len(), expected.len(), "route count mismatch");
        for (route, (path, type_, auth, readonly, save_session, cors)) in routes.iter().zip(expected) {
            assert_eq!(route.path, *path, "route order/paths differ");
            assert_eq!(route.type_, *type_, "{path}");
            assert_eq!(route.auth, *auth, "{path}");
            let Readonly::Fixed(readonly_flag) = route.readonly else {
                panic!("readonly of {path} must be a fixed flag");
            };
            assert_eq!(readonly_flag, *readonly, "{path}");
            assert_eq!(route.save_session, *save_session, "{path}");
            assert_eq!(route.cors, *cors, "{path}");
        }
    }
}
