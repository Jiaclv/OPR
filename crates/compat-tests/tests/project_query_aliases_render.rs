use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::Request;
use axum::Router;
use oprs_application::{AuthService, StatusService};
use oprs_domain::Entitlements;
use oprs_store::PgStatusRepository;
use oprs_web::{build_router, AppState, WebConfig};
use serde::Deserialize;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

#[derive(Debug, Deserialize)]
struct RecordedCase {
    case: String,
    method: String,
    path: String,
    #[serde(default)]
    extra_headers: BTreeMap<String, String>,
    status: u16,
    headers: BTreeMap<String, String>,
    raw_body: String,
    #[serde(default)]
    request_body: Option<String>,
}

fn database_url() -> String {
    if let Ok(value) = std::env::var("OPRS_TEST_DATABASE_T04") {
        return value.trim().to_string();
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(".data")
        .join("fixture_database_url");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", path.display()))
        .trim()
        .to_string()
}

fn reference_dir(record_dir: &str) -> PathBuf {
    let base = if let Ok(value) = std::env::var("OPRS_COMPAT_REFERENCE_ROOT") {
        PathBuf::from(value).join("T04").join("reference")
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("evidence")
            .join("T04")
            .join("reference")
    };
    base.join(record_dir)
}

async fn router() -> Router {
    let url = database_url();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap_or_else(|error| panic!("connect fixture database failed: {error}"));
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

fn load_case(record_dir: &str, name: &str) -> RecordedCase {
    let path = reference_dir(record_dir).join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("parse {} failed: {error}", path.display()))
}

fn manifest_case_names(record_dir: &str) -> Vec<String> {
    let manifest_path = reference_dir(record_dir).join("manifest.json");
    let text = std::fs::read_to_string(&manifest_path)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", manifest_path.display()));
    let manifest: serde_json::Value = serde_json::from_str(&text).expect("manifest json");
    manifest["cases"]
        .as_array()
        .expect("manifest cases")
        .iter()
        .map(|entry| entry["case"].as_str().expect("case name").to_string())
        .collect()
}

fn load_all_cases(record_dir: &str) -> Vec<RecordedCase> {
    manifest_case_names(record_dir)
        .iter()
        .map(|name| load_case(record_dir, name))
        .collect()
}

async fn assert_case(router: &Router, record_dir: &str, name: &str) -> RecordedCase {
    let case = load_case(record_dir, name);
    assert!(case.method == "GET" || case.method == "POST");
    let mut builder = Request::builder()
        .method(case.method.as_str())
        .uri(case.path.as_str());
    for (key, value) in &case.extra_headers {
        builder = builder.header(key.as_str(), value.as_str());
    }
    let request_body = case.request_body.clone().unwrap_or_default().into_bytes();
    let response = router
        .clone()
        .oneshot(builder.body(Body::from(request_body)).expect("request"))
        .await
        .expect("response");
    assert_eq!(
        response.status().as_u16(),
        case.status,
        "{}: status mismatch",
        case.case
    );
    let headers = response.headers().clone();
    for (key, expected) in &case.headers {
        if key == "csp_present" {
            assert_eq!(
                if headers.contains_key("content-security-policy") {
                    "yes"
                } else {
                    "no"
                },
                expected.as_str(),
                "{}: csp presence mismatch",
                case.case
            );
            continue;
        }
        let actual = headers
            .get(key)
            .unwrap_or_else(|| panic!("{}: missing header {key}", case.case))
            .to_str()
            .expect("header str");
        assert_eq!(
            actual,
            expected.as_str(),
            "{}: header {key} mismatch",
            case.case
        );
    }
    if !case.headers.contains_key("link") {
        assert!(
            headers.get("link").is_none(),
            "{}: unexpected link header {:?}",
            case.case,
            headers.get("link")
        );
    }
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body bytes");
    let body = String::from_utf8(body.to_vec()).expect("utf8 body");
    if body != case.raw_body {
        let pos = body
            .bytes()
            .zip(case.raw_body.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| body.len().min(case.raw_body.len()));
        let start = pos.saturating_sub(160);
        let actual_end = (pos + 500).min(body.len());
        let expected_end = (pos + 500).min(case.raw_body.len());
        panic!(
            "{}: body mismatch at byte {pos} (actual len {}, expected len {})\nactual:   {}\nexpected: {}",
            case.case,
            body.len(),
            case.raw_body.len(),
            String::from_utf8_lossy(&body.as_bytes()[start..actual_end]),
            String::from_utf8_lossy(&case.raw_body.as_bytes()[start..expected_end]),
        );
    }
    case
}

#[tokio::test]
async fn t04_project_query_aliases_render_cases() {
    let router = router().await;
    let names = manifest_case_names("project_query_aliases_render_run1");
    assert_eq!(names.len(), 52);
    for name in &names {
        assert_case(&router, "project_query_aliases_render_run1", name).await;
    }
}

#[tokio::test]
async fn t04_project_query_aliases_render_recording_consistency() {
    let run1 = load_all_cases("project_query_aliases_render_run1");
    let run2 = load_all_cases("project_query_aliases_render_run2");
    assert_eq!(run1.len(), 52);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.headers, b.headers);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
