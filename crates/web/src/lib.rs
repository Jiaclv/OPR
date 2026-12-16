//! HTTP surface compatible with OpenProject API v3 (HAL+JSON).

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use base64::Engine;
use oprs_application::{AuthService, SessionAuthOutcome, StatusService, TokenAuthOutcome};
use oprs_domain::{ApiError, ApiErrorKind, StatusView, UserRecord};
use oprs_store::PgStatusRepository;
use serde::Serialize;

pub const HAL_CONTENT_TYPE: &str = "application/hal+json; charset=utf-8";
pub const SUCCESS_CACHE_CONTROL: &str = "max-age=0, private, must-revalidate";
pub const ERROR_CACHE_CONTROL: &str = "no-cache";
const VARY_VALUE: &str = "Accept-Encoding, Origin";
const SERVICE_DESC_LINK: &str = "</api/v3/openapi.json>; rel=\"service-desc\"";
const BASELINE_CSP: &str = "default-src 'self' https://*.chargebee.com https://openproject-docs.s3.eu-central-1.amazonaws.com; base-uri 'self'; font-src 'self' https://*.chargebee.com data:; form-action 'self' https://*.chargebee.com https://openproject-docs.s3.eu-central-1.amazonaws.com; frame-src https://releases.openproject.com/v1/check.svg https://*.chargebee.com 'self'; frame-ancestors 'self'; img-src 'self' * data: blob:; manifest-src 'self'; worker-src 'self'; script-src 'self' https://*.chargebee.com js.chargebee.com; script-src-attr 'none'; style-src 'self' https://*.chargebee.com 'unsafe-inline'; object-src https://releases.openproject.com/v1/check.svg; connect-src 'self' https://*.chargebee.com https://start.openproject.com; media-src 'self' https://*.chargebee.com https://openproject-docs.s3.eu-central-1.amazonaws.com";

#[derive(Debug, Clone)]
pub struct WebConfig {
    /// OpenProject relative URL root, normalized to "" or "/prefix" (no trailing slash).
    pub url_root: String,
    /// Value of the host header used to build absolute OAuth metadata URLs.
    pub host_name: String,
    pub https: bool,
    pub login_required: bool,
    /// Default interface language from OPENPROJECT_DEFAULT__LANGUAGE.
    pub default_language: String,
    /// T02-only harness identity header. Disabled by default.
    pub enable_test_identity: bool,
}

impl WebConfig {
    pub fn api_v3_root(&self) -> String {
        format!("{}/api/v3", self.url_root)
    }

    pub fn base_url(&self) -> String {
        format!(
            "{}://{}{}",
            if self.https { "https" } else { "http" },
            self.host_name,
            self.url_root
        )
    }

