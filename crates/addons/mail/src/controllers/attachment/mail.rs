//! Port of `odoo/addons/mail/controllers/mail.py` (unit mail-ctl-attachment):
//! `class MailController(http.Controller)` — the generic `/mail/view` access
//! point, the unfollow link, the message redirect and the legacy icon
//! rendering routes.
//!
//! The PIL rendering of the icon routes (ImageColor / ImageFont / ImageDraw
//! and the PNG encode) has no equivalent in the unit dependency list: the
//! handlers keep their signatures and stop at a `todo!()` seam after the
//! pure prefix (icon normalization, color parsing, size clamping).

use odoo::prelude::*;
use odoo_orm::records::Records;
use odoo_http::requestlib::{url_encode, Request};
use odoo_http::response::{CookieExpiration, Response};
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared::{endpoint_of, make_route, py_int, ret_object, ret_to_recs, ret_value};
use crate::tools::discuss::routes::add_guest_to_context;

/// `_logger = logging.getLogger(__name__)`
const _LOGGER_NAME: &str = "odoo.addons.mail.controllers.mail";

// ---------------------------------------------------------------------------
// The classmethods of MailController (mail.py:31-185)
// ---------------------------------------------------------------------------

/// `MailController._redirect_to_generic_fallback(cls, model, res_id,
/// access_token=None, **kwargs)` (mail.py:32).
async fn _redirect_to_generic_fallback(
    req: &Request,
    model: &Value,
    res_id: &Value,
    access_token: Option<&Value>,
    kwargs: &Object,
) -> OdooResult<Response> {
    if req.session().uid().is_null() {
        return _redirect_to_login_with_mail_view(req, model, res_id, access_token, kwargs).await;
    }
    _redirect_to_messaging(req).await
}

/// `MailController._redirect_to_messaging(cls)` (mail.py:40).
async fn _redirect_to_messaging(req: &Request) -> OdooResult<Response> {
    let url = "/odoo/action-mail.action_discuss";
    req.redirect(url, 303, true).await
}

/// `MailController._redirect_to_login_with_mail_view(cls, model, res_id,
/// access_token=None, **kwargs)` (mail.py:45).
async fn _redirect_to_login_with_mail_view(
    req: &Request,
    model: &Value,
    res_id: &Value,
    access_token: Option<&Value>,
    kwargs: &Object,
) -> OdooResult<Response> {
    let env = req.env()?;
    let url_base = "/mail/view";
    let mut params = kwargs.clone();
    params.insert("model".into(), model.clone());
    params.insert("res_id".into(), res_id.clone());
    if let Some(access_token) = access_token {
        params.insert("access_token".into(), access_token.clone());
    }
    let url_params = ret_object(
        env.model("mail.thread").call("_get_action_link_params", &[v!("view")], &params).await?,
        "mail.thread._get_action_link_params",
    )?;
    let mail_view_url = format!("{url_base}?{}", url_encode_sorted(&url_params));
    let mut redirect = Object::new();
    redirect.insert("redirect".into(), Value::from(mail_view_url));
    req.redirect(&format!("/web/login?{}", url_encode(&redirect)), 303, true).await
}

/// `MailController._check_token(cls, token)` (mail.py:54).
async fn _check_token(req: &Request, token: &Value) -> OdooResult<bool> {
    let env = req.env()?;
    let base_link = req.path();
    let mut params = req.params().unwrap_or_default();
    params.shift_remove("token");
    let valid_token = ret_value(
        env
            .model("mail.thread")
            .call("_encode_link", &[Value::from(base_link), Value::Object(params)], &Object::new())
            .await?,
        "mail.thread._encode_link",
    )?
    .to_string();
    // tools.consteq(valid_token, str(token))
    Ok(odoo_tools::misc::consteq_str(&valid_token, &token.to_string()))
}

/// `MailController._check_token_and_record_or_redirect(cls, model, res_id,
/// token)` (mail.py:62).
///
/// The third return value of the Python is a redirect *coroutine* that no
/// caller ever awaits (the only caller unpacks it into `__` and drops it), so
/// it is a dead value and the port drops it (see the status file).
async fn _check_token_and_record_or_redirect(
    req: &Request,
    model: &str,
    res_id: i64,
    token: &Value,
) -> OdooResult<(bool, Option<Records>)> {
    let env = req.env()?;
    let comparison = _check_token(req, token).await?;
    if !comparison {
        log::warn!(target: _LOGGER_NAME, "Invalid token in route {}", req.full_path());
        return Ok((comparison, None));
    }
    // `try: record = request.env[model].browse(res_id).exists() except
    //  Exception: record = None`
    let record = match env.try_model(model) {
        Ok(record_model) => record_model.browse(res_id).exists().await.ok(),
        Err(_) => None,
    };
    Ok((comparison, record))
}

