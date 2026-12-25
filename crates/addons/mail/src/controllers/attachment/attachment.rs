//! Port of `odoo/addons/mail/controllers/attachment.py` (unit
//! mail-ctl-attachment): `class AttachmentController(ThreadController)` and
//! its six routes.
//!
//! Per docs/HTTP_DESIGN.md §3 every `@route` method becomes a handler
//! function plus a `Route` entry; the model calls go through
//! `req.env()?.model(...)` dynamically and the `Store` is the ported
//! `tools/discuss` one. The helpers inherited from `ThreadController`
//! (`_get_thread_with_access_for_post`) and the persona fetch are call
//! seams (see the status file); `_make_zip` needs the `zip` crate, and the
//! markdown rendering of `_render_text_attachment` needs `markdown2` — both
//! stay `todo!()`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;

use odoo::prelude::*;
use odoo::tokens::from_token;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};
use odoo_http::stream::{content_disposition, Stream, STATIC_CACHE_LONG};
use odoo_tools::pdf::{extract_page, PdfAttachment};

use super::shared::{
    current_persona, endpoint_of, ids_of_value, make_route, py_int, rec_ids_value, ret_object,
    ret_to_recs, ret_value, store_as_dict,
};
use crate::tools::discuss::fields::{FieldFn, Fields};
use crate::tools::discuss::routes::{add_guest_to_context, mail_route};
use crate::tools::discuss::{FieldItem, FieldList, Store};

/// `logger = logging.getLogger(__name__)`
const _LOGGER_NAME: &str = "odoo.addons.mail.controllers.attachment";

/// `TEXTUAL_THUMBNAIL_SIZE = 4096`.
pub const TEXTUAL_THUMBNAIL_SIZE: usize = 4096;

/// `SUPPORTED_TEXT_MIMETYPES`.
pub const SUPPORTED_TEXT_MIMETYPES: [&str; 9] = [
    "application/javascript",
    "application/json",
    "application/xml",
    "text/css",
    "text/csv",
    "text/html",
    "text/markdown",
    "text/plain",
    "text/xml",
];

/// `AttachmentController._make_zip(name, attachments)` (attachment.py:40):
/// zip the raw streams of the attachments and answer with the archive.
//
// TODO(port): attachment.py:40 builds the archive with `zipfile` — the zip
// crate is a workspace dependency but not in this unit crate's dependency
// list (streams of `ir.binary._get_stream_from`, ZIP_DEFLATED, the
// BadZipFile catch).
fn _make_zip(_req: &Request, _name: &str, _attachments: &Records) -> OdooResult<Response> {
    todo!(
        "TODO(port): attachment.py:40 _make_zip writes the attachment streams with \
         zipfile — needs the zip crate (see the status file)"
    )
}

/// `mail_attachment_upload(self, ufile, thread_id, thread_model,
/// is_pending=False, **kwargs)` (attachment.py:67): upload an attachment on
/// a thread (`@mail_route(..., methods=["POST"], type="http",
/// auth="public")`).
async fn mail_attachment_upload(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    // Python: `ufile` is a `FileStorage` of the multipart body; the port
    // represents an uploaded file as a `{filename, content_type, data}`
    // object (requestlib.rs, get_http_files).
    let ufile = match args.kwargs.req("ufile")?.as_object() {
        Some(ufile) => ufile,
        None => {
            return Err(OdooError::internal(format!(
                "mail_attachment_upload() got an invalid 'ufile' ({})",
                args.kwargs.req("ufile")?.py_repr()
            )))
        }
    };
    let thread_id = args.kwargs.req("thread_id")?;
    let thread_model = args.kwargs.str("thread_model")?.to_string();
    // `if is_pending and is_pending != "false":`
    let is_pending = args.kwargs.get("is_pending").unwrap_or(&Value::Bool(false)).clone();
    let is_pending = is_pending.is_truthy() && !is_pending.py_eq(&v!("false"));

    let thread =
        _get_thread_with_access_for_post(req, &thread_model, thread_id, args.kwargs.clone()).await?;
    if thread.is_empty() {
        // raise NotFound()
        return Err(req.not_found(None));
    }
    let (user, guest) = current_persona(&env).await?;
    if thread_model == "discuss.channel" && user.is_empty() && guest.is_empty() {
        return Err(req.not_found(None));
    }
    let mut vals = vals! {
        "name": ufile.str("filename")?,
        "raw": Value::binary(ufile.binary("data")?.to_vec()),
        "res_id": py_int(thread_id)?,
        "res_model": thread_model,
    };
    // `if company_id := thread._mail_get_companies()[thread.id]:` — the
    // company recordset of the thread crosses the dynamic call as its id
    // (ORM contract §14).
    let companies = ret_object(
        thread.call("_mail_get_companies", &[], &Object::new()).await?,
        "mail.thread._mail_get_companies",
    )?;
    let thread_key = thread.id()?.to_value().to_string();
    let company_id = companies.get(&thread_key).cloned().unwrap_or(Value::Bool(false));
    if company_id.is_truthy() {
        vals.insert("company_id".into(), company_id);
    } else if let Some(cids) = req.cookies().await.get("cids").filter(|cids| cids.is_truthy()) {
        // `active_company_ids = [int(cid) for cid in cids.split("-")]`
        let active_company_ids: Vec<i64> = cids
            .as_str()
            .unwrap_or_default()
            .split('-')
            .map(|cid| py_int(&Value::from(cid)))
            .collect::<OdooResult<Vec<_>>>()?;
        let user_company = env.user().get("company_id").await?.to_i64();
        // `request.env.user.company_id.id if ... in active_company_ids else
        //  active_company_ids[0]`
        let company_id = match user_company {
            Some(id) if active_company_ids.contains(&id) => id,
            _ => active_company_ids
                .first()
                .copied()
                .ok_or_else(|| OdooError::internal("list index out of range (active_company_ids[0])"))?,
        };
        vals.insert("company_id".into(), v!(company_id));
    }
    if is_pending {
        // Add this point, the message related to the uploaded file does
        // not exist yet, so we use those placeholder values instead.
        vals.insert("res_id".into(), v!(0));
        vals.insert("res_model".into(), v!("mail.compose.message"));
    }
    let user_share = env.user().get("share").await?.is_truthy();
    // `try: ... create ... except AccessError: res = {"error": ...}`
    let res = match upload_attachment(&env, vals, &args.kwargs, user_share).await {
        Ok(res) => res,
        Err(OdooError::AccessError(_)) => {
            v!({"error": "You are not allowed to upload an attachment here."})
        }
        Err(e) => return Err(e),
    };
    Ok(req.make_json_response(&res, Default::default(), None, 200).await?)
}

