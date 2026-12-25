//! Port of `odoo/addons/account/controllers/download_docs.py` (unit
//! account-ctl-download_docs).
//!
//! The unit carries the four controller files of the `account` addon: this
//! file ports `download_docs.py`; the other files are the submodules
//! [`portal`] (`portal.py`), [`terms`] (`terms.py`) and [`webmanifest`]
//! (`webmanifest.py`). The Python `Controller` classes become a set of routes
//! ([`defs()`]) plus one handler function per controller method
//! (docs/HTTP_DESIGN.md §3).

// The bodies deferred to the integrator (`todo!()` at the portal-addon helper
// calls) leave the statements that follow them unreachable; those statements
// are kept, so the integrator only replaces the `todo!`s.
#![allow(unreachable_code)]

/// Wrap one async handler into the boxed [`Handler`] shape of the routing map.
/// Defined before the submodule declarations: the child modules (`portal`,
/// `terms`) use it.
macro_rules! http_handler {
    ($name:ident) => {{
        let handler: Handler =
            Arc::new(|req: &Request, args: RouteArgs| Box::pin(async move { $name(req, args).await }));
        handler
    }};
}

#[path = "download_docs/portal.rs"]
pub mod portal;
#[path = "download_docs/terms.rs"]
pub mod terms;
#[path = "download_docs/webmanifest.rs"]
pub mod webmanifest;

use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Auth, Handler, Readonly, Route, RouteArgs, RouteType};
use odoo_http::stream::content_disposition;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_tools::mimetypes::get_extension;
use odoo_tools::misc::collections::OrderedSet;
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

/// The `_items_per_page` of `portal.CustomerPortal` (portal.py:153), the
/// default page size of the portal lists.
pub const ITEMS_PER_PAGE: i64 = 80;

// ---------------------------------------------------------------------------
// Shared helpers of the controller units (the dynamic-call shapes; units
// cannot reference each other, so this transcribes the convention of the
// `account` model units — INTEGRATION: point the callers at one shared copy
// once the units are merged).
// ---------------------------------------------------------------------------

/// The parameters of one handler call: the query/form kwargs overlaid with
/// the path arguments (the dispatchers' `dict(request.params, **args)`).
pub fn merged_params(args: &RouteArgs) -> Object {
    let mut params = args.kwargs.clone();
    for (key, value) in &args.path {
        params.insert(key.clone(), value.clone());
    }
    params
}

