use std::path::Path;
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{header, Request};
use axum::Router;
use oprs_application::{AuthService, StatusService};
use oprs_domain::Entitlements;
use oprs_store::PgStatusRepository;
use oprs_web::{build_router, AppState, WebConfig};
use serde_json::Value;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

fn database_url() -> String {
    if let Ok(value) = std::env::var("OPRS_TEST_DATABASE_LOGIN") {
        return value;
    }
    "postgres://rust_app:RustApp_2026_rw!@db:5432/oprs_fixture_login".to_string()
}

async fn router() -> Router {
    let url = database_url();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap_or_else(|error| panic!("connect {url} failed: {error}"));
    let repo = PgStatusRepository::new(pool);
    let service = Arc::new(StatusService::new(
        repo.clone(),
        Entitlements {
            readonly_work_packages: false,
        },
    ));
    let auth = Arc::new(AuthService::new(repo, None));
    let config = WebConfig {
        url_root: String::new(),
        host_name: "localhost:18081".to_string(),
        https: false,
        login_required: true,
        default_language: "en".to_string(),
        enable_test_identity: false,
    };
    build_router(AppState {
        service,
        auth,
        config: Arc::new(config),
    })
}

struct HttpResponse {
    status: u16,
    headers: axum::http::HeaderMap,
    body: String,
}

async fn send(router: &Router, request: Request<Body>) -> HttpResponse {
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body bytes");
    HttpResponse {
        status,
        headers,
        body: String::from_utf8(body.to_vec()).expect("utf8 body"),
    }
}

async fn get(router: &Router, path: &str, cookie: Option<&str>) -> HttpResponse {
    let mut builder = Request::builder().method("GET").uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    send(router, builder.body(Body::empty()).expect("request")).await
}

async fn post_login(router: &Router, form: &str, cookie: Option<&str>) -> HttpResponse {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    send(
        router,
        builder.body(Body::from(form.to_string())).expect("request"),
    )
    .await
}

fn extract_hidden_token(html: &str) -> String {
    let marker = "name=\"authenticity_token\" value=\"";
    let start = html
        .find(marker)
        .unwrap_or_else(|| panic!("csrf input not found in {} chars", html.len()))
        + marker.len();
    let end = html[start..].find('"').expect("csrf closing quote") + start;
    html[start..end].to_string()
}

fn find_set_cookie<'a>(headers: &'a axum::http::HeaderMap, name: &str) -> Option<&'a str> {
    let prefix = format!("{name}=");
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&prefix))
}

fn cookie_pair(set_cookie: &str) -> String {
    set_cookie
        .split(';')
        .next()
        .unwrap_or(set_cookie)
        .to_string()
}

fn recorded_body(record_dir: &str, name: &str) -> String {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("evidence")
        .join("T03")
        .join("reference")
        .join(record_dir)
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&base)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", base.display()));
    let value: Value = serde_json::from_str(&text).expect("recorded json");
    value["raw_body"].as_str().expect("raw_body").to_string()
}

#[tokio::test]
async fn t03_login_form_creates_rails_compatible_session_and_logout_revokes_it() {
    let router = router().await;
    let page = get(&router, "/login", None).await;
    assert_eq!(page.status, 200);
    assert_eq!(
        page.headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/html; charset=utf-8")
    );
    let csrf = extract_hidden_token(&page.body);
    let csrf_cookie = find_set_cookie(&page.headers, "_open_project_session_csrf")
        .expect("csrf cookie")
        .to_string();
    assert_eq!(
        cookie_pair(&csrf_cookie),
        format!("_open_project_session_csrf={csrf}")
    );

    let form = format!(
        "authenticity_token={}&username=ref_member&password=RefPass_member_2026!&login=Sign+in",
        csrf
    );
    let login = post_login(&router, &form, Some(&cookie_pair(&csrf_cookie))).await;
    assert_eq!(login.status, 302, "login failed: {}", login.body);
    assert_eq!(
        login
            .headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some("/")
    );
    let session_set_cookie = find_set_cookie(&login.headers, "_open_project_session")
        .expect("session cookie")
        .to_string();
    let session_pair = cookie_pair(&session_set_cookie);
    let cookie_value = session_pair
        .strip_prefix("_open_project_session=")
        .expect("session value");
    assert_eq!(cookie_value.len(), 32);
    assert!(cookie_value.chars().all(|ch| ch.is_ascii_hexdigit()));

    let list = get(&router, "/api/v3/statuses", Some(&session_pair)).await;
    assert_eq!(list.status, 200);
    assert_eq!(
        list.body,
        recorded_body("auth_pre_run1", "S04_valid_member_bearer")
    );

    let home = get(&router, "/", Some(&session_pair)).await;
    assert_eq!(home.status, 200);
    assert!(home.body.contains("Signed in as ref_member"));
    assert!(home.body.contains("Sign out"));

    let logout = get(&router, "/logout", Some(&session_pair)).await;
    assert_eq!(logout.status, 302);
    assert_eq!(
        logout
            .headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some("/login")
    );
    assert!(logout
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| value.starts_with("_open_project_session=;")));

    let after_logout = get(&router, "/api/v3/statuses", Some(&session_pair)).await;
    assert_eq!(after_logout.status, 401);
    assert_eq!(
        after_logout.body,
        recorded_body("session_pre_run1", "S04_session_unknown_cookie_list")
    );

    let anonymous_home = get(&router, "/", None).await;
    assert_eq!(anonymous_home.status, 302);
    assert_eq!(
        anonymous_home
            .headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some("/login")
    );
}

#[tokio::test]
async fn t03_login_rejects_bad_credentials_csrf_and_forced_password_change() {
    let router = router().await;
    let page = get(&router, "/login", None).await;
    let csrf = extract_hidden_token(&page.body);
    let csrf_cookie = cookie_pair(
        find_set_cookie(&page.headers, "_open_project_session_csrf").expect("csrf cookie"),
    );

    let wrong = post_login(
        &router,
        &format!("authenticity_token={csrf}&username=ref_member&password=wrong-password"),
        Some(&csrf_cookie),
    )
    .await;
    assert_eq!(wrong.status, 422);
    assert!(wrong.body.contains("Invalid user name or password."));

    let no_csrf = post_login(
        &router,
        "username=ref_member&password=RefPass_member_2026!",
        Some(&csrf_cookie),
    )
    .await;
    assert_eq!(no_csrf.status, 422);
    assert!(no_csrf.body.contains("Invalid authenticity token."));

    let mismatch = post_login(
        &router,
        "authenticity_token=wrong&username=ref_member&password=RefPass_member_2026!",
        Some(&csrf_cookie),
    )
    .await;
    assert_eq!(mismatch.status, 422);
    assert!(mismatch.body.contains("Invalid authenticity token."));

    let forced = post_login(
        &router,
        &format!("authenticity_token={csrf}&username=admin&password=RefAdmin_2026!Pass"),
        Some(&csrf_cookie),
    )
    .await;
    assert_eq!(forced.status, 422);
    assert!(forced.body.contains("A new password is required."));
    assert!(find_set_cookie(&forced.headers, "_open_project_session").is_none());
}