/// The `try` block of `mail_attachment_upload` (attachment.py:100-111):
/// create the attachment, post-add hook, and add it to a store.
async fn upload_attachment(
    env: &Environment,
    vals: Object,
    kwargs: &Object,
    user_share: bool,
) -> OdooResult<Value> {
    // sudo: ir.attachment - posting a new attachment on an accessible thread
    let attachment = env.model("ir.attachment").sudo(true).create(vec![vals]).await?;
    attachment.call("_post_add_create", &[], kwargs).await?;
    let store = Store::new(None, None, None, None).await?;
    // `store.add(attachment, lambda res: (res.from_method(...), res.from_method(...)))`
    let fields = Fields::Fn(FieldFn::new(move |res: &Arc<FieldList>| {
        let res = Arc::clone(res);
        Box::pin(async move {
            let mut params = Object::new();
            params.insert("chatter_fields".into(), Value::from(!user_share));
            FieldList::from_method(&res, "_store_attachment_fields", false, params).await?;
            FieldList::from_method(&res, "_store_ownership_fields", false, Object::new()).await?;
            Ok(())
        }) as Pin<Box<dyn Future<Output = OdooResult<()>> + Send>>
    }));
    store.add(Some(&attachment), fields, false, None, false).await?;
    // `res = {"data": {"store_data": store, "attachment_id": attachment.id}}`
    // — the store JSON-serializes through its `as_dict` (json_default).
    let mut data = Object::new();
    data.insert("store_data".into(), store_as_dict(&store).await?);
    data.insert("attachment_id".into(), attachment.id()?.to_value());
    Ok(v!({"data": data}))
}

/// `ThreadController._get_thread_with_access_for_post(thread_model,
/// thread_id, **kwargs)` — the inherited helper of `thread.py` (unit
/// mail-ctl-thread), returning the thread recordset with posting access.
async fn _get_thread_with_access_for_post(
    _req: &Request,
    _thread_model: &str,
    _thread_id: &Value,
    _kwargs: Object,
) -> OdooResult<Records> {
    todo!("TODO(port): attachment.py:69 uses thread.py:_get_thread_with_access_for_post (unit mail-ctl-thread)")
}

/// The token of one attachment in `access_token_by_attachment_id` (a
/// `KeyError` in Python when the id is not a requested one). The Python dict
/// is a `Vec<(i64, Value)>` of pairs here — the `indexmap` crate is not in
/// the unit dependency list, and the insertion order is what the iteration
/// of the Python dict keeps.
fn token_of(tokens_by_id: &[(i64, Value)], id: i64) -> OdooResult<Value> {
    tokens_by_id
        .iter()
        .find(|(attachment_id, _)| *attachment_id == id)
        .map(|(_, token)| token.clone())
        .ok_or_else(|| OdooError::internal(format!("KeyError: {id} (access_token_by_attachment_id)")))
}