/// `MailController._redirect_to_record(cls, model, res_id, access_token=None,
/// **kwargs)` (mail.py:77).
///
/// access_token and kwargs are used in the portal controller override for the
/// Send by email or Share Link to give access to the record to a recipient
/// that has normally no access.
async fn _redirect_to_record(
    req: &Request,
    model: &Value,
    res_id: &Value,
    access_token: Option<&Value>,
    kwargs: &Object,
) -> OdooResult<Response> {
    let env = req.env()?;
    let uid = req.session().uid_opt();
    // `user = request.env['res.users'].sudo().browse(uid)`
    let user = match uid {
        Some(uid) => env.model("res.users").sudo(true).browse(uid),
        None => env.model("res.users").sudo(true).browse(()),
    };
    let mut cids: Vec<i64> = Vec::new();

    // no model / res_id, meaning no possible record -> redirect to login
    let model_str = model.as_str();
    if model_str.is_none() || !res_id.is_truthy() || !env.contains_model(model_str.unwrap_or("")) {
        return _redirect_to_generic_fallback(req, model, res_id, access_token, kwargs).await;
    }
    let model_str = model_str.expect("checked above");

    // find the access action using sudo to have the details about the access link
    let record_model = env.model(model_str);
    let res_id_int = res_id.to_i64();
    let record_sudo =
        record_model.browse(res_id_int.unwrap_or_default()).sudo(true).exists().await?;
    if record_sudo.is_empty() {
        // record does not seem to exist -> redirect to login
        return _redirect_to_generic_fallback(req, model, res_id, access_token, kwargs).await;
    }

    let suggested_company = ret_to_recs(
        record_sudo.call("_get_redirect_suggested_company", &[], &Object::new()).await?,
        &env,
        "res.company",
    )?;
    // the record has a window redirection: check access rights
    if let Some(uid) = uid {
        if !record_model.with_user(uid).has_access("read").await? {
            return _redirect_to_generic_fallback(req, model, res_id, access_token, kwargs).await;
        }
        // We need here to extend the "allowed_company_ids" to allow a
        // redirection to any record that the user can access, regardless of
        // currently visible records based on the "currently allowed companies".
        let user_company_id = user.get("company_id").await?;
        let cids_str = req
            .cookies()
            .await
            .get("cids")
            .cloned()
            .unwrap_or_else(|| Value::from(user_company_id.to_string()));
        let cids_str = cids_str.as_str().unwrap_or_default().to_string();
        cids = cids_str
            .split('-')
            .map(|cid| py_int(&Value::from(cid)))
            .collect::<OdooResult<Vec<_>>>()?;
        let check_access = |record_sudo: &Records, cids: &[i64]| {
            let record_sudo = record_sudo.clone();
            let cids = Value::from_vec(cids.iter().copied());
            async move {
                record_sudo
                    .with_user(uid)
                    .with_context(vals! {"allowed_company_ids": cids})
                    .check_access("read")
                    .await
            }
        };
        // `try: ... except AccessError: ... else: record_action = ...`
        let record_action = match check_access(&record_sudo, &cids).await {
            Err(OdooError::AccessError(_)) => {
                // In case the allowed_company_ids from the cookies (i.e. the
                // last user configuration on their browser) is not sufficient
                // to avoid an ir.rule access error, try the following heuristic:
                // - Guess the supposed necessary company to access the record
                //   via the method _get_redirect_suggested_company
                //   - If no company, then redirect to the messaging
                //   - Merge the suggested company with the companies on the cookie
                // - Make a new access test if it succeeds, redirect to the
                //   record. Otherwise, redirect to the messaging.
                if suggested_company.is_empty() {
                    return Err(OdooError::access(
                        "There is no candidate company that has read access to the record.",
                    ));
                }
                let suggested_company_id = suggested_company.id()?.as_i64().unwrap_or_default();
                cids.push(suggested_company_id);
                check_access(&record_sudo, &cids).await?;
                let value = cids.iter().map(|cid| cid.to_string()).collect::<Vec<_>>().join("-");
                req.future_response()
                    .set_cookie(
                        "cids",
                        &value,
                        None,
                        CookieExpiration::Default,
                        Some("/"),
                        None,
                        false,
                        false,
                        None,
                        "required",
                    )
                    .await?;
                ret_object(
                    record_sudo.call("_get_access_action", &[], &vals! {"access_uid": uid}).await?,
                    "mail.thread._get_access_action",
                )?
            }
            Err(e) => return Err(e),
            Ok(()) => ret_object(
                record_sudo.call("_get_access_action", &[], &vals! {"access_uid": uid}).await?,
                "mail.thread._get_access_action",
            )?,
        };
        finish_redirect_to_record(req, record_action, record_sudo, model_str, res_id_int, &mut cids, access_token, kwargs)
            .await
    } else {
        let record_action = ret_object(
            record_sudo.call("_get_access_action", &[], &Object::new()).await?,
            "mail.thread._get_access_action",
        )?;
        // we have an act_url (probably a portal link): we need to retry being
        // logged to check access
        let action_type = record_action.get("type").and_then(Value::as_str).unwrap_or_default();
        let target_type = record_action.get("target_type").and_then(Value::as_str);
        if action_type == "ir.actions.act_url" && target_type != Some("public") {
            return _redirect_to_login_with_mail_view(req, model, res_id, access_token, kwargs).await;
        }
        finish_redirect_to_record(req, record_action, record_sudo, model_str, res_id_int, &mut cids, access_token, kwargs)
            .await
    }
}

