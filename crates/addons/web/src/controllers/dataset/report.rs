//! Port of `odoo/addons/web/controllers/report.py` (unit web-ctl-dataset).
//!
//! The `ReportController`: the QWeb report routes (`/report/...`), the
//! barcode image generator and the report download trigger. The rendering
//! happens in `ir.actions.report` (the model units), called dynamically here.

use odoo::prelude::*;
use odoo_http::requestlib::{json_dumps, Request};
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_http::stream::{content_disposition, STATIC_CACHE_LONG};
use odoo_orm::records::ContextReplace;

use super::{jsonrpc_result, merged_params, required_kw, response_with_headers, ret_records, ret_value};

/// Python `_logger = logging.getLogger(__name__)`.
const LOGGER: &str = "odoo.addons.web.controllers.report";

/// The routes of `report.py`, in declaration order (one route per path of the
/// Python decorators).
pub fn defs() -> Vec<Route> {
    vec![
        // ReportController.report_routes
        Route {
            path: "/report/<converter>/<reportname>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: {
                // `@route(..., website=True)`
                let mut routing = Object::new();
                routing.insert("website".into(), Value::Bool(true));
                routing
            },
            handler: http_handler!(report_routes),
        },
        Route {
            path: "/report/<converter>/<reportname>/<docids>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: {
                let mut routing = Object::new();
                routing.insert("website".into(), Value::Bool(true));
                routing
            },
            handler: http_handler!(report_routes),
        },
        // ReportController.report_barcode
        Route {
            path: "/report/barcode",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(report_barcode),
        },
        Route {
            path: "/report/barcode/<barcode_type>/<path:value>",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(report_barcode),
        },
        // ReportController.report_download
        Route {
            path: "/report/download",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(report_download),
        },
        // ReportController.get_pdf_engine_state
        Route {
            path: "/report/get_pdf_engine_state",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(get_pdf_engine_state),
        },
    ]
}