/// `mail_attachment_delete(self, access_token_by_attachment_id,
/// keep_on_messages=False)` (attachment.py:116): delete the given
/// attachments at once, so that removing several of them, such as the copies
/// of a same file, takes a single query.
///
/// :param dict access_token_by_attachment_id: ownership token of each
///     attachment to delete, keyed by attachment id. A token may be None to
///     rely on the access rights only.
/// :param bool keep_on_messages: only unlink the attachments posted on a
///     message from their thread, keeping them on that message. Set when
///     deleting from the attachment list of a record, as trimming that list
///     is not meant to edit the messages of the record.
/// :return: the ids of the attachments that were kept on their message
async fn mail_attachment_delete(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    // `{int(attachment_id): access_token for ...}`
    let access_token_by_id = args.kwargs.req("access_token_by_attachment_id")?.as_object().ok_or_else(|| {
        OdooError::internal("access_token_by_attachment_id: expected a dict of token by attachment id")
    })?;
    let mut tokens_by_id: Vec<(i64, Value)> = Vec::new();
    for (attachment_id, access_token) in access_token_by_id {
        tokens_by_id.push((py_int(&Value::from(attachment_id))?, access_token.clone()));
    }
    let keep_on_messages =
        args.kwargs.opt_bool("keep_on_messages")?.unwrap_or(false);
    let attachments = env
        .model("ir.attachment")
        .browse(tokens_by_id.iter().map(|(attachment_id, _)| *attachment_id).collect::<Vec<i64>>())
        .exists()
        .await?;
    let messages = env
        .model("mail.message")
        .sudo(true)
        .search(
            &v!([v!(["attachment_ids", "in", Value::from_vec(attachments.ids().iter().map(Id::to_value))])]),
            0,
            None,
            None,
        )
        .await?;
    // `is_allowed = len(attachments) == len(access_token_by_attachment_id)
    //  and attachments._has_attachments_ownership([...])`
    let ownership_tokens: Vec<Value> = attachments
        .ids()
        .iter()
        .map(|id| id.as_i64().map(|id| token_of(&tokens_by_id, id)).transpose())
        .collect::<OdooResult<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    let is_allowed = attachments.len() == tokens_by_id.len()
        && ret_value(
            attachments
                .call("_has_attachments_ownership", &[Value::from_vec(ownership_tokens)], &Object::new())
                .await?,
            "ir.attachment._has_attachments_ownership",
        )?
        .is_truthy();
    if !is_allowed {
        let visible = attachments.filtered(|attachment| {
            let attachment = attachment.clone();
            // the async predicate boxes must be `'static`, so the filter
            // carries its own copies of the token table and the messages
            let tokens_by_id = tokens_by_id.clone();
            let messages = messages.clone();
            Box::pin(async move {
                let attachment_id = attachment.id()?.as_i64().unwrap_or_default();
                let token = token_of(&tokens_by_id, attachment_id)?;
                let owned = ret_value(
                    attachment
                        .call("_has_attachments_ownership", &[v!([token])], &Object::new())
                        .await?,
                    "ir.attachment._has_attachments_ownership",
                )?
                .is_truthy();
                if owned {
                    return Ok(true);
                }
                if attachment.has_access("read").await? {
                    return Ok(true);
                }
                // `any(message.sudo(False).has_access("read") for message in
                //      messages if attachment in message.attachment_ids)`
                let attachment_value = attachment.id()?.to_value();
                for message in messages.iter() {
                    let message_attachment_ids = message.get("attachment_ids").await?;
                    let in_message = message_attachment_ids
                        .as_slice()
                        .unwrap_or(&[])
                        .iter()
                        .any(|id| id.py_eq(&attachment_value));
                    if in_message && message.sudo(false).has_access("read").await? {
                        return Ok(true);
                    }
                }
                Ok(false)
            })
        })
        .await?;
        let visible_ids: Vec<i64> =
            visible.ids().iter().filter_map(Id::as_i64).collect();
        // `if removed_ids := [attachment_id for attachment_id in ... if
        //  attachment_id not in visible.ids]:`
        let removed_ids: Vec<i64> = tokens_by_id
            .iter()
            .map(|(attachment_id, _)| *attachment_id)
            .filter(|attachment_id| !visible_ids.contains(attachment_id))
            .collect();
        if !removed_ids.is_empty() {
            let (user, guest) = current_persona(&env).await?;
            let target = if !user.is_empty() { user } else { guest };
            if !target.is_empty() {
                // Notify from a new cursor, as NotFound rolls the request
                // back.
                notify_attachment_deletions(&env, &target, &removed_ids);
            }
            // raise NotFound()
            return Err(req.not_found(None));
        }
        // raise AccessError(self.env._("You are not allowed to delete this attachment."))
        return Err(OdooError::access("You are not allowed to delete this attachment."));
    }
    let mut posted = attachments.browse(());
    let mut orphans = attachments.clone();
    for message in messages.iter() {
        let message_attachments = attachments.env().model("ir.attachment").browse(ids_of_value(
            &message.get("attachment_ids").await?,
        )?);
        let message_attachments = attachments.intersect(&message_attachments)?;
        posted = posted.union_one(&message_attachments)?;
        if keep_on_messages {
            // sudo: ir.attachment: access is validated with _has_attachments_ownership
            message_attachments
                .sudo(true)
                .call("_unlink_from_thread_and_notify", &[rec_ids_value(&message)?], &Object::new())
                .await?;
            orphans = orphans.difference(&message_attachments)?;
            continue;
        }
        let model = message.get("model").await?;
        let thread = env
            .try_model(model.as_str().ok_or_else(|| {
                OdooError::internal(format!("mail.message.model: expected a model name, got {}", model.py_repr()))
            })?)?
            .browse(message.get("res_id").await?.to_i64().unwrap_or_default());
        let body = message.get("body").await?;
        thread
            .call(
                "_message_update_content",
                &[rec_ids_value(&message)?],
                &vals! {"body": body, "strict": false},
            )
            .await?; // marks the message edited
        // sudo: ir.attachment: access is validated with _has_attachments_ownership
        message_attachments
            .sudo(true)
            .call("_delete_and_notify", &[rec_ids_value(&message)?], &Object::new())
            .await?;
        orphans = orphans.difference(&message_attachments)?;
    }
    // sudo: ir.attachment: access is validated with _has_attachments_ownership
    orphans.sudo(true).call("_delete_and_notify", &[], &Object::new()).await?;
    // `{"kept_attachment_ids": posted.ids if keep_on_messages else []}`
    let kept = if keep_on_messages {
        Value::from_vec(posted.ids().iter().map(Id::to_value))
    } else {
        v!([])
    };
    let res = v!({"kept_attachment_ids": kept});
    Ok(req.make_json_response(&res, Default::default(), None, 200).await?)
}