/// The shared tail of `_redirect_to_record` (mail.py:143-185): the URL
/// redirection of the record action, or the backend act_window URL.
async fn finish_redirect_to_record(
    req: &Request,
    mut record_action: Object,
    record_sudo: Records,
    model: &str,
    res_id: Option<i64>,
    cids: &mut [i64],
    access_token: Option<&Value>,
    kwargs: &Object,
) -> OdooResult<Response> {
    let env = req.env()?;
    record_action.shift_remove("target_type");
    let action_type = record_action.get("type").and_then(Value::as_str).unwrap_or_default();
    // the record has an URL redirection: use it directly
    if action_type == "ir.actions.act_url" {
        let mut url =
            record_action.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
        if let Some(highlight_message_id) =
            kwargs.get("highlight_message_id").filter(|value| value.is_truthy())
        {
            url = append_query_param(&url, "highlight_message_id", highlight_message_id);
        }
        return req.redirect(&url, 303, true).await;
    }
    // anything else than an act_window is not supported
    if action_type != "ir.actions.act_window" {
        return _redirect_to_messaging(req).await;
    }

    // backend act_window: when not logged, unless really readable as public,
    // user is going to be redirected to login -> keep mail/view as redirect
    // in that case. In case of readable record, we consider this might be
    // a customization and we do not change the behavior in stable
    let is_public = ret_value(
        env.user().call("_is_public", &[], &Object::new()).await?,
        "res.users._is_public",
    )?
    .is_truthy();
    if uid_of(req).is_none() || is_public {
        let env_user = env.user();
        let env_user_id = env_user.id()?.as_i64().unwrap_or_default();
        let has_access = record_sudo.with_user(env_user_id).has_access("read").await?;
        if !has_access {
            return _redirect_to_login_with_mail_view(
                req,
                &Value::from(model),
                &res_id.map(Value::from).unwrap_or(Value::Bool(false)),
                access_token,
                kwargs,
            )
            .await;
        }
    }

    let mut url_params = Object::new();
    let menu_id = ret_value(
        env
            .model("ir.ui.menu")
            .call("_get_best_backend_root_menu_id_for_model", &[Value::from(model)], &Object::new())
            .await?,
        "ir.ui.menu._get_best_backend_root_menu_id_for_model",
    )?;
    if menu_id.is_truthy() {
        url_params.insert("menu_id".into(), menu_id);
    }
    let view_id = ret_value(
        record_sudo.call("get_formview_id", &[], &Object::new()).await?,
        "get_formview_id",
    )?;
    if view_id.is_truthy() {
        url_params.insert("view_id".into(), view_id);
    }
    if let Some(highlight_message_id) =
        kwargs.get("highlight_message_id").filter(|value| value.is_truthy())
    {
        url_params.insert("highlight_message_id".into(), highlight_message_id.clone());
    }
    if !cids.is_empty() {
        let value = cids.iter().map(|cid| cid.to_string()).collect::<Vec<_>>().join("-");
        req.future_response()
            .set_cookie(
                "cids",
                &value,
                None,
                CookieExpiration::Default,
                Some("/"),
                None,
                false,
                false,
                None,
                "required",
            )
            .await?;
    }

    // @see commit c63d14a0485a553b74a8457aee158384e9ae6d3f
    // @see router.js: heuristics to discrimate a model name from an action path
    // is the presence of dots, or the prefix m- for models
    let model_in_url = if model.contains('.') { model.to_string() } else { format!("m-{model}") };
    let res_id_part = res_id.map(|res_id| res_id.to_string()).unwrap_or_else(|| "None".to_string());
    let url = format!("/odoo/{model_in_url}/{res_id_part}?{}", url_encode_sorted(&url_params));
    req.redirect(&url, 303, true).await
}

/// The uid of the current session (`request.session.uid`).
fn uid_of(req: &Request) -> Option<i64> {
    req.session().uid_opt()
}

