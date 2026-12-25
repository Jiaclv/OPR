//! Port of `odoo/addons/mail/controllers/google_translate.py` (unit
//! mail-ctl-attachment): `class GoogleTranslateController(Controller)` and
//! its `translate` route.
//!
//! The `requests` calls go through `reqwest` (the HTTP client of the unit
//! crate); a reqwest failure of `_post` is carried as an internal error
//! tagged `RequestException: ...`, which the `except
//! requests.exceptions.RequestException` of `translate` matches on.

use std::time::Duration;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::records::Records;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared::{endpoint_of, make_route, ret_value};
use crate::tools::discuss::routes::mail_route;

/// `GoogleTranslateController.translate(self, message_id)` (google_translate.py:14)
/// (`@mail_route("/mail/message/translate", type="jsonrpc", auth="public")`).
async fn translate(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let message_id = args.kwargs.req("message_id")?.clone();
    // sudo: ir.config_parameter - read keys are hard-coded and values are only
    // used for server requests
    let ir_config = env.model("ir.config_parameter").sudo(true);
    let use_google_translate_api = ret_value(
        ir_config.call("get_bool", &[v!("mail.use_google_translate_api")], &Object::new()).await?,
        "ir.config_parameter.get_bool",
    )?
    .is_truthy();
    if !use_google_translate_api {
        return ok_response(req).await;
    }
    let message = env
        .model("mail.message")
        .search(&v!([v!(["id", "=", message_id])]), 0, None, None)
        .await?;
    if message.is_empty() {
        // raise request.not_found()
        return Err(req.not_found(None));
    }
    let is_public = ret_value(
        env.user().call("_is_public", &[], &Object::new()).await?,
        "res.users._is_public",
    )?
    .is_truthy();
    if is_public {
        // avoid translating messages sent by the current public user/guest
        // author, as the translation would be costly and unnecessary since
        // created by the user himself
        let is_current_author = message.get("is_current_user_or_guest_author").await?.is_truthy();
        if is_current_author {
            return ok_response(req).await;
        }
    }
    let translation_model = env.model("mail.message.translation");
    let frontend_lang = req.cookies().await.get("frontend_lang").cloned().unwrap_or(Value::Null);
    let request_lang = ret_value(
        translation_model
            .call("_get_request_lang", &[frontend_lang], &Object::new())
            .await?,
        "mail.message.translation._get_request_lang",
    )?;
    if !request_lang.is_truthy() {
        return ok_response(req).await;
    }
    let target_lang = ret_value(
        translation_model
            .call("_get_target_lang", &[request_lang.clone()], &Object::new())
            .await?,
        "mail.message.translation._get_target_lang",
    )?;
    let domain = v!([
        v!(["message_id", "=", message.id()?.to_value()]),
        v!(["target_lang", "=", target_lang.clone()]),
    ]);
    // sudo: mail.message.translation - searching translations of a message that
    // can be read with standard ACL
    let translation = translation_model.sudo(true).search(&domain, 0, None, None).await?;
    let translation = if translation.is_empty() {
        // Paid API calls: a concurrent request waits for the translation and
        // reads it.
        let lock_key =
            format!("mail.message.translation({}, {})", message.id()?.to_value(), target_lang.to_string());
        // `SELECT pg_advisory_xact_lock(hashtext(%s))`
        env.cr().execute("SELECT pg_advisory_xact_lock(hashtext(%s))", &[Value::from(lock_key)]).await?;
        _get_committed_translation(&env, &message, &target_lang).await?
    } else {
        translation
    };
    if translation.is_empty() {
        // `try: ... except requests.exceptions.RequestException: return
        //  {"error": _("Translation service unavailable")}`
        return match create_translation(req, &translation_model, &message, &target_lang).await {
            Ok(created) => respond_translation(req, &env, &created, &target_lang, &request_lang).await,
            Err(e) if is_request_exception(&e) => {
                let res = v!({"error": "Translation service unavailable"});
                Ok(req.make_json_response(&res, Default::default(), None, 200).await?)
            }
            Err(e) => Err(e),
        };
    }
    respond_translation(req, &env, &translation, &target_lang, &request_lang).await
}