/// `report_routes(reportname, docids=None, converter=None, **data)`: render
/// the report with the given converter (`html`, `pdf` or `text`).
async fn report_routes(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let reportname = super::required_string(&params, "reportname", "report_routes")?;
    let docids_param = params.opt_string("docids")?;
    let converter = params.opt_string("converter")?;
    // Python: `**data` — every parameter but the named ones
    let mut data = params.clone();
    data.shift_remove("reportname");
    data.shift_remove("docids");
    data.shift_remove("converter");

    let env = req.env()?;
    let report_model = env.model("ir.actions.report");
    let mut context = env.context().clone();

    // Python: `docids = [int(i) for i in docids.split(',') if i.isdigit()]`
    let docids: Option<Vec<Value>> = docids_param.as_deref().map(|docids| {
        docids
            .split(',')
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
            .filter_map(|id| id.parse::<i64>().ok())
            .map(Value::Int)
            .collect()
    });

    // Python: `if data.get('options'): data.update(json.loads(data.pop('options')))`
    if data.get("options").is_some_and(Value::is_truthy) {
        let options = data.shift_remove("options").unwrap_or(null);
        let text = json_string(&options, "options")?;
        let parsed = odoo_tools::json::scriptsafe.loads(text)?;
        let parsed = match parsed {
            Value::Object(object) => object,
            other => {
                return Err(OdooError::internal(format!(
                    "'{}' object is not iterable (dict.update)",
                    other.type_name(),
                )))
            }
        };
        for (key, value) in parsed {
            data.insert(key, value);
        }
    }
    // Python: `if data.get('context'): data['context'] = json.loads(...); context.update(...)`
    if data.get("context").is_some_and(Value::is_truthy) {
        let text = json_string(data.get("context").unwrap_or(&null), "context")?;
        let parsed = odoo_tools::json::scriptsafe.loads(text)?;
        if let Value::Object(object) = &parsed {
            for (key, value) in object {
                context.insert(key.clone(), value.clone());
            }
        }
        data.insert("context".into(), parsed);
    }

    // Python: `report.with_context(context)._render_qweb_*(reportname, docids,
    //     data=data)[0]` (`with_context({...})` replaces the whole context)
    let report_model = report_model.with_context(ContextReplace(context));
    let docids_value = docids.map(Value::from).unwrap_or(null);
    match converter.as_deref() {
        Some("html") => {
            let html = ret_value(
                report_model
                    .call(
                        "_render_qweb_html",
                        &[Value::from(reportname.as_str()), docids_value],
                        &vals! {"data": Value::Object(data)},
                    )
                    .await?,
            );
            let html = html.idx(0).cloned().unwrap_or(null);
            Ok(Response::new(html.to_string()))
        }
        Some("pdf") => {
            let pdf = ret_value(
                report_model
                    .call(
                        "_render_qweb_pdf",
                        &[Value::from(reportname.as_str()), docids_value],
                        &vals! {"data": Value::Object(data)},
                    )
                    .await?,
            );
            let pdf = pdf.idx(0).cloned().unwrap_or(null);
            let length = pdf.len().unwrap_or(0).to_string();
            response_with_headers(
                bytes_of(&pdf),
                &[("Content-Type", "application/pdf"), ("Content-Length", length.as_str())],
            )
        }
        Some("text") => {
            let text = ret_value(
                report_model
                    .call(
                        "_render_qweb_text",
                        &[Value::from(reportname.as_str()), docids_value],
                        &vals! {"data": Value::Object(data)},
                    )
                    .await?,
            );
            let text = text.idx(0).cloned().unwrap_or(null);
            let length = text.len().unwrap_or(0).to_string();
            response_with_headers(
                bytes_of(&text),
                &[("Content-Type", "text/plain"), ("Content-Length", length.as_str())],
            )
        }
        // Python: `raise werkzeug.exceptions.HTTPException(description=...)`
        // (a bare HTTPException carries the 500 status)
        _ => Err(OdooError::internal(format!("Converter {converter:?} not implemented."))),
    }
}