/// `urlparse(url)._replace(query=urlencode(parse_qsl(query) +
/// [(key, value)])).geturl()` — append one query parameter to a URL. The
/// `url` crate only parses absolute URLs; the relative ones (the `url` of an
/// `act_url` action can be a path) split on the first `?`.
fn append_query_param(url: &str, key: &str, value: &Value) -> String {
    let value = value.to_string();
    if let Ok(mut parsed) = url::Url::parse(url) {
        parsed.query_pairs_mut().append_pair(key, &value);
        return parsed.to_string();
    }
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, Some(query)),
        None => (url, None),
    };
    let mut pairs: Vec<(String, String)> = query
        .map(|query| {
            url::form_urlencoded::parse(query.as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default();
    pairs.push((key.to_string(), value));
    let new_query =
        url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
    format!("{base}?{new_query}")
}

/// `url_encode(url_params, sort=True)`: the shim's `url_encode` walks the
/// mapping order, so the keys are sorted first.
fn url_encode_sorted(query: &Object) -> String {
    let mut keys: Vec<String> = query.keys().cloned().collect();
    keys.sort();
    let mut sorted = Object::new();
    for key in keys {
        sorted.insert(key.clone(), query.get(&key).cloned().unwrap_or(Value::Null));
    }
    url_encode(&sorted)
}

// ---------------------------------------------------------------------------
// The icon rendering helpers (mail.py:187-214)
// ---------------------------------------------------------------------------

/// The info to render one icon (`_get_icon_rendering_info` result dict).
pub struct IconRenderingInfo {
    /// `path`: the font file of the icon.
    pub path: &'static str,
    /// `icon`: the character to draw.
    pub icon: String,
}

/// `MailController._get_icon_rendering_info(icon, font, fill=False)`
/// (mail.py:188). The `oi` / material branches read the `ICONS` table of the
/// web addon (`from odoo.addons.web.icons import ICONS`), which is another
/// unit — they stay `todo!()` seams.
pub fn _get_icon_rendering_info(icon: &str, font: &str, fill: bool) -> OdooResult<IconRenderingInfo> {
    if font == "fa" {
        // legacy fontawesome icon
        let icon =
            if py_isdecimal(icon) { py_chr(icon)? } else { icon.to_string() }; // legacy fallback
        return Ok(IconRenderingInfo {
            path: "web/static/src/libs/fontawesome/fonts/fontawesome-webfont.ttf",
            icon,
        });
    }
    if py_isdecimal(icon) {
        // legacy custom odoo icon
        return Ok(IconRenderingInfo {
            path: "web/static/lib/odoo_ui_icons/fonts/odoo_ui_icons_backend.woff",
            icon: py_chr(icon)?,
        });
    }
    if icon.starts_with("oi_") {
        // custom odoo icon
        todo!("TODO(port): mail.py:205 reads web.icons.ICONS['{icon}']['codepoint'] (unit web)")
    }
    // default to 'oi' (material icons)
    let _ = fill;
    todo!("TODO(port): mail.py:209 reads web.icons.ICONS['{icon}']['codepoint'] (unit web)")
}

/// `str.isdecimal()` (the Unicode decimal digits; the Rust `is_numeric` is a
/// little wider — see the status file).
fn py_isdecimal(s: &str) -> bool {
    !s.is_empty() && s.chars().all(char::is_numeric)
}

/// `chr(int(icon))`: the character of a decimal codepoint (a `ValueError` of
/// `int()` or a `chr()` overflow is an internal error, like the Python raise
/// in a handler).
fn py_chr(digits: &str) -> OdooResult<String> {
    let codepoint = py_int(&Value::from(digits))?;
    let codepoint = u32::try_from(codepoint)
        .map_err(|_| OdooError::internal(format!("{codepoint} is not in range(chr)")))?;
    char::from_u32(codepoint)
        .map(|c| c.to_string())
        .ok_or_else(|| OdooError::internal(format!("{codepoint} is not in range(chr)")))
}

// ---------------------------------------------------------------------------
// The routes (mail.py:216-463)
// ---------------------------------------------------------------------------

/// `MailController.mail_action_view(self, model=None, res_id=None,
/// access_token=None, **kwargs)` (mail.py:217): generic access point from
/// notification emails. The heuristic to choose where to redirect the user is
/// the following:
///
/// - find a public URL
/// - if none found
///   - users with a read access are redirected to the document
///   - users without read access are redirected to the Messaging
///   - not logged users are redirected to the login page
///
/// models that have an access_token may apply variations on this.
async fn mail_action_view(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    // ==============================================================================================
    // This block of code disappeared on saas-11.3 to be reintroduced by TBE.
    // This is needed because after a migration from an older version to
    // saas-11.3, the link received by mail with a message_id no longer work.
    // So this block of code is needed to guarantee the backward compatibility
    // of those links.
    let message_id = args.kwargs.get("message_id").cloned().unwrap_or(Value::from(""));
    if let Some(message_id) = message_id.as_str().filter(|message_id| py_isdecimal(message_id)) {
        return req.redirect(&format!("/mail/message/{message_id}"), 303, true).await;
    }
    // ==============================================================================================
    let model = args.kwargs.get("model").cloned().unwrap_or(Value::Null);
    let mut res_id = args.kwargs.get("res_id").cloned().unwrap_or(Value::Null);
    // `if res_id and isinstance(res_id, str): try: res_id = int(res_id)
    //  except ValueError: res_id = False`
    if res_id.is_truthy() && res_id.as_str().is_some() {
        res_id = match res_id.to_i64() {
            Some(value) => Value::from(value),
            None => Value::Bool(false),
        };
    }
    let access_token = args.kwargs.get("access_token").cloned();
    _redirect_to_record(req, &model, &res_id, access_token.as_ref(), &args.kwargs).await
}

/// `MailController.mail_action_unfollow(self, model, res_id, pid, token,
/// **kwargs)` (mail.py:248) — csrf is disabled here because it will be called
/// by the MUA with unpredictable session at that time.
async fn mail_action_unfollow(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let model = args.kwargs.str("model")?.to_string();
    let res_id = py_int(args.kwargs.req("res_id")?)?;
    let token = args.kwargs.req("token")?.clone();
    let pid = py_int(args.kwargs.req("pid")?)?;
    let (comparison, record) =
        _check_token_and_record_or_redirect(req, &model, res_id, &token).await?;
    let Some(record) = record.filter(|_| comparison) else {
        // raise AccessError(_('Non existing record or wrong token.'))
        return Err(OdooError::access("Non existing record or wrong token."));
    };
    let record_sudo = record.sudo(true);
    record_sudo.call("message_unsubscribe", &[v!([pid])], &Object::new()).await?;

    let mut display_link = true;
    if req.session().uid().is_truthy() {
        display_link = record.has_access("read").await?;
    }

    let record_sudo_display_name = record_sudo.get("display_name").await?;
    let ir_model = ret_to_recs(
        env.model("ir.model").sudo(true).call("_get", &[Value::from(model)], &Object::new()).await?,
        &env,
        "ir.model",
    )?;
    let model_name = ir_model.get("display_name").await?;
    let access_url = if display_link {
        ret_value(
            record_sudo.call("_notify_get_action_link", &[v!("view")], &Object::new()).await?,
            "mail.thread._notify_get_action_link",
        )?
    } else {
        Value::Bool(false)
    };
    // `request.render('mail.message_document_unfollowed', {...})` — the lazy
    // branch of `Request::render`, inlined because the shim's `render` future
    // is not `Send` (see the status file).
    let mut qcontext = Object::new();
    qcontext.insert("name".into(), record_sudo_display_name);
    qcontext.insert("model_name".into(), model_name);
    qcontext.insert("access_url".into(), access_url);
    let mut response = Response::new(odoo_http::response::ResponseBody::Empty);
    response.set_default(Some("mail.message_document_unfollowed"), Some(qcontext), None);
    Ok(response)
}

/// `MailController.mail_thread_message_redirect(self, message_id, **kwargs)`
/// (mail.py:269).
async fn mail_thread_message_redirect(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let message_id = args.path.int("message_id")?;
    let message = env
        .model("mail.message")
        .search(&v!([v!(["id", "=", message_id])]), 0, None, None)
        .await?;
    if message.is_empty() {
        let is_public = ret_value(
            env.user().call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?
        .is_truthy();
        if is_public {
            return req
                .redirect(&format!("/web/login?redirect=/mail/message/{message_id}"), 303, true)
                .await;
        }
        // raise NotFound()
        return Err(req.not_found(None));
    }
    let model = message.get("model").await?;
    let res_id = message.get("res_id").await?;
    let mut kwargs = Object::new();
    kwargs.insert("highlight_message_id".into(), v!(message_id));
    _redirect_to_record(req, &model, &res_id, None, &kwargs).await
}

// ---------------------------------------------------------------------------
// The legacy icon routes (mail.py:278-463)
// ---------------------------------------------------------------------------

/// The replacement table of `export_icon_to_png_legacy` (mail.py:319-336):
/// the old Twitter icon codes map onto their X replacements.
fn oi_font_char_codes(code: &str) -> Option<&'static str> {
    match code {
        "61569" => Some("59464"), // F081 -> E848: oi_x-square
        "61593" => Some("59418"), // F099 -> E81A: oi_x
        // Addition of new icons
        "59407" => Some("59407"), // E80F: oi_strava
        "59409" => Some("59409"), // E811: oi_discord
        "59416" => Some("59416"), // E818: oi_threads
        "59417" => Some("59417"), // E819: oi_kickstarter
        "59418" => Some("59418"), // E81A: oi_twitter
        "59419" => Some("59419"), // E81B: oi_tiktok
        "59420" => Some("59420"), // E81C: oi_bluesky
        "59421" => Some("59421"), // E81D: oi_google-play
        "59464" => Some("59464"), // E848: oi_twitter-square
        _ => None,
    }
}

/// The `normalize_color` closure of `export_icon_to_png_legacy` (mail.py:342):
/// convert the opacity value compatible with PIL Image color (0 to 255) when
/// the color specifier is 'rgba', then the components as the `RRGGBB[AA]`
/// hex string. PIL also parses the named colors ('red', ...); the port does
/// not carry the color-name table, those fall back to `default` (see the
/// status file).
fn normalize_color(hex_color: &str, default: &str) -> String {
    let mut color = hex_color.to_string();
    if color.starts_with("rgba") {
        // `*rgb, a = hex_color.strip(')').split(',')`
        let stripped = color.trim_end_matches(')');
        let parts: Vec<&str> = stripped.split(',').collect();
        let Some((alpha, rgb)) = parts.split_last() else {
            return default.to_string();
        };
        // `opacity = str(floor(float(a) * 255))` — a ValueError of `float()`
        // is caught by the Python `try`
        let Ok(alpha) = alpha.trim().parse::<f64>() else {
            return default.to_string();
        };
        let opacity = (alpha * 255.0).floor() as i64;
        color = format!("{})", format!("{},{}", rgb.join(","), opacity));
    }
    match image_color_getrgb(&color) {
        Ok(components) => {
            components.iter().map(|n| format!("{n:02x}")).collect::<Vec<_>>().join("")
        }
        Err(_) => default.to_string(),
    }
}

/// `ImageColor.getrgb(color)` for the specifiers this file builds: `#rgb`,
/// `#rrggbb`, `#rrggbbaa`, `rgb(r,g,b)` and `rgba(r,g,b[,a])` (the alpha of
/// the `rgba()` form is a float 0-1 or an int 0-255, like PIL). The named
/// colors of PIL are not carried (see `normalize_color`).
fn image_color_getrgb(color: &str) -> OdooResult<Vec<u8>> {
    let unknown = || OdooError::internal(format!("unknown color specifier: {color:?}"));
    let color = color.trim();
    let parse_hex_pair = |hex: &str| {
        u8::from_str_radix(hex, 16).map_err(|_| unknown())
    };
    if let Some(hex) = color.strip_prefix('#') {
        return match hex.len() {
            // PIL expands each digit of a `#rgb` into its doubled value (c * 17)
            3 => hex
                .chars()
                .map(|c| {
                    u32::from_str_radix(&c.to_string(), 16).map(|d| (d * 17) as u8).map_err(|_| unknown())
                })
                .collect::<OdooResult<Vec<u8>>>(),
            6 | 8 => (0..hex.len())
                .step_by(2)
                .map(|i| parse_hex_pair(&hex[i..i + 2]))
                .collect::<OdooResult<Vec<u8>>>(),
            _ => Err(unknown()),
        };
    }
    if let Some(inner) = color.strip_prefix("rgba(").and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 4 {
            return Err(unknown());
        }
        let mut components = parts[..3]
            .iter()
            .map(|part| {
                part.parse::<f64>().map(|value| value as u8).map_err(|_| unknown())
            })
            .collect::<OdooResult<Vec<u8>>>()?;
        // PIL: the alpha is a float 0-1 (scaled to 0-255) or an int 0-255
        let alpha_spec = parts[3];
        let alpha: f64 = alpha_spec.parse().map_err(|_| unknown())?;
        let alpha = if alpha_spec.contains('.') { (alpha * 255.0) as u8 } else { alpha as u8 };
        components.push(alpha);
        return Ok(components);
    }
    if let Some(inner) = color.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 3 {
            return Err(unknown());
        }
        return parts
            .iter()
            .map(|part| part.parse::<f64>().map(|value| value as u8).map_err(|_| unknown()))
            .collect::<OdooResult<Vec<u8>>>();
    }
    Err(unknown())
}