    pub fn normalize_url_root(raw: &str) -> String {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "/" {
            String::new()
        } else if trimmed.starts_with('/') {
            trimmed.to_string()
        } else {
            format!("/{trimmed}")
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<StatusService<PgStatusRepository>>,
    pub auth: Arc<AuthService<PgStatusRepository>>,
    pub config: Arc<WebConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthFailure {
    Basic,
    Bearer { description: Option<&'static str> },
}

enum ResolvedAuth {
    User(UserRecord),
    Missing,
    Invalid(AuthFailure),
    SessionExpired,
    SessionNotFound,
    Error,
}

#[derive(Debug, Serialize)]
struct HalLink {
    href: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Debug, Serialize)]
struct StatusLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct StatusHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    category: Option<String>,
    #[serde(rename = "isClosed")]
    is_closed: bool,
    color: Option<String>,
    #[serde(rename = "isDefault")]
    is_default: bool,
    #[serde(rename = "isReadonly")]
    is_readonly: Option<bool>,
    #[serde(rename = "excludedFromTotals")]
    excluded_from_totals: bool,
    #[serde(rename = "defaultDoneRatio")]
    default_done_ratio: i32,
    position: Option<i32>,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

impl StatusHal {
    fn from_view(view: StatusView, api_root: &str) -> Self {
        let href = format!("{api_root}/statuses/{}", view.id);
        Self {
            type_: "Status",
            id: view.id,
            name: view.name.clone(),
            category: view.category,
            is_closed: view.is_closed,
            color: view.color,
            is_default: view.is_default,
            is_readonly: view.is_readonly,
            excluded_from_totals: view.excluded_from_totals,
            default_done_ratio: view.default_done_ratio,
            position: view.position,
            links: StatusLinks {
                self_link: HalLink {
                    href,
                    title: Some(view.name),
                },
            },
        }
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedStatuses {
    elements: Vec<StatusHal>,
}

#[derive(Debug, Serialize)]
struct CollectionLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct StatusCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedStatuses,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct ErrorHal<'a> {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "errorIdentifier")]
    error_identifier: &'a str,
    message: &'a str,
}

fn accepted_locales(headers: &HeaderMap) -> Vec<String> {
    let Some(raw) = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
    else {
        return Vec::new();
    };
    let mut items: Vec<(String, f32, usize)> = Vec::new();
    for (index, part) in raw.split(',').enumerate() {
        let mut segments = part.trim().split(';');
        let tag = segments.next().unwrap_or("").trim();
        if tag.is_empty() {
            continue;
        }
        let mut quality = 1.0f32;
        for segment in segments {
            let segment = segment.trim();
            if let Some(value) = segment.strip_prefix("q=") {
                if let Ok(parsed) = value.trim().parse::<f32>() {
                    quality = parsed;
                }
            }
        }
        items.push((tag.to_string(), quality, index));
    }
    items.sort_by(|left, right| {
        right
            .1
            .partial_cmp(&left.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left.2.cmp(&right.2))
    });
    items.into_iter().map(|(tag, _, _)| tag).collect()
}

fn normalize_locale(tag: &str) -> Option<&'static str> {
    let lowered = tag.trim().to_ascii_lowercase();
    if lowered == "en" || lowered.starts_with("en-") {
        Some("en")
    } else if lowered == "de" || lowered.starts_with("de-") {
        Some("de")
    } else if lowered == "zh" || lowered.starts_with("zh-") {
        Some("zh-CN")
    } else {
        None
    }
}

fn resolve_locale(user: Option<&UserRecord>, headers: &HeaderMap, config: &WebConfig) -> String {
    if let Some(user) = user {
        if user.logged_in() {
            if let Some(language) = user
                .language
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                // User preference has priority even when outside the embedded catalog.
                return normalize_locale(language)
                    .map(str::to_string)
                    .unwrap_or_else(|| language.trim().to_string());
            }
        }
    }
    if let Some(tag) = accepted_locales(headers).into_iter().next() {
        return normalize_locale(&tag)
            .map(str::to_string)
            .unwrap_or(tag.trim().to_string());
    }
    normalize_locale(&config.default_language)
        .unwrap_or("en")
        .to_string()
}

fn with_common_headers(
    mut builder: axum::http::response::Builder,
    cache_control: &'static str,
    include_service_desc: bool,
) -> axum::http::response::Builder {
    builder = builder
        .header(header::CONTENT_TYPE, HAL_CONTENT_TYPE)
        .header(header::CACHE_CONTROL, cache_control)
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .header("content-security-policy", BASELINE_CSP);
    if include_service_desc {
        builder = builder.header(header::LINK, SERVICE_DESC_LINK);
    }
    builder
}

fn json_response<T: Serialize>(
    status: StatusCode,
    payload: &T,
    cache_control: &'static str,
) -> Response {
    let body = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    let builder = with_common_headers(Response::builder().status(status), cache_control, true);
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn error_response(
    config: &WebConfig,
    error: &ApiError,
    locale: &str,
    invalid_auth: Option<AuthFailure>,
) -> Response {
    let status =
        StatusCode::from_u16(error.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let payload = ErrorHal {
        type_: "Error",
        error_identifier: error.identifier(),
        message: error.localized_message(locale),
    };
    let body = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    let include_service_desc = error.kind() != ApiErrorKind::InvalidCredentials;
    let mut builder = with_common_headers(
        Response::builder().status(status),
        ERROR_CACHE_CONTROL,
        include_service_desc,
    );
    match error.kind() {
        ApiErrorKind::Unauthenticated => {
            let value = format!(
                "Bearer realm=\"OpenProject API\", resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"api_v3\"",
                config.base_url()
            );
            if let Ok(header_value) = HeaderValue::from_str(&value) {
                builder = builder.header(header::WWW_AUTHENTICATE, header_value);
            }
        }
        ApiErrorKind::InvalidCredentials => match invalid_auth {
            Some(AuthFailure::Bearer { description }) => {
                let mut value = format!(
                    "Bearer realm=\"OpenProject API\", resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"api_v3\", error=\"invalid_token\"",
                    config.base_url()
                );
                if let Some(description) = description {
                    value.push_str(&format!(", error_description=\"{description}\""));
                }
                if let Ok(header_value) = HeaderValue::from_str(&value) {
                    builder = builder.header(header::WWW_AUTHENTICATE, header_value);
                }
            }
            _ => {
                builder =
                    builder.header(header::WWW_AUTHENTICATE, "Basic realm=\"OpenProject API\"");
            }
        },
        _ => {}
    }
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn session_expired_response(config: &WebConfig) -> Response {
    let mut builder = Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, ERROR_CACHE_CONTROL)
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .header("content-security-policy", BASELINE_CSP);
    let value = format!(
        "Bearer realm=\"OpenProject API\", resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"api_v3\"",
        config.base_url()
    );
    if let Ok(header_value) = HeaderValue::from_str(&value) {
        builder = builder.header(header::WWW_AUTHENTICATE, header_value);
    }
    builder
        .body(Body::from("unauthorized"))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn resolve_auth(headers: &HeaderMap, state: &AppState) -> ResolvedAuth {
    if let Some(value) = headers.get("x-oprs-test-user") {
        if state.config.enable_test_identity {
            let Ok(login) = value.to_str() else {
                return ResolvedAuth::Invalid(AuthFailure::Basic);
            };
            return match state.service.user_by_login(login).await {
                Ok(Some(user)) => ResolvedAuth::User(user),
                Ok(None) => ResolvedAuth::Invalid(AuthFailure::Basic),
                Err(_) => ResolvedAuth::Error,
            };
        }
    }

    if let Some(value) = headers.get(header::AUTHORIZATION) {
        let Ok(raw) = value.to_str() else {
            return ResolvedAuth::Missing;
        };
        let Some((scheme, rest)) = raw.trim().split_once(' ') else {
            return ResolvedAuth::Missing;
        };
        match scheme.to_ascii_lowercase().as_str() {
            "basic" => {
                let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(rest.trim())
                else {
                    return ResolvedAuth::Missing;
                };
                let Ok(pair) = String::from_utf8(decoded) else {
                    return ResolvedAuth::Missing;
                };
                let Some((username, token)) = pair.split_once(':') else {
                    return ResolvedAuth::Missing;
                };
                if username != "apikey" {
                    return ResolvedAuth::Invalid(AuthFailure::Basic);
                }
                match state.auth.authenticate_api_token(token).await {
                    Ok(TokenAuthOutcome::Authenticated(user)) => ResolvedAuth::User(user),
                    Ok(_) => ResolvedAuth::Invalid(AuthFailure::Basic),
                    Err(_) => ResolvedAuth::Error,
                }
            }
            "bearer" => {
                let token = rest.trim();
                if token.is_empty() {
                    return ResolvedAuth::Missing;
                }
                match state.auth.authenticate_api_token(token).await {
                    Ok(TokenAuthOutcome::Authenticated(user)) => ResolvedAuth::User(user),
                    Ok(TokenAuthOutcome::UnknownUser) => {
                        ResolvedAuth::Invalid(AuthFailure::Bearer {
                            description: Some("The user identified by the token is not known"),
                        })
                    }
                    Ok(TokenAuthOutcome::InactiveUser) => {
                        ResolvedAuth::Invalid(AuthFailure::Bearer {
                            description: Some("The user account is locked"),
                        })
                    }
                    Ok(TokenAuthOutcome::InvalidToken) => {
                        ResolvedAuth::Invalid(AuthFailure::Bearer { description: None })
                    }
                    Err(_) => ResolvedAuth::Error,
                }
            }
            _ => ResolvedAuth::Missing,
        }
    } else {
        let cookie_header = headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok());
        match state.auth.authenticate_session_cookie(cookie_header).await {
            Ok(SessionAuthOutcome::Authenticated(user)) => ResolvedAuth::User(user),
            Ok(SessionAuthOutcome::Expired) => ResolvedAuth::SessionExpired,
            Ok(SessionAuthOutcome::UnknownUser) => ResolvedAuth::SessionNotFound,
            Ok(SessionAuthOutcome::Missing) => {
                if state.config.login_required {
                    ResolvedAuth::Missing
                } else {
                    match state.service.anonymous_user().await {
                        Ok(Some(user)) => ResolvedAuth::User(user),
                        _ => ResolvedAuth::Missing,
                    }
                }
            }
            Err(_) => ResolvedAuth::Error,
        }
    }
}

async fn list_statuses(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => user,
        ResolvedAuth::Missing => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::unauthenticated(), &locale, None);
        }
        ResolvedAuth::Invalid(scheme) => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(
                &state.config,
                &ApiError::invalid_credentials(),
                &locale,
                Some(scheme),
            );
        }
        ResolvedAuth::SessionExpired => {
            return session_expired_response(&state.config);
        }
        ResolvedAuth::SessionNotFound => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::not_found(), &locale, None);
        }
        ResolvedAuth::Error => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);

    match state.service.list_statuses(&user).await {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<StatusHal> = views
                .into_iter()
                .map(|view| StatusHal::from_view(view, &api_root))
                .collect();
            let total = elements.len();
            let payload = StatusCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedStatuses { elements },
                links: CollectionLinks {
                    self_link: HalLink {
                        href: format!("{api_root}/statuses"),
                        title: None,
                    },
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn get_status(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => user,
        ResolvedAuth::Missing => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::unauthenticated(), &locale, None);
        }
        ResolvedAuth::Invalid(scheme) => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(
                &state.config,
                &ApiError::invalid_credentials(),
                &locale,
                Some(scheme),
            );
        }
        ResolvedAuth::SessionExpired => {
            return session_expired_response(&state.config);
        }
        ResolvedAuth::SessionNotFound => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::not_found(), &locale, None);
        }
        ResolvedAuth::Error => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);

    let Ok(id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };

    match state.service.get_status(&user, id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let payload = StatusHal::from_view(view, &api_root);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn fallback(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let locale = resolve_locale(None, &headers, &state.config);
    match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => {
            let locale = resolve_locale(Some(&user), &headers, &state.config);
            error_response(&state.config, &ApiError::not_found(), &locale, None)
        }
        ResolvedAuth::Missing => {
            error_response(&state.config, &ApiError::unauthenticated(), &locale, None)
        }
        ResolvedAuth::Invalid(scheme) => error_response(
            &state.config,
            &ApiError::invalid_credentials(),
            &locale,
            Some(scheme),
        ),
        ResolvedAuth::SessionExpired => session_expired_response(&state.config),
        ResolvedAuth::SessionNotFound => {
            error_response(&state.config, &ApiError::not_found(), &locale, None)
        }
        ResolvedAuth::Error => error_response(&state.config, &ApiError::internal(), &locale, None),
    }
}