/// The `@request.env.cr.postrollback.add def notify_delete()` hook of
/// `mail_attachment_delete` (attachment.py:161-175): notify the deletion of
/// the removed attachments from a new cursor, as NotFound rolls the request
/// back. `psycopg2.Error` is swallowed with a warning, like the Python
/// `except`.
fn notify_attachment_deletions(env: &Environment, target: &Records, removed_ids: &[i64]) {
    let uid = env.uid();
    let context = env.context().clone();
    let su = env.su();
    let registry = env.registry().clone();
    let target = target.clone();
    let removed_ids = removed_ids.to_vec();
    env.cr().postrollback.add(move || {
        let target = target.clone();
        let removed_ids = removed_ids.clone();
        let registry = registry.clone();
        Box::pin(async move {
            let notified = async {
                // `with target.env.registry.cursor() as cr:`
                let cr = registry.cursor(false).await?;
                let env = Environment::new(cr, uid, context, su, registry)?;
                let target = target.with_env(env);
                for attachment_id in &removed_ids {
                    target
                        .call(
                            "_bus_send",
                            &[v!("ir.attachment/delete"), v!({"id": *attachment_id})],
                            &Object::new(),
                        )
                        .await?;
                }
                Ok(())
            }
            .await;
            // `except psycopg2.Error: logger.warning(...)`
            match notified {
                Err(OdooError::Sql(_)) => {
                    log::warn!(target: _LOGGER_NAME, "Could not notify the deletion of attachments {:?}", removed_ids);
                    Ok(())
                }
                other => other,
            }
        })
    });
}

/// `mail_attachment_get_zip(self, file_ids, zip_name, **kw)` (attachment.py:196):
/// route to get the zip file of the attachments.
///
/// :param file_ids: ids of the files to zip.
/// :param zip_name: name of the zip file.
async fn mail_attachment_get_zip(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let file_ids = args.kwargs.str("file_ids")?;
    let zip_name = args.kwargs.str("zip_name")?;
    let ids_list: Vec<i64> = file_ids
        .split(',')
        .map(|part| py_int(&Value::from(part)))
        .collect::<OdooResult<Vec<_>>>()?;
    let attachments = env.model("ir.attachment").browse(ids_list);
    attachments.check_access("read").await?;
    _make_zip(req, zip_name, &attachments)
}

/// `mail_attachment_pdf_first_page(self, attachment_id, access_token=None)`
/// (attachment.py:214): returns the first page of a pdf
/// (`@http.route(..., auth="public", methods=["GET"], readonly=True,
/// type="http") @add_guest_to_context`).
async fn mail_attachment_pdf_first_page(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let attachment_id = args.path.int("attachment_id")?;
    let access_token =
        args.kwargs.opt_str("access_token")?.map(Value::from).unwrap_or(Value::Null);
    let attachment = env.model("ir.attachment").browse(attachment_id).exists().await?;
    let has_access = !attachment.is_empty() && attachment.has_access("read").await?;
    let owned = !has_access
        && ret_value(
            attachment
                .call("_has_attachments_ownership", &[v!([access_token])], &Object::new())
                .await?,
            "ir.attachment._has_attachments_ownership",
        )?
        .is_truthy();
    if attachment.is_empty() || (!has_access && !owned) {
        return Err(req.not_found(None));
    }
    // sudo: ir.attachment: access check is done above, sudo necessary for guests
    _get_pdf_first_page_response(req, &attachment.sudo(true)).await
}

/// The bytes of an `ir.attachment` record as an [`odoo_tools::pdf::
/// PdfAttachment`] (the trait the recordset will implement once the
/// ir.attachment port exposes it): the fields are read dynamically.
struct AttachmentPdf {
    raw: Vec<u8>,
    mimetype: String,
    name: String,
}