/// `MailController.export_icon_to_png_legacy(self, icon, color='#000',
/// bg=None, size=100, alpha=255, font='fa', width=None, height=None)`
/// (mail.py:301): this legacy method converts an unicode character to an
/// image (using Font Awesome font by default) and is used only for mass
/// mailing because custom fonts are not supported in mail.
///
/// :param icon : string or decimal encoding of unicode character
/// :param color : RGB code of the color
/// :param bg : RGB code of the background color
/// :param size : Pixels in integer
/// :param alpha : (unused) transparency of the image from 0 to 255
/// :param font : font key ('fa' or 'oi')
/// :param width : Pixels in integer
/// :param height : Pixels in integer
///
/// :returns PNG image converted from given font
async fn export_icon_to_png_legacy(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    // --- Legacy font and icon normalization
    // For custom icons, use the corresponding custom font
    let mut icon = args.kwargs.str("icon")?.to_string();
    let mut font = args.kwargs.opt_str("font")?.unwrap_or("fa").to_string();
    if py_isdecimal(&icon) {
        if let Some(replacement) = oi_font_char_codes(&icon) {
            icon = replacement.to_string();
            font = "oi".to_string();
        }
    }

    // --- Legacy bg and color normalization
    let bg = match args.kwargs.get("bg").and_then(Value::as_str) {
        Some(bg) => normalize_color(bg, "00000000"),
        None => "00000000".to_string(),
    };
    let color = normalize_color(args.kwargs.opt_str("color")?.unwrap_or("#000"), "000000ff");

    // --- Legacy height, width and font_size normalization
    let alpha = args.kwargs.opt_int("alpha")?.unwrap_or(255);
    let size = args.kwargs.opt_int("size")?.unwrap_or(100);
    let width = args.kwargs.opt_int("width")?;
    let height = args.kwargs.opt_int("height")?;
    // `size = max(width, height, 1) if width else size` — a `height` missing
    // while `width` is given is a `TypeError` of the Python `max`; the port
    // falls back to 0 (see the status file).
    let size = match width {
        Some(width) => std::cmp::max(std::cmp::max(width, height.unwrap_or(0)), 1),
        None => size,
    };
    let width = width.unwrap_or(size);
    let height = height.unwrap_or(size);
    // Make sure we have at least size=1
    let width = std::cmp::max(1, std::cmp::min(width, 512));
    let height = std::cmp::max(1, std::cmp::min(height, 512));
    let font_size = height;
    let _ = alpha;

    export_icon_to_png_core(req, &icon, &font, 0, &color, &bg, width, height, font_size).await
}