pub fn build_router(state: AppState) -> Router {
    let api_root = state.config.url_root.clone();
    let collection_path = format!("{api_root}/api/v3/statuses");
    let detail_path = format!("{api_root}/api/v3/statuses/{{id}}");
    Router::new()
        .route(&collection_path, get(list_statuses))
        .route(&detail_path, get(get_status))
        .fallback(fallback)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_relative_url_root() {
        assert_eq!(WebConfig::normalize_url_root(""), "");
        assert_eq!(WebConfig::normalize_url_root("/"), "");
        assert_eq!(WebConfig::normalize_url_root("opref/"), "/opref");
        assert_eq!(WebConfig::normalize_url_root("/opref/"), "/opref");
    }

    #[test]
    fn builds_prefixed_api_root_and_base_url() {
        let config = WebConfig {
            url_root: "/opref".into(),
            host_name: "example.test".into(),
            https: false,
            login_required: true,
            default_language: "en".into(),
            enable_test_identity: false,
        };
        assert_eq!(config.api_v3_root(), "/opref/api/v3");
        assert_eq!(config.base_url(), "http://example.test/opref");
    }

    #[test]
    fn resolves_locale_from_user_then_header_then_default() {
        let config = WebConfig {
            url_root: String::new(),
            host_name: "localhost".into(),
            https: false,
            login_required: true,
            default_language: "en".into(),
            enable_test_identity: false,
        };
        let user = UserRecord {
            id: 1,
            login: Some("u".into()),
            user_type: Some("User".into()),
            admin: false,
            status: 1,
            language: Some("de".into()),
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_LANGUAGE, HeaderValue::from_static("zh-CN"));
        assert_eq!(resolve_locale(Some(&user), &headers, &config), "de");
        assert_eq!(resolve_locale(None, &headers, &config), "zh-CN");
        let empty = HeaderMap::new();
        assert_eq!(resolve_locale(None, &empty, &config), "en");
    }
}
