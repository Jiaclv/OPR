//! Port of `odoo/addons/mail/controllers: thread.py (306), webclient.py (236),
//! webmanifest.py (19), websocket.py (25), discuss/channel.py (372),
//! discuss/gif.py (122), discuss/messaging_menu.py (186),
//! discuss/public_page.py (155)` (unit mail-ctl-thread).
//!
//! The Python controller classes (`ThreadController` and its subclasses) are
//! one module per Python file under [`thread`]; the classmethods become free
//! functions keeping their Python names, the `@mail_route` routes are built
//! with [`thread::shared::make_mail_route`] (the `route` decorator plus the
//! `add_guest_to_context` wrapper of `mail_route`), and the `@store_handler`
//! methods are functions next to the registration data they carry for the
//! integrator (see the status file: `tools/store_handler` is another unit).
//!
//! This entry file ports `thread.py` (`class ThreadController(StoreController)`).

#[path = "thread/shared.rs"]
pub mod shared;
#[path = "thread/webclient.rs"]
pub mod webclient;
#[path = "thread/webmanifest.rs"]
pub mod webmanifest;
#[path = "thread/websocket.rs"]
pub mod websocket;
#[path = "thread/discuss_channel.rs"]
pub mod discuss_channel;
#[path = "thread/discuss_gif.rs"]
pub mod discuss_gif;
#[path = "thread/discuss_messaging_menu.rs"]
pub mod discuss_messaging_menu;
#[path = "thread/discuss_public_page.rs"]
pub mod discuss_public_page;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use crate::tools::discuss::fields::{FieldFn, Fields};
use crate::tools::discuss::{FieldItem, FieldList, Store, StoreHandle};

use shared::{leaf, make_mail_route, ret_records, ret_value};

// ---------------------------------------------------------------------------
// `class ThreadController(StoreController)` (thread.py:16) — the class extends
// `StoreController` (controllers/store.py, unit mail-ctl-attachment); the port
// keeps its helpers and routes as free functions.
// ---------------------------------------------------------------------------

// access helpers
// ------------------------------------------------------------

/// `_get_message_with_access(cls, message_id, mode="read", **kwargs)`
/// (thread.py:22): simplified getter that filters access params only, making
/// model methods using strong parameters.
pub async fn _get_message_with_access(
    env: &Environment,
    message_id: &Value,
    mode: &str,
    kwargs: &Object,
) -> OdooResult<Records> {
    let message_id = shared::py_int(message_id)?;
    let message_su = env
        .model("mail.message")
        .sudo(true)
        .with_context(vals! {"active_test": false})
        .search_fetch(&v!([leaf("id", "=", message_id)]), None, 0, None, None)
        .await?
        .with_context(vals! {"active_test": true});
    if message_su.is_empty() {
        return Ok(message_su);
    }
    // `request.env[message_su.model or 'mail.thread']._get_allowed_access_params()`
    let model_name = message_su.get("model").await?;
    let thread_model = if model_name.is_truthy() {
        model_name.as_str().unwrap_or("mail.thread").to_string()
    } else {
        "mail.thread".to_string()
    };
    let allowed = allowed_access_params(env, &thread_model).await?;
    let mut call_kwargs = shared::filter_kwargs(kwargs, &allowed);
    call_kwargs.insert("mode".to_string(), Value::from(mode));
    ret_records(
        message_su.call("_get_with_access", &[], &call_kwargs).await?,
        env,
        "mail.message",
    )
}

/// `_get_thread_with_access_for_post(cls, thread_model, thread_id, **kwargs)`
/// (thread.py:43): helper allowing to fetch thread with access when requesting
/// 'create' access on mail.message, aka rights to post on the document.
/// Default behavior is to rely on _mail_post_access but it might be
/// customized. See '_mail_get_operation_for_mail_message_operation'.
pub async fn _get_thread_with_access_for_post(
    env: &Environment,
    thread_model: &str,
    thread_id: &Value,
    kwargs: &Object,
) -> OdooResult<Records> {
    let thread_su = env.model(thread_model).sudo(true).browse(shared::py_int(thread_id)?);
    // `for document_domain, access_mode in ...: if thread_su.filtered_domain(domain): break
    //  else: return request.env[thread_model]`
    let operations = ret_value(
        thread_su
            .call("_mail_get_operation_for_mail_message_operation", &[v!("create")], &Object::new())
            .await?,
        "mail.thread._mail_get_operation_for_mail_message_operation",
    )?;
    let mut access_mode: Option<String> = None;
    if let Some(items) = operations.as_slice() {
        for item in items {
            let Some(pair) = item.as_slice() else {
                return Err(OdooError::internal(
                    "_mail_get_operation_for_mail_message_operation did not return (domain, mode) pairs",
                ));
            };
            let document_domain = pair.first().cloned().unwrap_or(Value::Null);
            let mode = pair.get(1).cloned().unwrap_or(Value::Null);
            if thread_su.filtered_domain(&Domain::new(&document_domain)?).await?.is_empty() {
                continue;
            }
            access_mode = Some(mode.to_string());
            break;
        }
    }
    let Some(access_mode) = access_mode else {
        // match `_get_thread_with_access` void result
        return Ok(env.model(thread_model));
    };
    _get_thread_with_access(env, thread_model, thread_id, &access_mode, kwargs).await
}