impl AttachmentPdf {
    async fn of(attachment: &Records) -> OdooResult<AttachmentPdf> {
        let raw = attachment.get("raw").await?;
        let raw = raw.as_binary().map(<[u8]>::to_vec).unwrap_or_default();
        let mimetype = attachment.get("mimetype").await?;
        let mimetype = mimetype.as_str().unwrap_or_default().to_string();
        let name = attachment.get("name").await?;
        let name = name.to_string();
        Ok(AttachmentPdf { raw, mimetype, name })
    }
}

impl PdfAttachment for AttachmentPdf {
    fn raw(&self) -> Option<&[u8]> {
        Some(self.raw.as_slice())
    }

    fn mimetype(&self) -> &str {
        &self.mimetype
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// The werkzeug `UnsupportedMediaType` of `_get_pdf_first_page_response`:
/// the port's error taxonomy has no 415 variant (`facade::abort(415)` is a
/// `todo!` of the http port), so the status is carried in the message (see
/// the status file, Deviations).
fn unsupported_media_type() -> OdooError {
    OdooError::internal(
        "415 Unsupported Media Type: The server does not support the media type transmitted in the request.",
    )
}

/// `AttachmentController._get_pdf_first_page_response(attachment)`
/// (attachment.py:254).
async fn _get_pdf_first_page_response(_req: &Request, attachment: &Records) -> OdooResult<Response> {
    let adapter = AttachmentPdf::of(attachment).await?;
    // `try: page_stream = extract_page(attachment, 0) except (PdfReadError,
    //  DependencyError, UnicodeDecodeError): raise UnsupportedMediaType()`
    let page_stream = match extract_page(&adapter, 0) {
        Err(_) => return Err(unsupported_media_type()),
        Ok(None) => return Err(unsupported_media_type()),
        Ok(Some(content)) => content,
    };
    let content = page_stream;
    let content_length = content.len();
    let mut response = Response::new(ResponseBody::Bytes(content.into()));
    let headers = response.headers_mut();
    // `HeaderValue` is private in the http shim; the values go through
    // `TryFrom<String>` with the insert parameter typing them (see the
    // status file).
    let header = |value: String| {
        value
            .try_into()
            .map_err(|e| OdooError::internal(format!("invalid header value: {e}")))
    };
    headers.insert("Content-Type", header("attachment/pdf".to_string())?);
    headers.insert("X-Content-Type-Options", header("nosniff".to_string())?);
    headers.insert("Content-Length", header(content_length.to_string())?);
    let name = attachment.get("name").await?;
    if name.is_truthy() {
        let disposition = content_disposition(name.as_str().unwrap_or_default(), "attachment")?;
        headers.insert("Content-Disposition", header(disposition)?);
    }
    Ok(response)
}

/// `mail_attachement_update_thumbnail(self, attachment_id, thumbnail=None,
/// access_token=None)` (attachment.py:231): updates the thumbnail of an
/// attachment (the misspelling is the Python method name).
async fn mail_attachement_update_thumbnail(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let attachment_id = args.kwargs.req("attachment_id")?;
    let thumbnail = args.kwargs.get("thumbnail").cloned().unwrap_or(Value::Null);
    let access_token = args.kwargs.get("access_token").cloned().unwrap_or(Value::Null);
    let attachment = env
        .model("ir.attachment")
        .browse(py_int(&attachment_id)?)
        .exists()
        .await?;
    let has_access = !attachment.is_empty() && attachment.has_access("write").await?;
    let owned = !has_access
        && ret_value(
            attachment
                .call("_has_attachments_ownership", &[v!([access_token])], &Object::new())
                .await?,
            "ir.attachment._has_attachments_ownership",
        )?
        .is_truthy();
    if attachment.is_empty() || (!has_access && !owned) {
        return Err(req.not_found(None));
    }
    // sudo: ir.attachment: access check is done above, sudo necessary for guests
    let attachment_sudo = attachment.sudo(true);
    let mimetype = attachment_sudo.get("mimetype").await?;
    let mimetype = mimetype.as_str().unwrap_or_default();
    if mimetype != "application/pdf" && !mimetype.starts_with("video/") {
        return Err(OdooError::user("Only PDF and videos files can have thumbnail."));
    }
    let thumbnail = decode_thumbnail(&thumbnail);
    let thumbnail = match thumbnail {
        Some(thumbnail) => thumbnail,
        None => {
            // `with file_open("web/static/img/mimetypes/unknown.svg", "rb") as f:`
            let mut file =
                odoo_tools::misc::file_open("web/static/img/mimetypes/unknown.svg", "rb", &[], &[])?;
            use std::io::Read;
            let mut thumbnail = Vec::new();
            file.read_to_end(&mut thumbnail).map_err(|e| {
                OdooError::internal(format!("cannot read web/static/img/mimetypes/unknown.svg: {e}"))
            })?;
            thumbnail
        }
    };
    attachment_sudo.set("thumbnail", Value::binary(thumbnail)).await?;
    let store = Store::new(Some(&attachment_sudo), None, None, None).await?;
    store
        .add(
            Some(&attachment_sudo),
            Fields::List(vec![FieldItem::Name("has_thumbnail".to_string())]),
            false,
            None,
            false,
        )
        .await?;
    // Python: the method returns None
    Ok(req.make_json_response(&null, Default::default(), None, 200).await?)
}

/// `thumbnail = BinaryBytes(base64.b64decode(thumbnail, validate=True))` in
/// `except binascii.Error: thumbnail = None`: the strict base64 decode, the
/// invalid input giving `None`.
fn decode_thumbnail(thumbnail: &Value) -> Option<Vec<u8>> {
    if !thumbnail.is_truthy() {
        return None;
    }
    BASE64_STANDARD.decode(thumbnail.as_str()?).ok()
}

/// `mail_attachment_render_text(self, attachment_id, access_token=None,
/// head=False, unique=False, **kwargs)` (attachment.py:277): render the text
/// content for preview and thumbnail.
///
/// Render the document content / preview for:
/// - Simple text
/// - HTML
/// - XML
/// - JSON
/// - Markdown
///
/// :param int attachment_id: ID of the attachment
/// :param str access_token: The access token to the record
/// :param bool head: Show only the thumbnail (first 4kiB) of text-like
///     documents. Note: HTML files are always streamed in full to prevent
///     breaking their structural markup.
/// :param str unique: Indicates if the response can be cached
async fn mail_attachment_render_text(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let attachment_id = args.path.int("attachment_id")?;
    let access_token = args.kwargs.get("access_token").cloned().unwrap_or(Value::Null);
    let head = args.kwargs.get("head").cloned().unwrap_or(Value::Bool(false));
    let unique = args.kwargs.get("unique").cloned().unwrap_or(Value::Bool(false));
    // `with replace_exceptions(AccessError, MissingError, by=request.not_found()):`
    let found = env
        .model("ir.binary")
        .call(
            "_find_record",
            &[],
            &vals! {
                "res_model": "ir.attachment",
                "res_id": attachment_id,
                "access_token": access_token,
                "field": "raw",
            },
        )
        .await;
    let attachment = match found {
        Ok(ret) => ret_to_recs(ret, &env, "ir.attachment")?,
        // `replace_exceptions(AccessError, MissingError, by=request.not_found())`
        Err(OdooError::AccessError(_)) | Err(OdooError::MissingError(_)) => {
            return Err(req.not_found(None))
        }
        Err(e) => return Err(e),
    };
    // `self._render_text_attachment(attachment, str2bool(head, False), unique)`
    let head = odoo_tools::misc::str2bool(&head, Some(false))?;
    _render_text_attachment(req, &attachment, head, &unique).await
}

/// `AttachmentController._set_render_with_headers(response, unique)`
/// (attachment.py:302): apply the security headers and cache policy shared
/// by every rendered text preview.
fn _set_render_with_headers(mut response: Response, unique: bool) -> OdooResult<Response> {
    // `HeaderValue` is private in the http shim; the values go through
    // `TryFrom<String>` with the insert parameter typing them.
    let header = |value: String| {
        value.try_into().map_err(|e| OdooError::internal(format!("invalid header value: {e}")))
    };
    let headers = response.headers_mut();
    headers.insert(
        "Content-Security-Policy",
        header(
            "default-src 'none'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; \
             font-src 'self'; sandbox;"
                .to_string(),
        )?,
    );
    // Settings below are mirroring settings in stream.get_response()
    headers.insert("X-Content-Type-Options", header("nosniff".to_string())?);
    // `response.cache_control.pop('public', '');
    //  response.cache_control.private = True; if unique: immutable + max_age`
    let cache_control = if unique {
        format!("private, immutable, max-age={STATIC_CACHE_LONG}")
    } else {
        "private".to_string()
    };
    headers.insert("Cache-Control", header(cache_control)?);
    Ok(response)
}

/// `AttachmentController._render_text_attachment(attachment, head=False,
/// unique=False)` (attachment.py:316): shared rendering engine for text
/// attachments.
async fn _render_text_attachment(
    req: &Request,
    attachment: &Records,
    head: bool,
    unique: &Value,
) -> OdooResult<Response> {
    let env = req.env()?;
    let mimetype = attachment.get("mimetype").await?;
    let mimetype = mimetype.as_str().unwrap_or_default().to_string();
    if !SUPPORTED_TEXT_MIMETYPES.contains(&mimetype.as_str()) {
        return Err(OdooError::internal(format!(
            "400 Bad Request: bad document mimetype: expect a recognized text type, got {mimetype}"
        )));
    }
    let checksum = attachment.get("checksum").await?;
    let immutable = unique.is_truthy() && unique.py_eq(&checksum);
    if (mimetype == "application/json" && !head) || mimetype == "text/html" {
        // `with replace_exceptions(ValueError, MissingError, by=request.not_found()):`
        let stream_value = match env
            .model("ir.binary")
            .call("_get_stream_from", &[rec_ids_value(attachment)?], &Object::new())
            .await
        {
            Ok(ret) => ret_value(ret, "ir.binary._get_stream_from")?,
            Err(OdooError::MissingError(_)) => return Err(req.not_found(None)),
            Err(e) => return Err(e),
        };
        let stream = from_token::<Stream>(&stream_value).ok_or_else(|| {
            OdooError::internal("ir.binary._get_stream_from did not return a Stream token")
        })?;
        let mut stream = (*stream).clone();
        stream.public = false;
        return stream
            .get_response(
                req,
                Some(false),
                Some(immutable),
                Some("default-src 'none'; sandbox;"),
            )
            .await;
    }
    // `with attachment.raw.open() as f: content = f.read(4096) if head else f.read()`
    let raw = attachment.get("raw").await?;
    let raw = raw.as_binary().unwrap_or(&[]).to_vec();
    let content =
        if head { raw[..raw.len().min(TEXTUAL_THUMBNAIL_SIZE)].to_vec() } else { raw };
    // `content.decode(errors='replace')`
    let text_content = String::from_utf8_lossy(&content);
    if mimetype == "text/markdown" {
        todo!(
            "TODO(port): attachment.py:332 renders markdown with markdown2 \
             (safe_mode='escape', extras=[...]) — the crate is not in the unit dependency list"
        )
    }
    // `response = request.render("mail.content_text", {"content": text_content})`
    // — the lazy branch of `Request::render`, inlined because the shim's
    // `render` future is not `Send` (see the status file: INTEGRATION).
    let mut qcontext = Object::new();
    qcontext.insert("content".into(), Value::from(text_content.to_string()));
    let mut response = Response::new(ResponseBody::Empty);
    response.set_default(Some("mail.content_text"), Some(qcontext), None);
    _set_render_with_headers(response, immutable)
}

/// The routes of `attachment.py`, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @mail_route("/mail/attachment/upload", methods=["POST"], type="http", auth="public")
    let mut uploaded = make_route(
        &["/mail/attachment/upload"],
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("methods", ["POST"])
            .set_option("auth", "public"),
        // `def mail_attachment_upload(self, ufile, thread_id, thread_model,
        //  is_pending=False, **kwargs)` — everything is kept
        None,
        "<function odoo.addons.mail.controllers.attachment.AttachmentController.mail_attachment_upload>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_attachment_upload(req, args).await })),
    );
    routes.push(mail_route(uploaded.remove(0)));
    // @mail_route("/mail/attachment/delete", methods=["POST"], type="jsonrpc", auth="public")
    let mut deleted = make_route(
        &["/mail/attachment/delete"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("methods", ["POST"])
            .set_option("auth", "public"),
        Some(&["access_token_by_attachment_id", "keep_on_messages"]),
        "<function odoo.addons.mail.controllers.attachment.AttachmentController.mail_attachment_delete>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_attachment_delete(req, args).await })),
    );
    routes.push(mail_route(deleted.remove(0)));
    // @mail_route(['/mail/attachment/zip'], methods=["POST"], type="http", auth="public")
    let mut zipped = make_route(
        &["/mail/attachment/zip"],
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("methods", ["POST"])
            .set_option("auth", "public"),
        // `def mail_attachment_get_zip(self, file_ids, zip_name, **kw)`
        None,
        "<function odoo.addons.mail.controllers.attachment.AttachmentController.mail_attachment_get_zip>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_attachment_get_zip(req, args).await })),
    );
    routes.push(mail_route(zipped.remove(0)));
    // @http.route("/mail/attachment/pdf_first_page/<int:attachment_id>", auth="public",
    //             methods=["GET"], readonly=True, type="http") @add_guest_to_context
    routes.extend(make_route(
        &["/mail/attachment/pdf_first_page/<int:attachment_id>"],
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("methods", ["GET"])
            .set_option("readonly", true),
        Some(&["access_token"]),
        "<function odoo.addons.mail.controllers.attachment.AttachmentController.mail_attachment_pdf_first_page>",
        add_guest_to_context(endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_attachment_pdf_first_page(req, args).await }))),
    ));
    // @mail_route("/mail/attachment/update_thumbnail", auth="public", methods=["POST"], type="jsonrpc")
    let mut thumbnail = make_route(
        &["/mail/attachment/update_thumbnail"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("methods", ["POST"]),
        Some(&["attachment_id", "thumbnail", "access_token"]),
        "<function odoo.addons.mail.controllers.attachment.AttachmentController.mail_attachement_update_thumbnail>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_attachement_update_thumbnail(req, args).await })),
    );
    routes.push(mail_route(thumbnail.remove(0)));
    // @http.route("/mail/attachment/render_text/<int:attachment_id>", type="http",
    //             auth="public", readonly=True)
    routes.extend(make_route(
        &["/mail/attachment/render_text/<int:attachment_id>"],
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("readonly", true),
        // `def mail_attachment_render_text(self, attachment_id, access_token=None,
        //  head=False, unique=False, **kwargs)`
        None,
        "<function odoo.addons.mail.controllers.attachment.AttachmentController.mail_attachment_render_text>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_attachment_render_text(req, args).await })),
    ));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, Readonly, RouteType};

    /// The routes of `attachment.py` against the Python decorators.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        let get = |path: &str| routes.iter().find(|route| route.path == path);

        // @mail_route("/mail/attachment/upload", methods=["POST"], type="http", auth="public")
        let route = get("/mail/attachment/upload").expect("upload route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));
        assert_eq!(route.cors, None);
        assert!(matches!(route.readonly, Readonly::Fixed(false)));

        // @mail_route("/mail/attachment/delete", methods=["POST"], type="jsonrpc", auth="public")
        let route = get("/mail/attachment/delete").expect("delete route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::Public));

        // @mail_route(['/mail/attachment/zip'], methods=["POST"], type="http", auth="public")
        let route = get("/mail/attachment/zip").expect("zip route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));

        // @http.route("/mail/attachment/pdf_first_page/<int:attachment_id>", auth="public",
        //             methods=["GET"], readonly=True, type="http")
        let route = get("/mail/attachment/pdf_first_page/<int:attachment_id>").expect("pdf route");
        assert_eq!(route.methods, &["GET"]);
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));
        assert!(matches!(route.readonly, Readonly::Fixed(true)));

        // @mail_route("/mail/attachment/update_thumbnail", auth="public", methods=["POST"], type="jsonrpc")
        let route = get("/mail/attachment/update_thumbnail").expect("thumbnail route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::Public));

        // @http.route("/mail/attachment/render_text/<int:attachment_id>", type="http",
        //             auth="public", readonly=True)
        let route = get("/mail/attachment/render_text/<int:attachment_id>").expect("render route");
        assert!(route.methods.is_empty());
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));
        assert!(matches!(route.readonly, Readonly::Fixed(true)));

        // the decorator order of the Python file
        let paths: Vec<&str> = routes.iter().map(|route| route.path).collect();
        assert_eq!(
            paths,
            vec![
                "/mail/attachment/upload",
                "/mail/attachment/delete",
                "/mail/attachment/zip",
                "/mail/attachment/pdf_first_page/<int:attachment_id>",
                "/mail/attachment/update_thumbnail",
                "/mail/attachment/render_text/<int:attachment_id>",
            ]
        );
    }

    /// The class constants of `AttachmentController`.
    #[test]
    fn controller_constants() {
        assert_eq!(TEXTUAL_THUMBNAIL_SIZE, 4096);
        assert_eq!(
            SUPPORTED_TEXT_MIMETYPES,
            [
                "application/javascript",
                "application/json",
                "application/xml",
                "text/css",
                "text/csv",
                "text/html",
                "text/markdown",
                "text/plain",
                "text/xml",
            ]
        );
        assert!(SUPPORTED_TEXT_MIMETYPES.contains(&"text/plain"));
        assert!(!SUPPORTED_TEXT_MIMETYPES.contains(&"application/pdf"));
    }

    /// `ids_list = list(map(int, file_ids.split(',')))` of
    /// `mail_attachment_get_zip`: the comma split, the Python `int()` on
    /// each part (spaces are stripped, garbage raises).
    #[test]
    fn zip_file_ids_parsing() {
        let parse = |file_ids: &str| {
            file_ids
                .split(',')
                .map(|part| py_int(&Value::from(part)))
                .collect::<OdooResult<Vec<i64>>>()
        };
        assert_eq!(parse("1,2,3").unwrap(), vec![1, 2, 3]);
        assert_eq!(parse("7").unwrap(), vec![7]);
        // Python `int(" 5 ")` strips the spaces
        assert_eq!(parse(" 5 , 6").unwrap(), vec![5, 6]);
        let err = parse("1,x").unwrap_err();
        assert!(err.to_string().contains("invalid literal for int()"), "{err}");
        // `int("")` of a trailing comma raises, like the Python
        assert!(parse("1,").is_err());
    }

    /// The `base64.b64decode(thumbnail, validate=True)` of
    /// `mail_attachement_update_thumbnail`: strict decode, `binascii.Error`
    /// gives None, falsy input gives None.
    #[test]
    fn thumbnail_base64_decoding() {
        use base64::Engine as _;
        let encoded = BASE64_STANDARD.encode(b"thumbnail-bytes");
        assert_eq!(
            decode_thumbnail(&Value::from(encoded.as_str())).unwrap(),
            b"thumbnail-bytes".to_vec()
        );
        // validate=True: whitespace and broken input reject
        assert!(decode_thumbnail(&Value::from("not base64!")).is_none());
        assert!(decode_thumbnail(&Value::from("abc def")).is_none());
        assert!(decode_thumbnail(&null).is_none());
        assert!(decode_thumbnail(&v!(false)).is_none());
    }

    /// The `immutable` computation of `_render_text_attachment`:
    /// `bool(unique) and unique == attachment.checksum`.
    #[test]
    fn render_text_immutable() {
        let checksum = v!("abc123");
        let immutable = |unique: Value| unique.is_truthy() && unique.py_eq(&checksum);
        assert!(immutable(v!("abc123")));
        assert!(!immutable(v!(false)));
        assert!(!immutable(v!("other")));
    }
}