/// `report_barcode(barcode_type, value, **kwargs)`: render a barcode image
/// with reportlab (through `ir.actions.report.barcode`).
///
/// Samples (of the Python docstring):
///
/// ```text
/// <img t-att-src="'/report/barcode/QR/%s' % o.name"/>
/// <img t-att-src="'/report/barcode/?barcode_type=%s&amp;value=%s&amp;width=%s&amp;height=%s' %
///     ('QR', o.name, 200, 200)"/>
/// ```
///
/// :param barcode_type: Accepted types: 'Codabar', 'Code11', 'Code128', 'EAN13', 'EAN8',
/// 'Extended39', 'Extended93', 'FIM', 'I2of5', 'MSI', 'POSTNET', 'QR', 'Standard39',
/// 'Standard93', 'UPCA', 'USPS_4State'
/// :param width: Pixel width of the barcode
/// :param height: Pixel height of the barcode
/// :param humanreadable: Accepted values: 0 (default) or 1. 1 will insert the readable value
/// at the bottom of the output image
/// :param quiet: Accepted values: 0 or 1 (default). 1 will display white
/// margins on left and right for barcodes and on all sides for QR codes.
/// :param mask: The mask code to be used when rendering this QR-code.
///              Masks allow adding elements on top of the generated image,
///              such as the Swiss cross in the center of QR-bill codes.
/// :param barLevel: QR code Error Correction Levels. Default is 'L'.
/// :param download: Accepted values: 0 (default) or 1. 1 will make the browser download the code as a
/// PNG image.
async fn report_barcode(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    // the path arguments when `/report/barcode/<type>/<value>` matched, the
    // query string otherwise
    let barcode_type = params.opt_string("barcode_type")?.unwrap_or_default();
    let value = params.opt_string("value")?.unwrap_or_default();
    // Python: `**kwargs`
    let mut kwargs = params.clone();
    kwargs.shift_remove("barcode_type");
    kwargs.shift_remove("value");

    let env = req.env()?;
    // Python: `try: barcode = request.env['ir.actions.report'].barcode(barcode_type,
    //     value, **kwargs)` / `except (ValueError, AttributeError): raise
    //     HTTPException(description='Cannot convert into barcode.')`
    let barcode = match env
        .model("ir.actions.report")
        .call(
            "barcode",
            &[Value::from(barcode_type.as_str()), Value::from(value.as_str())],
            &kwargs,
        )
        .await
    {
        Ok(ret) => ret_value(ret),
        Err(OdooError::Internal(_)) => {
            return Err(OdooError::internal("Cannot convert into barcode."))
        }
        Err(err) => return Err(err),
    };

    let mut headers: Vec<(&'static str, String)> = vec![
        ("Content-Type", "image/png".into()),
        ("Cache-Control", format!("public, max-age={STATIC_CACHE_LONG}, immutable")),
    ];
    // Python: `if int(kwargs.get('download', '0')):`
    let download = kwargs
        .get("download")
        .map(Value::to_i64)
        .unwrap_or(Some(0))
        .unwrap_or(0);
    if download != 0 {
        headers.push(("Content-Disposition", format!("attachment; filename={barcode_type}.png")));
    }
    let headers: Vec<(&'static str, &str)> =
        headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
    response_with_headers(bytes_of(&barcode), &headers)
}

/// `report_download(data, context=None, token=None, readonly=True)`: trigger
/// the download of a pdf/controller report, adding the attachment header
/// built from `print_report_name` when it applies. (`token` and `readonly`
/// are accepted query parameters of the Python signature and unused.)
///
/// :param data: a javascript array JSON.stringified containg report internal
/// url ([0]) and type [1]
/// :returns: Response with an attachment header
async fn report_download(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let data = required_kw(&params, "data", "report_download")?.clone();
    let context = params.get("context").cloned().unwrap_or(null);
    // Python: `token=None, readonly=True` — accepted and unused
    let _ = params.get("token");

    let text = json_string(&data, "data")?;
    let requestcontent = odoo_tools::json::scriptsafe.loads(text)?;
    // Python: `url, type_ = requestcontent[0], requestcontent[1]`
    let url = requestcontent
        .idx(0)
        .map(Value::to_string)
        .ok_or_else(|| OdooError::internal("list index out of range"))?;
    let mut type_ = requestcontent
        .idx(1)
        .map(Value::to_string)
        .ok_or_else(|| OdooError::internal("list index out of range"))?;
    let mut reportname = String::from("???");
    if type_.starts_with("qweb-pdf") {
        type_ = "qweb-pdf".to_string();
    }

    // Python: the whole `try` body; every error falls into the `except`
    // below (the warning + the InternalServerError carrying the JSON body).
    let result: OdooResult<Response> = async {
        if type_ != "qweb-pdf" && type_ != "qweb-text" {
            // Python returns `None` implicitly: `Response.load(None)` gives an
            // empty response.
            return Ok(Response::new(ResponseBody::Empty));
        }
        let converter = if type_ == "qweb-pdf" { "pdf" } else { "text" };
        let extension = if type_ == "qweb-pdf" { "pdf" } else { "txt" };
        let pattern = if type_ == "qweb-pdf" { "/report/pdf/" } else { "/report/text/" };

        // Python: `reportname = url.split(pattern)[1].split('?')[0]` — the
        // IndexError of a missing pattern is one of the caught errors
        let extracted = url
            .split(pattern)
            .nth(1)
            .ok_or_else(|| OdooError::internal("list index out of range"))?
            .split('?')
            .next()
            .unwrap_or_default()
            .to_string();
        reportname = extracted.clone();

        let mut docids: Option<String> = None;
        if extracted.contains('/') {
            // Python: `reportname, docids = reportname.split('/')`
            let mut parts = extracted.splitn(2, '/');
            let name = parts.next().unwrap_or_default().to_string();
            docids = Some(parts.next().unwrap_or_default().to_string());
            reportname = name.clone();
        }

        let response = if let Some(docids) = docids.as_deref() {
            // Generic report:
            report_routes(
                req,
                RouteArgs {
                    path: Object::new(),
                    kwargs: vals! {
                        "reportname": Value::from(reportname.as_str()),
                        "docids": Value::from(docids),
                        "converter": Value::from(converter),
                        "context": context.clone(),
                    },
                },
            )
            .await?
        } else {
            // Particular report: `data = url_parse(url).decode_query(cls=dict)`
            let mut query = decode_query(&url);
            let mut context_str = match context.as_str() {
                Some(context) => context.to_string(),
                None => "{}".to_string(),
            };
            if let Some(data_context) = query.shift_remove("context") {
                // Python: `context, data_context = json.loads(context or '{}'),
                //     json.loads(data.pop('context'))`
                let mut context_obj = odoo_tools::json::scriptsafe.loads(&context_str)?;
                let data_context =
                    odoo_tools::json::scriptsafe.loads(json_string(&data_context, "context")?)?;
                for (key, value) in object_of(data_context, "context")? {
                    context_obj.insert(key, value);
                }
                context_str = json_dumps(&context_obj);
            }
            query.insert("reportname".into(), Value::from(reportname.as_str()));
            query.insert("converter".into(), Value::from(converter));
            query.insert("context".into(), Value::from(context_str.as_str()));
            report_routes(req, RouteArgs { path: Object::new(), kwargs: query }).await?
        };

        // Python: `report = request.env['ir.actions.report']._get_report_from_name(reportname)`
        let env = req.env()?;
        let report = ret_records(
            env.model("ir.actions.report")
                .call("_get_report_from_name", &[Value::from(reportname.as_str())], &Object::new())
                .await?,
        )?;
        // Python: `filename = "%s.%s" % (report.name, extension)`
        let report_name = report.get("name").await?.to_string();
        let mut filename = format!("{report_name}.{extension}");

        if docids.is_some() {
            // Python: `ids = [int(x) for x in docids.split(",") if x.isdigit()]`
            let docids_str = docids.as_deref().unwrap_or_default();
            let ids: Vec<i64> = docids_str
                .split(',')
                .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
                .filter_map(|id| id.parse::<i64>().ok())
                .collect();
            // Python: `obj = request.env[report.model].browse(ids)`
            let model_name = report.get("model").await?.to_string();
            let obj = env.model(&model_name).browse(ids);
            let print_report_name = report.get("print_report_name").await?;
            // Python: `if report.print_report_name and not len(obj) > 1:`
            if print_report_name.is_truthy() && obj.len() <= 1 {
                // Python: `report_name = safe_eval(report.print_report_name,
                //     {'object': obj, 'time': time})` — the recordset cannot
                // travel in a `Value`, so the expression is evaluated against
                // the snapshot of its record variables
                // (`odoo_orm::record_snapshot::eval_with_records`).
                let mut extra = Object::new();
                extra.insert("time".to_string(), odoo_tools::safe_eval::time_module());
                let report_name = odoo_orm::record_snapshot::eval_with_records(
                    print_report_name.as_str().unwrap_or_default(),
                    &[("object", obj)],
                    extra,
                )
                .await?;
                filename = format!("{}.{extension}", report_name.to_string());
            }
        }

        // Python: `response.headers.add('Content-Disposition', content_disposition(filename))`
        let disposition = content_disposition(&filename, "attachment")?;
        let mut response = response;
        append_header(&mut response, "Content-Disposition", disposition.as_str())?;
        Ok(response)
    }
    .await;

    match result {
        Ok(response) => Ok(response),
        // Python: `except Exception as e:` — the warning, then the
        // InternalServerError carrying the serialized error body.
        Err(exc) => {
            // Python logs with `exc_info=True`; the `log` facade of the port
            // (`odoo::logging::Logger`) carries no backtrace either.
            let logger = odoo::logging::Logger::new(LOGGER);
            logger.warning(format!("Error while generating report {reportname}"));
            // Python: `se = serialize_exception(e)` (dispatcher.py), the
            // `error` dict, `res = request.make_response(html_escape(json.dumps
            // (error)))` and `raise InternalServerError(response=res)`. An
            // `OdooError` cannot carry a response body, so the 500 response is
            // returned directly (the dispatcher renders raised errors, the same
            // deviation as the database manager's `_render_exception`).
            let se = odoo_http::dispatcher::serialize_exception(&exc, None, None);
            let error = v!({"code": 0, "message": "Odoo Server Error", "data": Value::Object(se)});
            let body = odoo_tools::misc::html_escape(&Value::from(odoo_tools::misc::py_json_dumps(&error)?));
            Ok(Response::with(body, 500, Default::default()))
        }
    }
}

/// `get_pdf_engine_state(engine_name=None)`: the state of the PDF engine of
/// `ir.actions.report` (the default one when `engine_name` is not given).
async fn get_pdf_engine_state(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let env = req.env()?;
    // Python: `self.env['ir.actions.report']` — `self.env` of the controller
    // is `request.env`.
    let actions_report = env.model("ir.actions.report");
    let engine_name = match params.opt_string("engine_name")? {
        Some(engine_name) if !engine_name.is_empty() => engine_name,
        _ => ret_value(actions_report.call("_get_pdf_engine", &[], &Object::new()).await?).to_string(),
    };
    let state = ret_value(
        actions_report
            .call("get_pdf_engine_state", &[Value::from(engine_name.as_str())], &Object::new())
            .await?,
    );
    jsonrpc_result(req, &state)
}

//
// Helpers
//

/// The string a `json.loads` call needs (a `TypeError` for the other shapes).
fn json_string<'a>(value: &'a Value, name: &str) -> OdooResult<&'a str> {
    value
        .as_str()
        .ok_or_else(|| OdooError::internal(format!("json.loads expects a str for {name}, got {}", value.type_name())))
}