/// `_get_thread_with_access(cls, thread_model, thread_id, mode="read",
/// **kwargs)` (thread.py:57): simplified getter that filters access params
/// only, making model methods using strong parameters.
pub async fn _get_thread_with_access(
    env: &Environment,
    thread_model: &str,
    thread_id: &Value,
    mode: &str,
    kwargs: &Object,
) -> OdooResult<Records> {
    let thread_id = shared::py_int(thread_id)?;
    let model = env.model(thread_model);
    let allowed = allowed_access_params(env, thread_model).await?;
    let mut call_kwargs = shared::filter_kwargs(kwargs, &allowed);
    call_kwargs.insert("mode".to_string(), Value::from(mode));
    ret_records(
        model
            .call("_get_thread_with_access", &[Value::Int(thread_id)], &call_kwargs)
            .await?,
        env,
        thread_model,
    )
}

/// `request.env[thread_model]._get_allowed_access_params()` — the names of
/// the access params the model accepts, as the `Value` list of its dynamic
/// call.
async fn allowed_access_params(env: &Environment, thread_model: &str) -> OdooResult<Value> {
    ret_value(
        env.model(thread_model)
            .call("_get_allowed_access_params", &[], &Object::new())
            .await?,
        &format!("{thread_model}._get_allowed_access_params"),
    )
}

// main routes
// ------------------------------------------------------------