/// The shared rendering of `export_icon_to_png` (mail.py:371-463): the pure
/// prefix (icon info, colors, size clamping) then the PIL drawing, which has
/// no Rust equivalent in the unit dependency list.
///
/// :param icon : icon ligature, or decimal encoding of unicode character
/// :param font : font key ('fa' or 'oi')
/// :param fill : FILL axis (0 or 1), ignored if not relevant
/// :param color : font color RGB or RGBA hexadecimal string
/// :param bg : background color RGB or RGBA hexadecimal string
/// :param width : Pixels in integer
/// :param height : Pixels in integer
/// :param font_size : Pixels in integer
///
/// :returns PNG image converted from given font
async fn export_icon_to_png_core(
    req: &Request,
    icon: &str,
    font: &str,
    fill: i64,
    color: &str,
    bg: &str,
    width: i64,
    height: i64,
    font_size: i64,
) -> OdooResult<Response> {
    let rendering_info = _get_icon_rendering_info(icon, font, fill != 0)?;
    let icon = rendering_info.icon;

    // Format colors for PIL: `'#' + str.lower(color)` then
    // `ImageColor.getrgb(...)`, `alpha = color_tuple[3] if len(...) == 4 else 255`
    let color = format!("#{}", color.to_lowercase());
    let color_tuple = image_color_getrgb(&color)?;
    let alpha = if color_tuple.len() == 4 { color_tuple[3] } else { 255 };
    let bg = format!("#{}", bg.to_lowercase());
    let _bg = image_color_getrgb(&bg)?;
    // Make sure we have at least size=1
    let width = std::cmp::max(1, std::cmp::min(width, 512));
    let height = std::cmp::max(1, std::cmp::min(height, 512));
    let font_size = std::cmp::max(1, std::cmp::min(font_size, 512));
    let _ = (alpha, icon, req, width, height, font_size);
    todo!(
        "TODO(port): mail.py:402 renders the icon with PIL (ImageDraw masks, ImageFont \
         truetype of the font path) and answers with send_file (mimetype='image/png', \
         max_age=STATIC_CACHE) — no image/font crate in the unit dependency list"
    )
}