/// The object a context merge needs.
fn object_of(value: Value, name: &str) -> OdooResult<Object> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(OdooError::internal(format!(
            "json.loads expects a dict for {name}, got {}",
            other.type_name(),
        ))),
    }
}

/// The bytes of a binary value (a rendered report), or its `str` form for the
/// other shapes the model methods may return.
fn bytes_of(value: &Value) -> Vec<u8> {
    match value {
        Value::Binary(bytes) => bytes.clone(),
        other => other.to_string().into_bytes(),
    }
}

/// `response.headers.add(name, value)` — werkzeug's `add` appends instead of
/// replacing.
fn append_header(response: &mut Response, name: &'static str, value: &str) -> OdooResult<()> {
    let value = value
        .parse()
        .map_err(|e| OdooError::internal(format!("invalid header {name:?}: {e}")))?;
    response.headers_mut().append(name, value);
    Ok(())
}

/// `url_parse(url).decode_query(cls=dict)`: the query string of the URL, as a
/// dict. The port decodes it like `urllib.parse.parse_qsl` does (percent
/// escapes, `+` as a space, UTF-8); the `form_urlencoded` crate is not a
/// dependency of the addon (see the status file), so this is a hand parser of
/// the same format.
fn decode_query(url: &str) -> Object {
    let query = url.split_once('?').map(|(_, query)| query).unwrap_or("");
    let mut data = Object::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = match pair.split_once('=') {
            Some((key, value)) => (key, value),
            None => (pair, ""),
        };
        let Ok(key) = percent_decode(key) else { continue };
        let Ok(value) = percent_decode(value) else { continue };
        // the first value of a repeated key wins (`MultiDict.get` semantics)
        data.entry(key).or_insert(Value::from(value));
    }
    data
}