/// `mail_thread_recipients(self, thread_model, thread_id, message_id=None)`
/// (thread.py:71): fetch discussion-based suggested recipients, creating
/// partners on the fly.
fn mail_thread_recipients_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let thread_model = args.kwargs.str("thread_model")?.to_string();
        let thread_id = args.kwargs.req("thread_id")?.clone();
        let message_id = args.kwargs.opt("message_id")?.filter(Value::is_truthy);
        let thread = _get_thread_with_access(&env, &thread_model, &thread_id, "read", &Object::new()).await?;
        let suggested = if let Some(message_id) = &message_id {
            let message = _get_message_with_access(&env, message_id, "read", &Object::new()).await?;
            let mut kwargs = Object::new();
            kwargs.insert("reply_message".into(), shared::rec_ids_value(&message)?);
            kwargs.insert("no_create".into(), Value::Bool(false));
            ret_value(
                thread.call("_message_get_suggested_recipients", &[], &kwargs).await?,
                "_message_get_suggested_recipients",
            )?
        } else {
            let mut kwargs = Object::new();
            kwargs.insert("reply_discussion".into(), Value::Bool(true));
            kwargs.insert("no_create".into(), Value::Bool(false));
            ret_value(
                thread.call("_message_get_suggested_recipients", &[], &kwargs).await?,
                "_message_get_suggested_recipients",
            )?
        };
        // `[{'email': ..., 'id': info['partner_id'], ...} for info in suggested
        //   if info['partner_id']]`
        let mut recipients: Vec<Value> = Vec::new();
        if let Some(items) = suggested.as_slice() {
            for info in items {
                let partner_id = info.get("partner_id").cloned().unwrap_or(Value::Bool(false));
                if !partner_id.is_truthy() {
                    continue;
                }
                let mut recipient = Object::new();
                recipient.insert("email".into(), info.get("email").cloned().unwrap_or(Value::Null));
                recipient.insert("id".into(), partner_id);
                recipient.insert("name".into(), info.get("name").cloned().unwrap_or(Value::Null));
                recipient.insert(
                    "recipient_type".into(),
                    info.get("recipient_type").cloned().unwrap_or(Value::Null),
                );
                recipients.push(Value::Object(recipient));
            }
        }
        Ok(req.make_json_response(&Value::from_vec(recipients), Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/thread/recipients", methods=["POST"],
/// type="jsonrpc", auth="user")` route of `mail_thread_recipients`.
fn mail_thread_recipients() -> Vec<Route> {
    make_mail_route(
        &["/mail/thread/recipients"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["thread_model", "thread_id", "message_id"]),
        "<function odoo.addons.mail.controllers.thread.ThreadController.mail_thread_recipients>",
        shared::endpoint_of(mail_thread_recipients_endpoint),
    )
}

/// `mail_thread_recipients_get_suggested_recipients(self, thread_model,
/// thread_id, partner_ids=None, main_email=False)` (thread.py:94): this
/// method returns the suggested recipients with updates coming from the
/// frontend.
///
/// :param thread_model: Model on which we are currently working on.
/// :param thread_id: ID of the document we need to compute
/// :param partner_ids: IDs of new customers that were edited on the frontend,
///     usually only the customer but could be more.
/// :param main_email: New email edited on the frontend linked to the
///     ``_mail_get_primary_email_field``
fn mail_thread_recipients_get_suggested_recipients_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let thread_model = args.kwargs.str("thread_model")?.to_string();
        let thread_id = args.kwargs.req("thread_id")?.clone();
        let partner_ids_arg = args.kwargs.opt("partner_ids")?.unwrap_or(Value::Null);
        let main_email = args.kwargs.get("main_email").map(|value| value.clone()).unwrap_or(Value::Bool(false));
        let thread = _get_thread_with_access(&env, &thread_model, &thread_id, "read", &Object::new()).await?;
        // `partner_ids = request.env['res.partner'].search([('id', 'in', partner_ids)])`
        let partner_ids = env
            .model("res.partner")
            .search(&v!([leaf("id", "in", partner_ids_arg.clone())]), 0, None, None)
            .await?;
        let mut kwargs = Object::new();
        kwargs.insert("reply_discussion".into(), Value::Bool(true));
        kwargs.insert("additional_partners".into(), shared::rec_ids_value(&partner_ids)?);
        kwargs.insert("primary_email".into(), main_email);
        let recipients = ret_value(
            thread.call("_message_get_suggested_recipients", &[], &kwargs).await?,
            "_message_get_suggested_recipients",
        )?;
        // `if partner_ids: old_customer_ids = set(thread._mail_get_partners()[thread.id].ids)
        //  - set(partner_ids.ids)`
        let mut recipients: Vec<Value> = recipients.as_slice().unwrap_or_default().to_vec();
        if !partner_ids.is_empty() {
            let partners_by_thread = ret_value(
                thread.call("_mail_get_partners", &[], &Object::new()).await?,
                "mail.thread._mail_get_partners",
            )?;
            let thread_id = thread.id()?;
            let thread_partners = match partners_by_thread.get(&shared::record_dict_key(&thread_id)) {
                Some(ids) => env.model("res.partner").browse(shared::ids_of(ids)),
                None => env.model("res.partner"),
            };
            let old_customer_ids: Vec<Value> = thread_partners
                .ids()
                .iter()
                .filter(|id| !partner_ids.ids().contains(id))
                .map(Id::to_value)
                .collect();
            // `recipients = list(filter(lambda rec: rec.get('partner_id') not in
            //  old_customer_ids, recipients))`
            recipients.retain(|rec| {
                let partner_id = rec.get("partner_id").cloned().unwrap_or(Value::Bool(false));
                !old_customer_ids.iter().any(|old| old.py_eq(&partner_id))
            });
        }
        // `[{key: recipient[key] for key in recipient if key in
        //  ['name', 'email', 'partner_id']} for recipient in recipients]`
        let filtered: Vec<Value> = recipients
            .into_iter()
            .map(|recipient| {
                let mut kept = Object::new();
                if let Some(object) = recipient.as_object() {
                    for key in ["name", "email", "partner_id"] {
                        if let Some(value) = object.get(key) {
                            kept.insert(key.to_string(), value.clone());
                        }
                    }
                }
                Value::Object(kept)
            })
            .collect();
        Ok(req.make_json_response(&Value::from_vec(filtered), Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/thread/recipients/get_suggested_recipients",
/// methods=["POST"], type="jsonrpc", auth="user")` route.
fn mail_thread_recipients_get_suggested_recipients() -> Vec<Route> {
    make_mail_route(
        &["/mail/thread/recipients/get_suggested_recipients"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["thread_model", "thread_id", "partner_ids", "main_email"]),
        "<function odoo.addons.mail.controllers.thread.\
         ThreadController.mail_thread_recipients_get_suggested_recipients>",
        shared::endpoint_of(mail_thread_recipients_get_suggested_recipients_endpoint),
    )
}

/// `mail_thread_partner_from_email(self, thread_model, thread_id, emails)`
/// (thread.py:110).
fn mail_thread_partner_from_email_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let thread_model = args.kwargs.str("thread_model")?.to_string();
        let thread_id = args.kwargs.req("thread_id")?.clone();
        let emails = args.kwargs.req("emails")?.clone();
        let thread = _get_thread_with_access(&env, &thread_model, &thread_id, "read", &Object::new()).await?;
        if thread.is_empty() {
            // `raise NotFound()`
            return Err(req.not_found(None));
        }
        let no_create = ret_value(
            env.user().call("has_group", &[v!("base.group_partner_manager")], &Object::new()).await?,
            "res.users.has_group",
        )?
        .is_truthy();
        let mut kwargs = Object::new();
        kwargs.insert("no_create".into(), Value::Bool(!no_create));
        let partners = ret_records(
            thread
                .call("_partner_find_from_emails_single", &[emails], &kwargs)
                .await?,
            &env,
            "res.partner",
        )?;
        // `[{"id": partner.id, "name": partner.name, "email": partner.email} ...]`
        let mut result: Vec<Value> = Vec::new();
        for partner in partners.iter() {
            let mut data = Object::new();
            data.insert("id".into(), partner.id()?.to_value());
            data.insert("name".into(), partner.get("name").await?);
            data.insert("email".into(), partner.get("email").await?);
            result.push(Value::Object(data));
        }
        Ok(req.make_json_response(&Value::from_vec(result), Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/partner/from_email", methods=["POST"],
/// type="jsonrpc", auth="user")` route.
fn mail_thread_partner_from_email() -> Vec<Route> {
    make_mail_route(
        &["/mail/partner/from_email"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["thread_model", "thread_id", "emails"]),
        "<function odoo.addons.mail.controllers.thread.ThreadController.mail_thread_partner_from_email>",
        shared::endpoint_of(mail_thread_partner_from_email_endpoint),
    )
}

/// `read_subscription_data(self, follower_id)` (thread.py:123): get
/// subscription data for a follower.
///
/// Computes:
///
/// - message_subtype_data: data about document subtypes: which are
///     available, which are followed if any
fn read_subscription_data_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let follower_id = args.kwargs.int("follower_id")?;
        // limited to internal, who can read all followers
        let follower = env.model("mail.followers").browse(follower_id);
        follower.check_access("read").await?;
        let res_model = follower.get("res_model").await?.to_string();
        let res_id = follower.get("res_id").await?.to_i64().unwrap_or(0);
        let record = env.model(&res_model).browse(res_id);
        record.check_access("read").await?;
        // find current model subtypes, add them to a dictionary
        let subtypes = ret_records(
            record.call("_mail_get_message_subtypes", &[], &Object::new()).await?,
            &env,
            "mail.message.subtype",
        )?;
        let subtypes = if follower.recs("partner_id").await?.get("partner_share").await?.is_truthy() {
            // `subtypes.filtered(lambda subtype: not subtype.internal)`
            subtypes
                .filtered(|subtype| {
                    Box::pin(async move { Ok(!subtype.get("internal").await?.is_truthy()) })
                })
                .await?
        } else {
            subtypes
        };
        let store = Store::new(None, None, None, None).await?;
        store
            .add(
                Some(&subtypes),
                Fields::List(vec![
                    FieldItem::Name("name".to_string()),
                    FieldItem::Name("parent_id".to_string()),
                ]),
                false,
                None,
                false,
            )
            .await?;
        store
            .add(
                Some(&follower),
                Fields::List(vec![FieldItem::Name("subtype_ids".to_string())]),
                false,
                None,
                false,
            )
            .await?;
        // `request.env["mail.message.subtype"].search_fetch(
        //     [("parent_id.res_model", "=", record._name)], field_names=["relation_field"], limit=1)`
        let relation_subtype_id = env
            .model("mail.message.subtype")
            .search_fetch(
                &v!([leaf("parent_id.res_model", "=", record.model_name())]),
                Some(&["relation_field"]),
                0,
                Some(1),
                None,
            )
            .await?;
        // `parent_record = record[relation_subtype_id.relation_field] if relation_subtype_id else None`
        let parent_record = if relation_subtype_id.is_empty() {
            None
        } else {
            let relation_field = relation_subtype_id.get("relation_field").await?.to_string();
            let field = record.class().get_field(&relation_field)?;
            let comodel = field
                .comodel()
                .ok_or_else(|| OdooError::internal(format!("{} has no comodel", field.name)))?;
            let ids = shared::ids_of(&record.get(&relation_field).await?);
            Some(env.model(comodel).browse(ids))
        };
        store
            .add(parent_record.as_ref(), Fields::Method("_store_model_name_fields".to_string()), true, None, false)
            .await?;
        store
            .add(Some(&record), Fields::Method("_store_model_name_fields".to_string()), true, None, false)
            .await?;
        // `subtypes.sorted(key=lambda s: (s.parent_id.res_model or "", s.res_model or "",
        //  s.internal, s.sequence)).ids`
        let sorted = subtypes
            .sorted_by(
                |s| {
                    Box::pin(async move {
                        let parent_res_model = s.recs("parent_id").await?.get("res_model").await?;
                        let res_model = s.get("res_model").await?;
                        let internal = s.get("internal").await?;
                        let sequence = s.get("sequence").await?;
                        Ok(Value::Tuple(vec![
                            if parent_res_model.is_truthy() { parent_res_model } else { v!("") },
                            if res_model.is_truthy() { res_model } else { v!("") },
                            internal,
                            sequence,
                        ]))
                    })
                },
                false,
            )
            .await?;
        Ok(req
            .make_json_response(
                &v!({
                    "store_data": shared::store_as_dict(&store)?,
                    "subtype_ids": Value::from_vec(sorted.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
                    "parent_id": parent_record
                        .as_ref()
                        .and_then(|record| record.ids().first())
                        .map(Id::to_value)
                        .unwrap_or(Value::Null),
                    "parent_model": parent_record
                        .as_ref()
                        .map(|record| Value::from(record.model_name()))
                        .unwrap_or(Value::Null),
                }),
                Default::default(),
                None,
                200,
            )
            .await?)
    })
}

/// The `@mail_route("/mail/read_subscription_data", methods=["POST"],
/// type="jsonrpc", auth="user")` route.
fn read_subscription_data() -> Vec<Route> {
    make_mail_route(
        &["/mail/read_subscription_data"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["follower_id"]),
        "<function odoo.addons.mail.controllers.thread.ThreadController.read_subscription_data>",
        shared::endpoint_of(read_subscription_data_endpoint),
    )
}

/// `_prepare_message_data(self, post_data, *, thread, from_create=True,
/// **kwargs)` (thread.py:159): filter the posted values down to the message
/// parameters the thread accepts and resolve the recipients. The Python
/// `**kwargs` only widens the signature, the body never reads it.
pub async fn _prepare_message_data(
    env: &Environment,
    post_data: &Object,
    thread: &Records,
    from_create: bool,
    _kwargs: &Object,
) -> OdooResult<Object> {
    let allowed = ret_value(
        thread.call("_get_allowed_message_params", &[], &Object::new()).await?,
        "mail.thread._get_allowed_message_params",
    )?;
    let mut res = shared::filter_kwargs(post_data, &allowed);
    if from_create {
        let thread_su = thread.sudo(true);
        // `for domain, mode in thread_su._mail_get_operation_for_mail_message_operation("create"): ...`
        let operations = ret_value(
            thread_su
                .call("_mail_get_operation_for_mail_message_operation", &[v!("create")], &Object::new())
                .await?,
            "mail.thread._mail_get_operation_for_mail_message_operation",
        )?;
        let mut access_mode: Option<String> = None;
        if let Some(items) = operations.as_slice() {
            for item in items {
                let Some(pair) = item.as_slice() else {
                    return Err(OdooError::internal(
                        "_mail_get_operation_for_mail_message_operation did not return (domain, mode) pairs",
                    ));
                };
                let document_domain = pair.first().cloned().unwrap_or(Value::Null);
                let mode = pair.get(1).cloned().unwrap_or(Value::Null);
                if thread_su.filtered_domain(&Domain::new(&document_domain)?).await?.is_empty() {
                    continue;
                }
                access_mode = Some(mode.to_string());
                break;
            }
        }
        let is_internal = ret_value(
            env.user().call("_is_internal", &[], &Object::new()).await?,
            "res.users._is_internal",
        )?
        .is_truthy();
        let has_access = !access_mode.is_none()
            && thread
                .sudo(false)
                .with_context(vals! {"allowed_company_ids": v!([])})
                .has_access(access_mode.as_deref().unwrap_or_default())
                .await?;
        if !is_internal || access_mode.is_none() || !has_access {
            res.insert("message_type".to_string(), v!("comment"));
            res.insert("subtype_xmlid".to_string(), v!("mail.mt_comment"));
        } else {
            // `res.setdefault("message_type", "comment")`
            res.entry("message_type".to_string()).or_insert_with(|| v!("comment"));
        }
    }
    if let Some(attachment_ids) = post_data.get("attachment_ids") {
        // `attachments = request.env["ir.attachment"].browse(map(int, attachment_ids))`
        let attachments = env
            .model("ir.attachment")
            .browse(shared::ids_of(attachment_ids));
        let has_ownership = ret_value(
            attachments
                .call(
                    "_has_attachments_ownership",
                    &[post_data.get("attachment_tokens").cloned().unwrap_or(Value::Null)],
                    &Object::new(),
                )
                .await?,
            "ir.attachment._has_attachments_ownership",
        )?;
        if !has_ownership.is_truthy() {
            // `raise UserError(...)` — `self.env._(...)` is the English text
            return Err(OdooError::user(
                "One or more attachments do not exist, or you do not have the rights to access them.",
            ));
        }
        // res["attachment_ids"] = attachments.ids
        res.insert(
            "attachment_ids".to_string(),
            Value::from_vec(attachments.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
        );
    }
    if let Some(body) = post_data.get("body") {
        // User input is HTML string, so it needs to be in a Markup. It will
        // be sanitized by the field itself when writing on it. (The port has
        // no Markup: the body crosses as its plain string, the mail_thread_3
        // convention.)
        res.insert("body".to_string(), body.clone());
    }
    // `partners = request.env["res.partner"].browse(map(int, post_data.get("partner_ids") or []))`
    let partners = env
        .model("res.partner")
        .browse(shared::ids_of(post_data.get("partner_ids").unwrap_or(&Value::Bool(false))));
    let partners_cc = env
        .model("res.partner")
        .browse(shared::ids_of(post_data.get("partner_cc_ids").unwrap_or(&Value::Bool(false))));
    let partner_emails = post_data.get("partner_emails").cloned();
    let partner_cc_emails = post_data.get("partner_cc_emails").cloned();
    let role_ids = post_data.get("role_ids").cloned();
    let has_role_ids = role_ids.as_ref().is_some_and(Value::is_truthy);
    if !partners.is_empty()
        || partner_emails.as_ref().is_some_and(Value::is_truthy)
        || !partners_cc.is_empty()
        || partner_cc_emails.as_ref().is_some_and(Value::is_truthy)
        || role_ids.is_some()
    {
        let mut partners = partners;
        let mut partners_cc = partners_cc;
        // sudo - res.users: getting partners linked to the role is allowed.
        if has_role_ids {
            let users = env
                .model("res.users")
                .sudo(true)
                .search_fetch(
                    &v!([leaf("role_ids", "in", role_ids.clone().expect("checked above"))]),
                    Some(&["partner_id"]),
                    0,
                    None,
                    None,
                )
                .await?;
            let role_partners = users.recs("partner_id").await?;
            partners = partners.union_one(&role_partners)?;
        }
        let no_create = !ret_value(
            env.user().call("has_group", &[v!("base.group_partner_manager")], &Object::new()).await?,
            "res.users.has_group",
        )?
        .is_truthy();
        let mut find_kwargs = Object::new();
        find_kwargs.insert("no_create".into(), Value::Bool(no_create));
        if partner_emails.as_ref().is_some_and(Value::is_truthy) {
            let found = ret_records(
                thread
                    .call(
                        "_partner_find_from_emails_single",
                        &[partner_emails.expect("checked above")],
                        &find_kwargs,
                    )
                    .await?,
                env,
                "res.partner",
            )?;
            partners = partners.union_one(&found)?;
        }
        if partner_cc_emails.as_ref().is_some_and(Value::is_truthy) {
            let found = ret_records(
                thread
                    .call(
                        "_partner_find_from_emails_single",
                        &[partner_cc_emails.expect("checked above")],
                        &find_kwargs,
                    )
                    .await?,
                env,
                "res.partner",
            )?;
            partners_cc = partners_cc.union_one(&found)?;
        }
        // `verify_limited_field_access_token` — the secret of the su
        // environment (`record.env(su=True)`)
        let su_env = env.derived(None, None, Some(true))?;
        let secret = shared::config_param_str(&su_env, "database.secret").await?;
        let mention_tokens = post_data
            .get("partner_ids_mention_token")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let user_is_share = env.user().get("share").await?.is_truthy();
        for (source, target) in [(&partners, "partner_ids"), (&partners_cc, "partner_cc_ids")] {
            let filtered = source
                .filtered(|p| {
                    let mention_tokens = mention_tokens.clone();
                    let secret = secret.clone();
                    Box::pin(async move {
                        // `(not self.env.user.share and p.has_access("read")) or (verify_...(
                        //     p, "id", tokens.get(str(p.id), ""), scope="mail.message_mention"))`
                        if !user_is_share && p.has_access("read").await? {
                            return Ok(true);
                        }
                        let token = mention_tokens
                            .get(&p.id()?.to_value().to_string())
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let verified = odoo_tools::misc::verify_limited_field_access_token(
                            p.model_name(),
                            p.id()?.as_i64().unwrap_or_default(),
                            "id",
                            token,
                            "mail.message_mention",
                            secret.as_bytes(),
                        )?;
                        Ok(verified)
                    })
                })
                .await?;
            res.insert(
                target.to_string(),
                Value::from_vec(filtered.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
            );
        }
    }
    Ok(res)
}

/// `mail_message_post(self, thread_model, thread_id, post_data, context=None,
/// **kwargs)` (thread.py:234).
fn mail_message_post_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let thread_model = args.kwargs.str("thread_model")?.to_string();
        let thread_id = args.kwargs.req("thread_id")?.clone();
        let post_data = args.kwargs.object("post_data")?.clone();
        let context = args.kwargs.opt("context")?.filter(Value::is_truthy).and_then(|value| value.as_object().cloned());
        // the rest of the params is the Python `**kwargs`
        let kwargs = shared::without_keys(&args.kwargs, &["thread_model", "thread_id", "post_data", "context"]);
        let store = Store::new(None, None, None, None).await?;
        // `request.update_context(message_post_store=store)` — the store
        // crosses the context as its token
        req.update_context(vals! {"message_post_store": Store::to_value(&store)})?;
        if let Some(context) = context {
            req.update_context(context)?;
        }
        // `canned_response_ids = tuple(cid for cid in kwargs.get('canned_response_ids', [])
        //  if isinstance(cid, int))`
        let canned_response_ids: Vec<Value> = kwargs
            .get("canned_response_ids")
            .and_then(Value::as_slice)
            .unwrap_or_default()
            .iter()
            // `isinstance(cid, int)` — a bool is an int in Python
            .filter(|cid| matches!(cid, Value::Int(_) | Value::Bool(_)))
            .cloned()
            .collect();
        if !canned_response_ids.is_empty() {
            // Avoid serialization errors since last used update is not
            // essential and should not block message post.
            let mut params = Object::new();
            params.insert("last_used".into(), Value::Datetime(chrono::Local::now().naive_local()));
            params.insert("ids".into(), Value::Tuple(canned_response_ids));
            env.cr()
                .execute_named(
                    "UPDATE mail_canned_response SET last_used=%(last_used)s\n\
                     WHERE id IN (\n\
                         SELECT id from mail_canned_response WHERE id IN %(ids)s\n\
                         FOR NO KEY UPDATE SKIP LOCKED\n\
                     )\n\
                     ",
                    &params,
                )
                .await?;
        }
        let thread =
            _get_thread_with_access_for_post(&env, &thread_model, &thread_id, &kwargs).await?;
        if thread.is_empty() {
            // `raise NotFound()`
            return Err(req.not_found(None));
        }
        let (user, guest) = shared::current_persona(&env).await?;
        if thread_model == "discuss.channel" {
            if user.is_empty() && guest.is_empty() {
                return Err(req.not_found(None));
            }
            if thread.get("channel_type").await?.as_str() != Some("chat") {
                thread.call("_find_or_create_member_for_self", &[], &Object::new()).await?;
            }
        }
        let thread = if _get_thread_with_access(&env, &thread_model, &thread_id, "write", &Object::new())
            .await?
            .is_empty()
        {
            thread.with_context(vals! {
                "mail_post_autofollow_author_skip": true,
                "mail_post_autofollow": false,
            })
        } else {
            thread
        };
        // sudo: mail.thread - users can post on accessible threads
        let prepared = _prepare_message_data(&env, &post_data, &thread, true, &kwargs).await?;
        let message = ret_records(
            thread.sudo(true).call("message_post", &[], &prepared).await?,
            &env,
            &thread_model,
        )?;
        store
            .add(
                Some(&message),
                Fields::Method("_store_message_fields".to_string()),
                false,
                Some(vals! {"chatter_fields": true}),
                false,
            )
            .await?;
        Ok(req
            .make_json_response(
                &v!({
                    "store_data": shared::store_as_dict(&store)?,
                    "message_id": message.id()?.to_value(),
                }),
                Default::default(),
                None,
                200,
            )
            .await?)
    })
}

/// The `@mail_route("/mail/message/post", methods=["POST"], type="jsonrpc",
/// auth="public")` route.
fn mail_message_post() -> Vec<Route> {
    make_mail_route(
        &["/mail/message/post"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        // `**kwargs`: everything is kept
        None,
        "<function odoo.addons.mail.controllers.thread.ThreadController.mail_message_post>",
        shared::endpoint_of(mail_message_post_endpoint),
    )
}

/// `mail_message_update_content(self, message_id, update_data, **kwargs)`
/// (thread.py:272).
fn mail_message_update_content_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let message_id = args.kwargs.req("message_id")?.clone();
        let update_data = args.kwargs.object("update_data")?.clone();
        let kwargs = shared::without_keys(&args.kwargs, &["message_id", "update_data"]);
        let message = _get_message_with_access(&env, &message_id, "write", &kwargs).await?;
        if message.is_empty() || !_can_edit_message(&env, &message).await? {
            return Err(req.not_found(None));
        }
        // sudo: mail.message - access is checked in _get_with_access and _can_edit_message
        let message = message.sudo(true);
        let model = message.get("model").await?.to_string();
        let res_id = message.get("res_id").await?.to_i64().unwrap_or(0);
        let thread = env.model(&model).browse(res_id);
        let prepared = _prepare_message_data(&env, &update_data, &thread, false, &kwargs).await?;
        thread
            .call("_message_update_content", &[shared::rec_ids_value(&message)?], &prepared)
            .await?;
        // `return Store().add(message, "_store_message_fields")`
        let store = Store::new(None, None, None, None).await?;
        store
            .add(Some(&message), Fields::Method("_store_message_fields".to_string()), false, None, false)
            .await?;
        Ok(req.make_json_response(&shared::store_as_dict(&store)?, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/message/update_content", methods=["POST"],
/// type="jsonrpc", auth="public")` route.
fn mail_message_update_content() -> Vec<Route> {
    make_mail_route(
        &["/mail/message/update_content"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "public"),
        None,
        "<function odoo.addons.mail.controllers.thread.ThreadController.mail_message_update_content>",
        shared::endpoint_of(mail_message_update_content_endpoint),
    )
}

// side check for access
// ------------------------------------------------------------

/// `_can_edit_message(cls, message, **kwargs)` (thread.py:289).
pub async fn _can_edit_message(env: &Environment, message: &Records) -> OdooResult<bool> {
    let is_author = message
        .sudo(true)
        .get("is_current_user_or_guest_author")
        .await?
        .is_truthy();
    let is_admin = ret_value(
        env.user().call("_is_admin", &[], &Object::new()).await?,
        "res.users._is_admin",
    )?
    .is_truthy();
    Ok(is_author || is_admin)
}

/// `mail_thread_unsubscribe(self, res_model, res_id, partner_ids)`
/// (thread.py:293).
fn mail_thread_unsubscribe_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let res_model = args.kwargs.str("res_model")?.to_string();
        let res_id = args.kwargs.int("res_id")?;
        let partner_ids = args.kwargs.req("partner_ids")?.clone();
        let thread = env.model(&res_model).browse(res_id);
        thread.call("message_unsubscribe", &[partner_ids], &Object::new()).await?;
        let store = store_thread_follow(&thread).await?;
        Ok(req.make_json_response(&shared::store_as_dict(&store)?, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/thread/unsubscribe", methods=["POST"],
/// type="jsonrpc", auth="user")` route.
fn mail_thread_unsubscribe() -> Vec<Route> {
    make_mail_route(
        &["/mail/thread/unsubscribe"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["res_model", "res_id", "partner_ids"]),
        "<function odoo.addons.mail.controllers.thread.ThreadController.mail_thread_unsubscribe>",
        shared::endpoint_of(mail_thread_unsubscribe_endpoint),
    )
}

/// `mail_thread_subscribe(self, res_model, res_id, partner_ids)`
/// (thread.py:299).
fn mail_thread_subscribe_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let env = req.env()?;
        let res_model = args.kwargs.str("res_model")?.to_string();
        let res_id = args.kwargs.int("res_id")?;
        let partner_ids = args.kwargs.req("partner_ids")?.clone();
        let thread = env.model(&res_model).browse(res_id);
        thread.call("message_subscribe", &[partner_ids], &Object::new()).await?;
        let store = store_thread_follow(&thread).await?;
        Ok(req.make_json_response(&shared::store_as_dict(&store)?, Default::default(), None, 200).await?)
    })
}

/// The `@mail_route("/mail/thread/subscribe", methods=["POST"],
/// type="jsonrpc", auth="user")` route.
fn mail_thread_subscribe() -> Vec<Route> {
    make_mail_route(
        &["/mail/thread/subscribe"],
        RoutingOpts::new()
            .set_option("methods", ["POST"])
            .set_option("type", "jsonrpc")
            .set_option("auth", "user"),
        Some(&["res_model", "res_id", "partner_ids"]),
        "<function odoo.addons.mail.controllers.thread.ThreadController.mail_thread_subscribe>",
        shared::endpoint_of(mail_thread_subscribe_endpoint),
    )
}

/// `Store().add(thread, self._store_thread_follow_fields, as_thread=True)` —
/// the store of the subscribe / unsubscribe routes, built around the
/// classmethod `_store_thread_follow_fields` below.
async fn store_thread_follow(thread: &Records) -> OdooResult<StoreHandle> {
    let store = Store::new(None, None, None, None).await?;
    store
        .add(
            Some(thread),
            Fields::Fn(FieldFn::new(|res| {
                let res = res.clone();
                Box::pin(async move { _store_thread_follow_fields(&res).await })
            })),
            true,
            None,
            false,
        )
        .await?;
    Ok(store)
}

/// `_store_thread_follow_fields(cls, res: Store.FieldList)` (thread.py:305).
pub async fn _store_thread_follow_fields(res: &Arc<FieldList>) -> OdooResult<()> {
    FieldList::from_method(
        res,
        "_store_thread_fields",
        false,
        vals! {"request_list": v!(["followers", "suggestedRecipients"])},
    )
    .await
}

/// The routes of `thread.py`, in the decorator order.
fn thread_defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(mail_thread_recipients());
    routes.extend(mail_thread_recipients_get_suggested_recipients());
    routes.extend(mail_thread_partner_from_email());
    routes.extend(read_subscription_data());
    routes.extend(mail_message_post());
    routes.extend(mail_message_update_content());
    routes.extend(mail_thread_unsubscribe());
    routes.extend(mail_thread_subscribe());
    routes
}

/// The routes of the unit, in the Python file order (`webclient.py` and
/// `discuss/messaging_menu.py` carry only store handlers, `webmanifest.py`
/// only the service-worker helper).
pub fn defs() -> Vec<Route> {
    let mut defs = thread_defs();
    defs.extend(webmanifest::defs());
    defs.extend(websocket::defs());
    defs.extend(discuss_channel::defs());
    defs.extend(discuss_gif::defs());
    defs.extend(discuss_messaging_menu::defs());
    defs.extend(discuss_public_page::defs());
    defs
}

/// The `@store_handler` registrations of the unit, module by module: the
/// data the `@store_handler` decorators of the Python classes carry, for the
/// integrator's registration (see the status file).
pub fn store_handler_specs() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    let mut specs = Vec::new();
    specs.extend(webclient::store_handler_specs());
    specs.extend(discuss_channel::store_handler_specs());
    specs.extend(discuss_messaging_menu::store_handler_specs());
    specs.extend(websocket::store_handler_specs());
    specs.extend(webmanifest::store_handler_specs());
    specs.extend(discuss_gif::store_handler_specs());
    specs.extend(discuss_public_page::store_handler_specs());
    specs
}

#[cfg(test)]
#[path = "thread/tests.rs"]
mod tests;