/// The body of the `try` in `translate` (google_translate.py:43-56): detect
/// the source language, translate when needed, store the translation.
async fn create_translation(
    req: &Request,
    translation_model: &Records,
    message: &Records,
    target_lang: &Value,
) -> OdooResult<Records> {
    let source_lang = _detect_source_lang(req, message).await?;
    // A message already in the target language is stored as is, so its
    // language is detected once.
    let body_value = message.get("body").await?;
    let body = if !Value::from(source_lang.as_str()).py_eq(target_lang) {
        _get_translation(req, &body_value.to_string(), &source_lang, &target_lang.to_string()).await?
    } else {
        body_value.to_string()
    };
    // sudo: mail.message.translation - create translation of a message that
    // can be read with standard ACL
    let vals = vals! {
        "body": body,
        "message_id": message.id()?.to_value(),
        "source_lang": source_lang,
        "target_lang": target_lang.clone(),
    };
    translation_model.sudo(true).create(vec![vals]).await
}

/// The tail of `translate` (google_translate.py:59-64): a message already in
/// the target language answers nothing, the others their body and language
/// name.
async fn respond_translation(
    req: &Request,
    env: &Environment,
    translation: &Records,
    target_lang: &Value,
    request_lang: &Value,
) -> OdooResult<Response> {
    let source_lang = translation.get("source_lang").await?;
    if source_lang.py_eq(target_lang) {
        return ok_response(req).await;
    }
    let lang_name = ret_value(
        env
            .model("mail.message.translation")
            .call("_get_source_lang_name", &[source_lang, request_lang.clone()], &Object::new())
            .await?,
        "mail.message.translation._get_source_lang_name",
    )?;
    let body = translation.get("body").await?;
    let res = v!({"body": body, "lang_name": lang_name});
    Ok(req.make_json_response(&res, Default::default(), None, 200).await?)
}

/// `None` (google_translate.py:18 and friends): the JSON-RPC result of an
/// early `return`.
async fn ok_response(req: &Request) -> OdooResult<Response> {
    Ok(req.make_json_response(&null, Default::default(), None, 200).await?)
}

/// `GoogleTranslateController._get_committed_translation(message, target_lang)`
/// (google_translate.py:66): a new transaction sees the translations stored
/// after the request's transaction started. The Python returns the row dict
/// (or None); the caller only tests truthiness and reads the fields, so the
/// row comes back as the browsed translation record when it exists.
async fn _get_committed_translation(
    env: &Environment,
    message: &Records,
    target_lang: &Value,
) -> OdooResult<Records> {
    let registry = env.registry().clone();
    let uid = env.uid();
    let context = env.context().clone();
    let su = env.su();
    let cr = registry.cursor(false).await?;
    let fresh_env = Environment::new(cr, uid, context, su, registry)?;
    fresh_env
        .cr()
        .execute(
            "SELECT body, source_lang FROM mail_message_translation \
             WHERE message_id = %s AND target_lang = %s",
            &[message.id()?.to_value(), target_lang.clone()],
        )
        .await?;
    let row = fresh_env.cr().dictfetchone().await?;
    let translation = fresh_env.model("mail.message.translation");
    match row {
        Some(_) => Ok(translation.browse(message.id()?)),
        None => Ok(translation.browse(())),
    }
}

/// `GoogleTranslateController._detect_source_lang(message)` (google_translate.py:76).
async fn _detect_source_lang(req: &Request, message: &Records) -> OdooResult<String> {
    let env = req.env()?;
    // sudo: mail.message.translation - searching translations of a message that
    // can be read with standard ACL
    let translation = env
        .model("mail.message.translation")
        .sudo(true)
        .search(&v!([v!(["message_id", "=", message.id()?.to_value()])]), 0, Some(1), None)
        .await?;
    if !translation.is_empty() {
        let source_lang = translation.get("source_lang").await?;
        return Ok(source_lang.to_string());
    }
    let body = message.get("body").await?;
    // `self._post(endpoint="detect", data={"q": html_to_inner_content(message.body)})`
    let q = odoo_tools::mail::html_to_inner_content(body.as_str());
    let response = _post(req, "detect", vals! {"q": q}).await?;
    let json = response
        .json::<serde_json::Value>()
        .await
        .map_err(|e| OdooError::internal(format!("invalid JSON from the translate API: {e}")))?;
    // `response.json()["data"]["detections"][0][0]["language"]`
    let json = Value::from_json(json);
    let language = json
        .get("data")
        .and_then(|data| data.get("detections"))
        .and_then(|detections| detections.idx(0))
        .and_then(|first| first.idx(0))
        .and_then(|second| second.get("language"))
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("KeyError in the translate API response (detections)"))?
        .to_string();
    Ok(language)
}