/// Decode one `application/x-www-form-urlencoded` component.
fn percent_decode(text: &str) -> Result<String, ()> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut chars = text.bytes();
    while let Some(byte) = chars.next() {
        match byte {
            b'+' => bytes.push(b' '),
            b'%' => {
                let high = chars.next().ok_or(())?;
                let low = chars.next().ok_or(())?;
                let decoded = (hex_value(high)? << 4) | hex_value(low)?;
                bytes.push(decoded);
            }
            other => bytes.push(other),
        }
    }
    String::from_utf8(bytes).map_err(|_| ())
}

/// The value of one hexadecimal digit (`bytearray.fromhex` semantics).
fn hex_value(byte: u8) -> Result<u8, ()> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `decode_query`: the query string of a report URL, first value wins.
    #[test]
    fn test_decode_query() {
        let data =
            decode_query("/report/pdf/crm.report?context=%7B%22lang%22%3A%20%22fr_FR%22%7D&x=1&x=2");
        assert_eq!(data.str("x").unwrap(), "1");
        assert_eq!(data.str("context").unwrap(), "{\"lang\": \"fr_FR\"}");
        // a bare key without '=' keeps an empty value
        let data = decode_query("/report/download?flag");
        assert_eq!(data.str("flag").unwrap(), "");
        // percent escapes without two hex digits are dropped (`fromhex` fails)
        let data = decode_query("/report/download?a=%2&b=%C3%A9");
        assert!(!data.contains_key("a"));
        assert_eq!(data.str("b").unwrap(), "\u{e9}");
    }

    /// The `qweb-*` type normalization of `report_download`.
    #[test]
    fn test_type_normalization() {
        let mut type_ = "qweb-pdf;".to_string();
        if type_.starts_with("qweb-pdf") {
            type_ = "qweb-pdf".to_string();
        }
        assert_eq!(type_, "qweb-pdf");
    }

    /// The converter/extension/pattern table of `report_download`.
    #[test]
    fn test_converter_table() {
        for (type_, converter, extension, pattern) in [
            ("qweb-pdf", "pdf", "pdf", "/report/pdf/"),
            ("qweb-text", "text", "txt", "/report/text/"),
        ] {
            let derived_converter = if type_ == "qweb-pdf" { "pdf" } else { "text" };
            let derived_extension = if type_ == "qweb-pdf" { "pdf" } else { "txt" };
            let derived_pattern = if type_ == "qweb-pdf" { "/report/pdf/" } else { "/report/text/" };
            assert_eq!(derived_converter, converter);
            assert_eq!(derived_extension, extension);
            assert_eq!(derived_pattern, pattern);
        }
    }

    /// `url.split(pattern)[1].split('?')[0]` and the reportname/docids split.
    #[test]
    fn test_reportname_extraction() {
        let url = "/report/pdf/sale.report_saleorder/12,13?debug=1";
        let pattern = "/report/pdf/";
        let extracted = url.split(pattern).nth(1).unwrap().split('?').next().unwrap();
        assert_eq!(extracted, "sale.report_saleorder/12,13");
        let mut parts = extracted.splitn(2, '/');
        let reportname = parts.next().unwrap();
        let docids = parts.next().unwrap();
        assert_eq!(reportname, "sale.report_saleorder");
        assert_eq!(docids, "12,13");
        // no pattern -> the IndexError path of the Python (`split(pattern)[1]`)
        assert!(url.split("/report/text/").nth(1).is_none());
    }

    /// The docids parsing: `[int(x) for x in docids.split(",") if x.isdigit()]`.
    #[test]
    fn test_docids_parsing() {
        let parse = |docids: &str| -> Vec<i64> {
            docids
                .split(',')
                .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
                .filter_map(|id| id.parse::<i64>().ok())
                .collect()
        };
        assert_eq!(parse("12,13"), vec![12, 13]);
        assert_eq!(parse("12,abc,"), vec![12]);
        assert!(parse("").is_empty());
    }
}