/// `MailController.export_icon_to_png(self, icon, font='oi', fill=0,
/// color='000000ff', bg='00000000', width=16, height=16, font_size=16)`
/// (mail.py:371): convert an icon to an image. Is used only for mass mailing
/// because custom fonts are not supported in mail.
async fn export_icon_to_png(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let icon = args.kwargs.str("icon")?.to_string();
    let font = args.kwargs.opt_str("font")?.unwrap_or("oi").to_string();
    let fill = args.kwargs.opt_int("fill")?.unwrap_or(0);
    let color = args.kwargs.opt_str("color")?.unwrap_or("000000ff").to_string();
    let bg = args.kwargs.opt_str("bg")?.unwrap_or("00000000").to_string();
    let width = args.kwargs.opt_int("width")?.unwrap_or(16);
    let height = args.kwargs.opt_int("height")?.unwrap_or(16);
    let font_size = args.kwargs.opt_int("font_size")?.unwrap_or(16);
    export_icon_to_png_core(req, &icon, &font, fill, &color, &bg, width, height, font_size).await
}

/// The paths of the legacy `font_to_img` routes (mail.py:279-300).
const LEGACY_FONT_TO_IMG_PATHS: &[&str] = &[
    "/web_editor/font_to_img/<icon>",
    "/web_editor/font_to_img/<icon>/<color>",
    "/web_editor/font_to_img/<icon>/<color>/<int:size>",
    "/web_editor/font_to_img/<icon>/<color>/<int:width>x<int:height>",
    "/web_editor/font_to_img/<icon>/<color>/<int:size>/<int:alpha>",
    "/web_editor/font_to_img/<icon>/<color>/<int:width>x<int:height>/<int:alpha>",
    "/web_editor/font_to_img/<icon>/<color>/<bg>",
    "/web_editor/font_to_img/<icon>/<color>/<bg>/<int:size>",
    "/web_editor/font_to_img/<icon>/<color>/<bg>/<int:width>x<int:height>",
    "/web_editor/font_to_img/<icon>/<color>/<bg>/<int:width>x<int:height>/<int:alpha>",
    "/mail/font_to_img/<icon>",
    "/mail/font_to_img/<icon>/<color>",
    "/mail/font_to_img/<icon>/<color>/<int:size>",
    "/mail/font_to_img/<icon>/<color>/<int:width>x<int:height>",
    "/mail/font_to_img/<icon>/<color>/<int:size>/<int:alpha>",
    "/mail/font_to_img/<icon>/<color>/<int:width>x<int:height>/<int:alpha>",
    "/mail/font_to_img/<icon>/<color>/<bg>",
    "/mail/font_to_img/<icon>/<color>/<bg>/<int:size>",
    "/mail/font_to_img/<icon>/<color>/<bg>/<int:width>x<int:height>",
    "/mail/font_to_img/<icon>/<color>/<bg>/<int:width>x<int:height>/<int:alpha>",
];