/// `GoogleTranslateController._get_translation(body, source_lang, target_lang)`
/// (google_translate.py:84).
async fn _get_translation(
    req: &Request,
    body: &str,
    source_lang: &str,
    target_lang: &str,
) -> OdooResult<String> {
    let response = _post(req, "", vals! {"q": body, "target": target_lang, "source": source_lang}).await?;
    let json = response
        .json::<serde_json::Value>()
        .await
        .map_err(|e| OdooError::internal(format!("invalid JSON from the translate API: {e}")))?;
    // `response.json()["data"]["translations"][0]["translatedText"]`
    let json = Value::from_json(json);
    let translated = json
        .get("data")
        .and_then(|data| data.get("translations"))
        .and_then(|translations| translations.idx(0))
        .and_then(|first| first.get("translatedText"))
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("KeyError in the translate API response (translations)"))?
        .to_string();
    Ok(translated)
}

/// `GoogleTranslateController._post(endpoint="", data=None)` (google_translate.py:88).
///
/// `requests.post(url, data=data, timeout=3)` then
/// `response.raise_for_status()`: the network errors of reqwest carry the
/// `RequestException: ` tag (see the module documentation), the JSON
/// navigation errors of the callers do not.
async fn _post(req: &Request, endpoint: &str, data: Object) -> OdooResult<reqwest::Response> {
    let env = req.env()?;
    // sudo: ir.config_parameter - reading google translate api key, using it to
    // make the request
    let api_key = ret_value(
        env.model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!("mail.google_translate_api_key")], &Object::new())
            .await?,
        "ir.config_parameter.get_str",
    )?
    .to_string();
    let url = format!("https://translation.googleapis.com/language/translate/v2/{endpoint}?key={api_key}");
    let client = reqwest::Client::new();
    client
        .post(&url)
        .form(&data)
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|e| OdooError::internal(format!("RequestException: {e}")))
}

/// `except requests.exceptions.RequestException` — matches the tagged
/// network errors of [`_post`].
fn is_request_exception(error: &OdooError) -> bool {
    matches!(error, OdooError::Internal(message) if message.starts_with("RequestException: "))
}

/// The route of `google_translate.py`.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @mail_route("/mail/message/translate", type="jsonrpc", auth="public")
    let mut translated = make_route(
        &["/mail/message/translate"],
        RoutingOpts::new().set_option("type", "jsonrpc").set_option("auth", "public"),
        Some(&["message_id"]),
        "<function odoo.addons.mail.controllers.google_translate.GoogleTranslateController.translate>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { translate(req, args).await })),
    );
    routes.push(mail_route(translated.remove(0)));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Google Translate endpoint URL of `_post`: the optional endpoint
    /// path segment and the api key as the `key` query parameter.
    #[test]
    fn post_url_shape() {
        let api_key = "KEY";
        assert_eq!(
            format!("https://translation.googleapis.com/language/translate/v2/detect?key={api_key}"),
            "https://translation.googleapis.com/language/translate/v2/detect?key=KEY"
        );
        assert_eq!(
            format!("https://translation.googleapis.com/language/translate/v2/?key={api_key}"),
            "https://translation.googleapis.com/language/translate/v2/?key=KEY"
        );
    }

    /// The response navigation of `_detect_source_lang` /
    /// `_get_translation`: `data.detections[0][0].language` and
    /// `data.translations[0].translatedText`, a `KeyError` on other shapes.
    #[test]
    fn api_response_navigation() {
        let detections = v!({
            "data": v!({"detections": v!([v!([v!({"language": "en", "isReliable": false})])])}),
        });
        let language = detections
            .get("data")
            .and_then(|data| data.get("detections"))
            .and_then(|d| d.idx(0))
            .and_then(|first| first.idx(0))
            .and_then(|second| second.get("language"))
            .and_then(Value::as_str)
            .map(str::to_string);
        assert_eq!(language, Some("en".to_string()));

        let translations = v!({
            "data": v!({"translations": v!([v!({"translatedText": "Bonjour", "detectedSourceLanguage": "en"})])}),
        });
        let translated = translations
            .get("data")
            .and_then(|data| data.get("translations"))
            .and_then(|t| t.idx(0))
            .and_then(|first| first.get("translatedText"))
            .and_then(Value::as_str)
            .map(str::to_string);
        assert_eq!(translated, Some("Bonjour".to_string()));

        // a missing key is the KeyError of the Python navigation
        assert!(v!({}).get("data").is_none());
    }

    /// The `except requests.exceptions.RequestException` of `translate`
    /// catches the tagged network errors, not the JSON navigation ones.
    #[test]
    fn request_exception_matching() {
        assert!(is_request_exception(&OdooError::internal(
            "RequestException: error sending request"
        )));
        assert!(!is_request_exception(&OdooError::internal(
            "KeyError in the translate API response (detections)"
        )));
        assert!(!is_request_exception(&OdooError::user("nope")));
    }
}