/// The value carried by a model-call result.
pub fn ret_value(ret: Ret) -> OdooResult<Value> {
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

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The recordset carried by a model-call result (`Records::call` returns a
/// `Ret`; the dynamic `Value` shape cannot hold a recordset).
pub fn ret_records(ret: Ret) -> OdooResult<Records> {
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

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`; a recordset result reads as its ids).
pub fn call_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => ids_value(&recs),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => recs_of_value(&value, model),
    }
}

/// The ids of a recordset as the `Value` a dynamic call carries. A stored id
/// travels as an `Int`, an empty recordset is falsy (`False`), like in
/// Python. A singleton travels as a bare `Int`, a multi as a list.
pub fn ids_value(recs: &Records) -> Value {
    match recs.len() {
        0 => Value::Bool(false),
        1 => recs.ids()[0].to_value(),
        _ => Value::from_vec(recs.ids().iter().map(Id::to_value)),
    }
}

/// The ids a dynamic-call argument stands for.
pub fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(_) | Value::Object(_) => {
            if let Ok(id) = Id::from_value(value) {
                ids.push(id);
            }
        }
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                for item in items {
                    if let Ok(id) = Id::from_value(item) {
                        ids.push(id);
                    }
                }
            }
        }
        _ => {}
    }
    ids
}

/// Browse the ids a dynamic-call argument stands for on ``model``.
pub fn recs_of_value(value: &Value, model: &Records) -> Records {
    model.browse(ids_of_value(value))
}

/// A domain as the legacy list `Value` the searches take (`Domain` values
/// cannot travel through the calling convention as such).
pub fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// The `TypeError` of a missing required argument (the Python function
/// binding raises one when the params do not carry the parameter).
pub fn missing_argument(fname: &str, name: &str) -> OdooError {
    OdooError::internal(format!("{fname}() missing 1 required positional argument: '{name}'"))
}

/// `request.render(template, qcontext=None, lazy=True)` — the lazy branch of
/// [`odoo_http::requestlib::Request::render`]: the template and the rendering
/// context are set on the response and the actual rendering occurs at the end
/// of the dispatching.
///
/// NOTE(integrator): inlined because `Request::render`'s future is not `Send`
/// (its `!lazy` branch holds `&Response` across an await while `ResponseBody`
/// carries an axum body that is `!Sync`), so a `Handler` future cannot call
/// it. This is the same code as the `lazy=true` call; switch to
/// `req.render(template, qcontext, true).await` once http-core's render is
/// `Send` (the rendering itself stays a `todo!` of `Response::render` until
/// the ir.qweb engine exists).
pub fn render_template(template: &str, qcontext: Option<Object>) -> OdooResult<Response> {
    let mut response = Response::new(ResponseBody::Empty);
    response.set_default(Some(template), qcontext, None);
    Ok(response)
}

/// `request.make_response(data, headers=[...])` with header pairs (`name`,
/// `value`). The port carries no `http` crate dependency, so the empty header
/// map of a fresh `Response` (`into_parts`) stands in for `HeaderMap()`.
pub async fn make_response_with_headers(
    req: &Request,
    data: impl Into<ResponseBody>,
    headers: &[(&'static str, String)],
) -> OdooResult<Response> {
    let (_, mut map, _) = Response::new(ResponseBody::Empty).into_parts();
    for (name, value) in headers {
        let value = value
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid header {name:?}: {e}")))?;
        map.insert(*name, value);
    }
    req.make_response(data, map, None, 200).await
}

/// A `type='jsonrpc'` route returns a plain value in Python; the port's
/// handlers return a `Response`, so the result is serialized here (the
/// JSON-RPC envelope itself is applied by the dispatcher — docs/HTTP_DESIGN.md
/// §3). This is `Request::make_json_response` for a caller-provided empty
/// header set.
pub fn jsonrpc_result(req: &Request, result: &Value) -> OdooResult<Response> {
    let _ = req;
    let data = odoo_http::requestlib::json_dumps(result);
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

// ---------------------------------------------------------------------------
// download_docs.py
// ---------------------------------------------------------------------------

/// `_get_headers(filename, filetype, content)`: the response headers of a
/// document download, as (name, value) pairs.
pub fn _get_headers(
    filename: &str,
    filetype: &str,
    content: &[u8],
) -> OdooResult<Vec<(&'static str, String)>> {
    Ok(vec![
        ("Content-Type", filetype.to_string()),
        ("Content-Length", content.len().to_string()),
        ("Content-Disposition", content_disposition(filename, "attachment")?),
        ("X-Content-Type-Options", "nosniff".to_string()),
    ])
}

/// `_build_zip_from_data(docs_data)`: pack the documents (`{'filename': ..,
/// 'content': ..}` dicts) into an in-memory zip
/// (`zipfile.ZipFile(buffer, 'w', compression=zipfile.ZIP_DEFLATED)`).
pub fn _build_zip_from_data(docs_data: &Value) -> OdooResult<Vec<u8>> {
    // buffer = io.BytesIO()
    let buffer = std::io::Cursor::new(Vec::new());
    // zipfile.ZipFile(buffer, 'w', compression=zipfile.ZIP_DEFLATED)
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut zipfile_obj = zip::ZipWriter::new(buffer);
    for doc_data in docs_data.as_slice().unwrap_or_default() {
        // zipfile_obj.writestr(doc_data['filename'], bytes(doc_data['content']))
        let doc = doc_data.as_object().ok_or_else(|| {
            OdooError::internal(format!(
                "_build_zip_from_data: the doc data must be a dict, got {}",
                doc_data.type_name()
            ))
        })?;
        let filename = doc.get("filename").ok_or_else(|| {
            OdooError::internal("_build_zip_from_data: the doc data has no 'filename'")
        })?;
        let content = doc.get("content").ok_or_else(|| {
            OdooError::internal("_build_zip_from_data: the doc data has no 'content'")
        })?;
        // bytes(content): the Python bytes() only accepts the binary documents
        let content = content.as_binary().ok_or_else(|| {
            OdooError::internal(format!(
                "_build_zip_from_data: the doc content must be bytes, got {}",
                content.type_name()
            ))
        })?;
        zipfile_obj
            .start_file(filename.to_string(), options)
            .map_err(|e| OdooError::internal(format!("cannot write the zip entry {filename}: {e}")))?;
        zipfile_obj
            .write_all(content)
            .map_err(|e| OdooError::internal(format!("cannot write the zip entry {filename}: {e}")))?;
    }
    // return buffer.getvalue()
    let buffer = zipfile_obj
        .finish()
        .map_err(|e| OdooError::internal(format!("cannot finalize the zip: {e}")))?;
    Ok(buffer.into_inner())
}

/// `rename_duplicates(docs)`, the nested function of
/// `download_move_attachments` (download_docs.py:75): rename the documents
/// that share a filename (`"INV.pdf"`, `"INV (1).pdf"`, ...).
pub fn rename_duplicates(mut docs: Vec<Object>) -> Vec<Object> {
    let mut seen: HashMap<String, i64> = HashMap::new();
    for doc in docs.iter_mut() {
        let name = doc
            .get("filename")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if !seen.contains_key(&name) {
            seen.insert(name, 0);
        } else {
            let count = seen.get(&name).copied().unwrap_or_default() + 1;
            seen.insert(name.clone(), count);
            // base, *ext = name.rsplit('.', 1)
            let (base, ext) = match name.rsplit_once('.') {
                Some((base, ext)) => (base.to_string(), Some(ext.to_string())),
                None => (name.clone(), None),
            };
            let new_name = match ext {
                Some(ext) => format!("{base} ({count}).{ext}"),
                None => format!("{base} ({count})"),
            };
            doc.insert("filename".into(), Value::from(new_name.clone()));
            seen.insert(new_name, 0);
        }
    }
    docs
}

/// `get_zip_name(moves)`, the nested function of `download_move_attachments`
/// (download_docs.py:89): the zip name for a set of moves.
async fn get_zip_name(req: &Request, moves: &Records) -> OdooResult<String> {
    // move_types = set(moves.mapped('move_type'))
    let mapped = moves.mapped("move_type").await?;
    let mut move_types: Vec<&str> = mapped.iter().filter_map(Value::as_str).collect();
    move_types.sort_unstable();
    move_types.dedup();
    let in_set = |names: &[&str]| move_types.iter().all(|t| names.contains(t));
    if in_set(&["in_invoice", "in_refund", "in_receipt"]) {
        // request.env._("VendorBills") — the English source text
        Ok("VendorBills".to_string())
    } else if in_set(&["out_invoice", "out_refund", "out_receipt"]) {
        let _ = req;
        Ok("CustomerInvoices".to_string())
    } else {
        Ok("Documents".to_string())
    }
}

/// `download_invoice_attachments(attachments)` —
/// `/account/download_invoice_attachments/<models("ir.attachment"):attachments>`
/// (`type='http'`, `auth='user'`): download one attachment, or all the
/// attachments of one or several invoices packed in a zip.
async fn download_invoice_attachments(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    // <models("ir.attachment"):attachments>: the recordset the converter bound
    // (its ids travel through the path arguments).
    let attachments = recs_of_value(
        params.get("attachments").unwrap_or(&Value::Bool(false)),
        &req.env()?.model("ir.attachment"),
    );
    attachments.check_access("read").await?;
    // assert all(attachment.res_id and attachment.res_model == 'account.move'
    //            for attachment in attachments)
    for attachment in attachments.iter() {
        let res_id = attachment.get("res_id").await?;
        let res_model = attachment.get("res_model").await?;
        if !res_id.is_truthy() || !res_model.py_eq(&v!("account.move")) {
            return Err(OdooError::internal(
                "assert all(attachment.res_id and attachment.res_model == 'account.move' \
                 for attachment in attachments)",
            ));
        }
    }
    if attachments.len() == 1 {
        // content = attachments.raw.content
        let content = attachments.get("raw").await?;
        let content = content.as_binary().unwrap_or_default().to_vec();
        let name = attachments.get("name").await?.to_string();
        let mimetype = attachments.get("mimetype").await?.to_string();
        let headers = _get_headers(&name, &mimetype, &content)?;
        make_response_with_headers(req, content, &headers).await
    } else {
        // inv_ids = OrderedSet(a.res_id for a in attachments if a.res_id)
        let mut inv_ids: OrderedSet<i64> = OrderedSet::new(Vec::new());
        for attachment in attachments.iter() {
            let res_id = attachment.get("res_id").await?;
            if res_id.is_truthy() {
                inv_ids.add(res_id.to_i64().unwrap_or_default());
            }
        }
        let filename = if inv_ids.len() == 1 {
            let invoice = req
                .env()?
                .model("account.move")
                .browse(inv_ids.into_iter().map(Id::Db).collect::<Vec<_>>());
            ret_value(
                invoice
                    .call("_get_invoice_report_filename", &[], &vals! {"extension": "zip"})
                    .await?,
            )?
            .to_string()
        } else {
            // filename = _('invoices') + '.zip'
            "invoices.zip".to_string()
        };
        let content = ret_value(attachments.call("_build_zip_from_attachments", &[], &Object::new()).await?)?;
        // Python: the method returns the zip `bytes`
        let content = content.as_binary().ok_or_else(|| {
            OdooError::internal(format!(
                "_build_zip_from_attachments must return bytes, got {}",
                content.type_name()
            ))
        })?;
        let headers = _get_headers(&filename, "zip", &content)?;
        make_response_with_headers(req, content.to_vec(), &headers).await
    }
}

/// `download_invoice_documents_filetype(invoices, filetype,
/// allow_fallback=True)` —
/// `/account/download_invoice_documents/<models("account.move"):invoices>/<string:filetype>`
/// (`type='http'`, `auth='user'`): download the legal documents of the
/// invoices (PDF / XML / ...), packed in a zip when there are several.
async fn download_invoice_documents_filetype(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    // def download_invoice_documents_filetype(self, invoices, filetype, allow_fallback=True)
    let invoices = recs_of_value(
        params.get("invoices").unwrap_or(&Value::Bool(false)),
        &req.env()?.model("account.move"),
    );
    let filetype = params.string("filetype")?;
    let allow_fallback = params.get("allow_fallback").map(Value::is_truthy).unwrap_or(true);

    invoices.check_access("read").await?;
    invoices.recs("line_ids").await?.check_access("read").await?;

    // docs_data: the `{'filename', 'filetype', 'content'}` dicts of the moves
    let mut docs_data: Vec<Value> = Vec::new();
    for invoice in invoices.iter() {
        if filetype == "all" {
            let doc_data = ret_value(
                invoice
                    .call(
                        "_get_invoice_legal_documents_all",
                        &[],
                        &vals! {"allow_fallback": allow_fallback},
                    )
                    .await?,
            )?;
            if doc_data.is_truthy() {
                if let Some(items) = doc_data.as_slice() {
                    docs_data.extend(items.iter().cloned());
                }
            }
        } else {
            let doc_data = ret_value(
                invoice
                    .call(
                        "_get_invoice_legal_documents",
                        &[Value::from(&filetype)],
                        &vals! {"allow_fallback": allow_fallback},
                    )
                    .await?,
            )?;
            // The potential export errors are not raised: like the Print, the
            // documents generated here are not meant to be legally valid and
            // are never stored on the invoice.
            if doc_data.is_truthy() {
                if let Some(items) = doc_data.as_slice() {
                    docs_data.extend(items.iter().cloned());
                }
            }
        }
    }

    if docs_data.len() == 1 {
        let doc_data = docs_data[0].as_object().cloned().unwrap_or_default();
        let content = doc_data.get("content").cloned().unwrap_or(Value::Bool(false));
        let content = content.as_binary().unwrap_or_default().to_vec();
        let filename = doc_data.get("filename").map(Value::to_string).unwrap_or_default();
        let filetype = doc_data.get("filetype").map(Value::to_string).unwrap_or_default();
        let headers = _get_headers(&filename, &filetype, &content)?;
        make_response_with_headers(req, content, &headers).await
    } else if docs_data.len() > 1 {
        let docs = Value::from_vec(docs_data.clone());
        let zip_content = _build_zip_from_data(&docs)?;
        // headers = _get_headers(_('invoices') + '.zip', 'zip', zip_content)
        let headers = _get_headers("invoices.zip", "zip", &zip_content)?;
        make_response_with_headers(req, zip_content, &headers).await
    } else {
        // return None — an empty response (the dispatcher's `Response.load(None)`)
        Ok(Response::new(ResponseBody::Empty))
    }
}

/// `download_move_attachments(moves)` —
/// `/account/download_move_attachments/<models("account.move"):moves>`
/// (`type='http'`, `auth='user'`): download the attachments of the moves,
/// renamed per move and packed in a zip.
async fn download_move_attachments(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let moves = recs_of_value(
        params.get("moves").unwrap_or(&Value::Bool(false)),
        &req.env()?.model("account.move"),
    );

    let mut docs_data: Vec<Object> = Vec::new();
    for move_ in moves.iter() {
        // move_prefix = move.name.replace('/', '_') if move.name else None
        let name = move_.get("name").await?;
        let move_prefix = if name.is_truthy() {
            Some(name.as_str().unwrap_or_default().replace('/', "_"))
        } else {
            None
        };
        let docs = ret_value(
            move_
                .call("_get_move_zip_export_docs", &[], &vals! {"allow_fallback": true})
                .await?,
        )?;
        for doc in docs.as_slice().unwrap_or_default() {
            let mut doc = doc.as_object().cloned().unwrap_or_default();
            if let Some(move_prefix) = &move_prefix {
                let filename = doc.get("filename").and_then(Value::as_str).unwrap_or_default();
                // doc["filename"] = f"{move_prefix}{ext}" if ext else move_prefix
                let ext = get_extension(filename);
                let new_name = if ext.is_empty() {
                    move_prefix.clone()
                } else {
                    format!("{move_prefix}{ext}")
                };
                doc.insert("filename".into(), Value::from(new_name));
            }
            docs_data.push(doc);
        }
    }

    if !docs_data.is_empty() {
        let docs_data = rename_duplicates(docs_data);
        let zip_content =
            _build_zip_from_data(&Value::from_vec(docs_data.into_iter().map(Value::Object)))?;
        let zip_name = get_zip_name(req, &moves).await?;
        let headers = _get_headers(&format!("{zip_name}.zip"), "zip", &zip_content)?;
        make_response_with_headers(req, zip_content, &headers).await
    } else {
        // return None
        Ok(Response::new(ResponseBody::Empty))
    }
}

/// The routes of this unit, in the order of the Python files (`download_docs.py`
/// first, then the [`portal`], [`terms`] and [`webmanifest`] submodules — the
/// last one has no routes).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();

    // AccountDocumentDownloadController.download_invoice_attachments
    routes.push(Route {
        path: "/account/download_invoice_attachments/<models(\"ir.attachment\"):attachments>",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(download_invoice_attachments),
    });

    // AccountDocumentDownloadController.download_invoice_documents_filetype
    routes.push(Route {
        path: "/account/download_invoice_documents/<models(\"account.move\"):invoices>/<string:filetype>",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(download_invoice_documents_filetype),
    });

    // AccountDocumentDownloadController.download_move_attachments
    routes.push(Route {
        path: "/account/download_move_attachments/<models(\"account.move\"):moves>",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: http_handler!(download_move_attachments),
    });

    routes.extend(portal::defs());
    routes.extend(terms::defs());
    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `_get_headers`: the four headers of a document download.
    #[test]
    fn test_get_headers() {
        let headers = _get_headers("INV_2026_0001.pdf", "application/pdf", b"0123456789").unwrap();
        let names: Vec<&str> = headers.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            ["Content-Type", "Content-Length", "Content-Disposition", "X-Content-Type-Options"]
        );
        assert_eq!(headers[0].1, "application/pdf");
        assert_eq!(headers[1].1, "10");
        assert_eq!(headers[2].1, "attachment; filename*=UTF-8''INV_2026_0001.pdf");
        assert_eq!(headers[3].1, "nosniff");
    }

    /// `_build_zip_from_data`: the documents become ZIP_DEFLATED entries of
    /// the zip, read back with the same names and contents.
    #[test]
    fn test_build_zip_from_data() {
        let docs = Value::from_vec([
            vals! {"filename": "INV_2026_0001.pdf", "content": Value::binary(b"%PDF-1.4 first")},
            vals! {"filename": "INV_2026_0002.xml", "content": Value::binary(b"<?xml?><invoice/>")},
        ]);
        let zip_content = _build_zip_from_data(&docs).unwrap();
        assert!(!zip_content.is_empty());

        let mut archive =
            zip::ZipArchive::new(std::io::Cursor::new(zip_content)).expect("a readable zip");
        assert_eq!(archive.len(), 2);
        let expected = [
            ("INV_2026_0001.pdf", b"%PDF-1.4 first".to_vec()),
            ("INV_2026_0002.xml", b"<?xml?><invoice/>".to_vec()),
        ];
        for (index, (name, content)) in expected.iter().enumerate() {
            let mut entry = archive.by_index(index).expect("the zip entry");
            assert_eq!(entry.name(), *name);
            // compression=zipfile.ZIP_DEFLATED
            assert_eq!(entry.compression(), CompressionMethod::Deflated);
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut data).unwrap();
            assert_eq!(&data, content);
        }
    }

    /// `rename_duplicates` (download_docs.py:75): the second and further
    /// documents with the same filename get a ` (n)` before the extension;
    /// the counter goes after the base when the name has no dot.
    #[test]
    fn test_rename_duplicates() {
        let doc = |name: &str| {
            let mut object = Object::new();
            object.insert("filename".into(), Value::from(name));
            object
        };
        let names = |docs: Vec<Object>| -> Vec<String> {
            docs.iter()
                .map(|doc| doc.get("filename").and_then(Value::as_str).unwrap_or_default().to_string())
                .collect()
        };
        let renamed = rename_duplicates(vec![doc("INV.pdf"), doc("INV.pdf"), doc("INV.xml"), doc("INV.pdf")]);
        assert_eq!(names(renamed), ["INV.pdf", "INV (1).pdf", "INV.xml", "INV (2).pdf"]);

        let renamed = rename_duplicates(vec![doc("invoices"), doc("invoices")]);
        assert_eq!(names(renamed), ["invoices", "invoices (1)"]);

        // a renamed document takes a fresh slot in `seen`
        let renamed = rename_duplicates(vec![doc("INV.pdf"), doc("INV.pdf"), doc("INV (1).pdf")]);
        assert_eq!(names(renamed), ["INV.pdf", "INV (1).pdf", "INV (1) (1).pdf"]);
    }

    /// `get_extension` (download_docs.py:102): the extension the move prefix
    /// is completed with.
    #[test]
    fn test_get_extension() {
        assert_eq!(get_extension("file.pdf"), ".pdf");
        assert_eq!(get_extension("file"), "");
        assert_eq!(get_extension("archive.tar.gz"), ".gz");
    }

    /// `merged_params`: the path arguments overlay the query/form kwargs.
    #[test]
    fn test_merged_params() {
        let mut kwargs = Object::new();
        kwargs.insert("filetype".into(), Value::from("pdf"));
        kwargs.insert("allow_fallback".into(), Value::from("1"));
        let mut path = Object::new();
        path.insert("invoices".into(), Value::from(42));
        let args = RouteArgs { path, kwargs };
        let params = merged_params(&args);
        assert_eq!(params.int("invoices").unwrap(), 42);
        assert_eq!(params.str("filetype").unwrap(), "pdf");
        // the truthiness the `download=False`-style flags read
        assert_eq!(params.get("allow_fallback").map(Value::is_truthy), Some(true));
    }

    /// The routes of `defs()`, in order, against the `@route` decorators of
    /// the four Python files.
    #[test]
    fn test_defs() {
        let routes = defs();
        let expected: &[(&str, RouteType, Auth, bool, &[&str], bool, Option<&str>)] = &[
            // download_docs.py
            (
                "/account/download_invoice_attachments/<models(\"ir.attachment\"):attachments>",
                RouteType::Http, Auth::User, false, &[], false, None,
            ),
            (
                "/account/download_invoice_documents/<models(\"account.move\"):invoices>/<string:filetype>",
                RouteType::Http, Auth::User, false, &[], false, None,
            ),
            (
                "/account/download_move_attachments/<models(\"account.move\"):moves>",
                RouteType::Http, Auth::User, false, &[], false, None,
            ),
            // portal.py
            ("/my/invoices", RouteType::Http, Auth::User, false, &[], true, None),
            ("/my/invoices/page/<int:page>", RouteType::Http, Auth::User, false, &[], true, None),
            ("/my/invoices/<int:invoice_id>", RouteType::Http, Auth::Public, false, &[], true, None),
            (
                "/my/journal/<int:journal_id>/unsubscribe",
                RouteType::Http, Auth::Public, false, &["GET", "POST"], true, None,
            ),
            (
                "/my/address/country_info/<model(\"res.country\"):country>",
                RouteType::JsonRpc, Auth::Public, true, &["POST"], true, None,
            ),
            // terms.py
            ("/terms", RouteType::Http, Auth::Public, false, &[], true, Some("sitemap_terms")),
        ];
        assert_eq!(routes.len(), expected.len(), "route count mismatch");
        for (route, (path, type_, auth, readonly, methods, website, sitemap)) in
            routes.iter().zip(expected)
        {
            assert_eq!(route.path, *path, "route order/paths differ");
            assert_eq!(route.type_, *type_, "{path}");
            assert_eq!(route.auth, *auth, "{path}");
            let Readonly::Fixed(readonly_flag) = route.readonly else {
                panic!("readonly of {path} must be a fixed flag");
            };
            assert_eq!(readonly_flag, *readonly, "{path}");
            assert_eq!(route.methods, *methods, "{path}");
            assert_eq!(
                route.routing.get("website").map(Value::is_truthy).unwrap_or(false),
                *website,
                "{path}"
            );
            assert_eq!(route.routing.get("sitemap").and_then(Value::as_str), *sitemap, "{path}");
            assert!(route.cors.is_none(), "{path}");
        }
    }
}