/// The routes of `mail.py`, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @http.route('/mail/view', type='http', auth='public')
    routes.extend(make_route(
        &["/mail/view"],
        RoutingOpts::new().set_option("type", "http").set_option("auth", "public"),
        // `def mail_action_view(self, model=None, res_id=None, access_token=None, **kwargs)`
        None,
        "<function odoo.addons.mail.controllers.mail.MailController.mail_action_view>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_action_view(req, args).await })),
    ));
    // @http.route('/mail/unfollow', type='http', auth='public', csrf=False)
    routes.extend(make_route(
        &["/mail/unfollow"],
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("csrf", false),
        Some(&["model", "res_id", "pid", "token"]),
        "<function odoo.addons.mail.controllers.mail.MailController.mail_action_unfollow>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_action_unfollow(req, args).await })),
    ));
    // @http.route('/mail/message/<int:message_id>', type='http', auth='public')
    // @add_guest_to_context
    routes.extend(make_route(
        &["/mail/message/<int:message_id>"],
        RoutingOpts::new().set_option("type", "http").set_option("auth", "public"),
        Some(&[]),
        "<function odoo.addons.mail.controllers.mail.MailController.mail_thread_message_redirect>",
        add_guest_to_context(endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_thread_message_redirect(req, args).await }))),
    ));
    // @http.route([... 20 paths ...], type='http', auth='none')
    routes.extend(make_route(
        LEGACY_FONT_TO_IMG_PATHS,
        RoutingOpts::new().set_option("type", "http").set_option("auth", "none"),
        Some(&["icon", "color", "bg", "size", "alpha", "font", "width", "height"]),
        "<function odoo.addons.mail.controllers.mail.MailController.export_icon_to_png_legacy>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { export_icon_to_png_legacy(req, args).await })),
    ));
    // @http.route(['/mail/font_to_img/<icon>/<font>/<int:fill>/<color>/<bg>/...'],
    //             type='http', auth='none')
    routes.extend(make_route(
        &["/mail/font_to_img/<icon>/<font>/<int:fill>/<color>/<bg>/<int:width>x<int:height>fs<int:font_size>"],
        RoutingOpts::new().set_option("type", "http").set_option("auth", "none"),
        Some(&["icon", "font", "fill", "color", "bg", "width", "height", "font_size"]),
        "<function odoo.addons.mail.controllers.mail.MailController.export_icon_to_png>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { export_icon_to_png(req, args).await })),
    ));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, RouteType};

    /// The routes against the Python decorators.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        let get = |path: &str| routes.iter().find(|route| route.path == path);

        // @http.route('/mail/view', type='http', auth='public')
        let route = get("/mail/view").expect("/mail/view route");
        assert!(route.methods.is_empty());
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));

        // @http.route('/mail/unfollow', type='http', auth='public', csrf=False)
        let route = get("/mail/unfollow").expect("/mail/unfollow route");
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));
        assert_eq!(route.csrf, Some(false));

        // @http.route('/mail/message/<int:message_id>', type='http', auth='public')
        let route = get("/mail/message/<int:message_id>").expect("message redirect route");
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));

        // @http.route([...], type='http', auth='none') — the 20 legacy paths
        for path in LEGACY_FONT_TO_IMG_PATHS {
            let route = get(path).unwrap_or_else(|| panic!("{path} route"));
            assert!(matches!(route.type_, RouteType::Http), "{path}");
            assert!(matches!(route.auth, Auth::None), "{path}");
        }

        // @http.route(['/mail/font_to_img/...'], type='http', auth='none')
        let route = get(
            "/mail/font_to_img/<icon>/<font>/<int:fill>/<color>/<bg>/<int:width>x<int:height>fs<int:font_size>",
        )
        .expect("font_to_img route");
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::None));

        // 1 (view) + 1 (unfollow) + 1 (message) + 20 (legacy) + 1 (font_to_img)
        assert_eq!(routes.len(), 24);
    }

    /// `str.isdecimal()` of the icon handling: the decimal digits pass, the
    /// other characters do not.
    #[test]
    fn isdecimal_of_the_icons() {
        assert!(py_isdecimal("59464"));
        assert!(py_isdecimal("0"));
        assert!(!py_isdecimal(""));
        assert!(!py_isdecimal("oi_x"));
        assert!(!py_isdecimal("61x"));
    }

    /// `chr(int(icon))` of the legacy fallbacks.
    #[test]
    fn chr_of_the_icon_codes() {
        assert_eq!(py_chr("59464").unwrap(), "\u{e848}");
        assert_eq!(py_chr("65").unwrap(), "A");
        // int() of a garbage string is the ValueError of the Python
        assert!(py_chr("not digits").is_err());
        // chr() out of range
        assert!(py_chr("99999999999").is_err());
    }

    /// The replacement table of the legacy route: only the listed codes map,
    /// and the replacement is the value itself for the additions.
    #[test]
    fn legacy_icon_code_replacements() {
        assert_eq!(oi_font_char_codes("61569"), Some("59464"));
        assert_eq!(oi_font_char_codes("61593"), Some("59418"));
        assert_eq!(oi_font_char_codes("59407"), Some("59407"));
        assert_eq!(oi_font_char_codes("59464"), Some("59464"));
        assert_eq!(oi_font_char_codes("61570"), None);
        assert_eq!(oi_font_char_codes("x"), None);
    }

    /// `normalize_color`: the rgba() opacity conversion, the hex output, and
    /// the default on unparsable input.
    #[test]
    fn legacy_color_normalization() {
        // `rgba(1, 2, 3, 0.5)` -> `rgba(1,2,3,127)` -> 0102037f
        assert_eq!(normalize_color("rgba(1, 2, 3, 0.5)", "00000000"), "0102037f");
        // an int alpha stays an int
        assert_eq!(normalize_color("rgba(1, 2, 3, 255)", "00000000"), "010203ff");
        // `#000` doubles the digits, like PIL
        assert_eq!(normalize_color("#000", "000000ff"), "000000");
        assert_eq!(normalize_color("#00ff00", "000000ff"), "00ff00");
        // ValueError -> default
        assert_eq!(normalize_color("red", "deadbeef"), "deadbeef");
        assert_eq!(normalize_color("rgba(x)", "00000000"), "00000000");
    }

    /// `ImageColor.getrgb` for the specifiers the icon routes build.
    #[test]
    fn image_color_parsing() {
        assert_eq!(image_color_getrgb("#000000ff").unwrap(), vec![0, 0, 0, 255]);
        assert_eq!(image_color_getrgb("#00ff00").unwrap(), vec![0, 255, 0]);
        assert_eq!(image_color_getrgb("#fff").unwrap(), vec![255, 255, 255]);
        assert_eq!(image_color_getrgb("rgba(1,2,3,127)").unwrap(), vec![1, 2, 3, 127]);
        assert_eq!(image_color_getrgb("rgba(1,2,3,0.5)").unwrap(), vec![1, 2, 3, 127]);
        assert_eq!(image_color_getrgb("rgb(10,20,30)").unwrap(), vec![10, 20, 30]);
        // the named colors of PIL are not carried
        assert!(image_color_getrgb("red").is_err());
    }

    /// The query-parameter appending of the `highlight_message_id` (the
    /// `urlparse` dance of `_redirect_to_record`).
    #[test]
    fn append_highlight_message_id() {
        let highlight = v!(42);
        assert_eq!(
            append_query_param("/odoo/x/1", "highlight_message_id", &highlight),
            "/odoo/x/1?highlight_message_id=42"
        );
        assert_eq!(
            append_query_param("/mail/view?model=x", "highlight_message_id", &highlight),
            "/mail/view?model=x&highlight_message_id=42"
        );
        assert_eq!(
            append_query_param(
                "https://odoo.example/odoo/action/1?cids=1",
                "highlight_message_id",
                &highlight
            ),
            "https://odoo.example/odoo/action/1?cids=1&highlight_message_id=42"
        );
    }

    /// `url_encode(url_params, sort=True)`: the keys are sorted.
    #[test]
    fn url_encode_sorted_keys() {
        let mut params = Object::new();
        params.insert("view_id".into(), v!(7));
        params.insert("menu_id".into(), v!(2));
        let encoded = url_encode_sorted(&params);
        assert_eq!(encoded, "menu_id=2&view_id=7");
    }
}
