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
}

fn database_url() -> String {
    if let Ok(value) = std::env::var("OPRS_TEST_DATABASE_T04") {
        return value;
    }
    "postgres://rust_reader:RustReader_2026_ro!@db:5432/oprs_fixture_t04".to_string()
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

fn load_case(record_dir: &str, name: &str) -> RecordedCase {
    let path = reference_dir(record_dir).join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("parse {} failed: {error}", path.display()))
}

fn load_all_cases(record_dir: &str) -> Vec<RecordedCase> {
    let manifest_path = reference_dir(record_dir).join("manifest.json");
    let text = std::fs::read_to_string(&manifest_path)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", manifest_path.display()));
    let manifest: serde_json::Value = serde_json::from_str(&text).expect("manifest json");
    manifest["cases"]
        .as_array()
        .expect("manifest cases")
        .iter()
        .map(|entry| load_case(record_dir, entry["case"].as_str().expect("case name")))
        .collect()
}

async fn assert_case(router: &Router, record_dir: &str, name: &str) -> RecordedCase {
    let case = load_case(record_dir, name);
    assert_eq!(case.method, "GET");
    let mut builder = Request::builder().method("GET").uri(case.path.as_str());
    for (key, value) in &case.extra_headers {
        builder = builder.header(key.as_str(), value.as_str());
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::empty()).expect("request"))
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
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body bytes");
    let body = String::from_utf8(body.to_vec()).expect("utf8 body");
    assert_eq!(body, case.raw_body, "{}: body mismatch", case.case);
    case
}

#[tokio::test]
async fn t04_users_collection_pagination_filters_and_errors() {
    let router = router().await;
    for name in [
        "users_list_admin_default",
        "users_list_admin_page2_size5",
        "users_list_admin_offset0_size3",
        "users_list_admin_offset_abc",
        "users_list_admin_size0",
        "users_list_admin_size_neg1",
        "users_list_admin_size_abc",
        "users_list_admin_filters_empty",
        "users_list_admin_filter_status_eq",
        "users_list_admin_filter_status_not",
        "users_list_admin_filter_login_contains",
        "users_list_admin_filter_login_eq",
        "users_list_admin_filter_login_bad_op",
        "users_list_admin_filters_malformed",
        "users_list_admin_filters_unknown",
        "users_list_admin_sort_id_asc",
        "users_list_admin_sort_malformed",
        "users_list_admin_sort_unknown",
        "users_list_member_forbidden",
        "users_list_outsider_forbidden",
        "users_list_share_forbidden",
        "users_list_anonymous",
        "users_list_invalid_token",
        "users_list_session_member",
        "users_list_session_expired",
    ] {
        assert_case(&router, "lists_run1", name).await;
    }
}

#[tokio::test]
async fn t04_projects_collection_pagination_filters_and_errors() {
    let router = router().await;
    for name in [
        "projects_list_admin_default",
        "projects_list_member_default",
        "projects_list_share_default",
        "projects_list_outsider_default",
        "projects_list_admin_page2_size1",
        "projects_list_member_page2_size1",
        "projects_list_admin_filter_active",
        "projects_list_admin_filter_inactive",
        "projects_list_admin_filter_active_invalid",
        "projects_list_admin_filter_name_contains",
        "projects_list_admin_filter_name_equal",
        "projects_list_admin_filters_malformed",
        "projects_list_admin_filters_unknown",
        "projects_list_admin_sort_id_asc",
        "projects_list_admin_sort_malformed",
        "projects_list_admin_sort_unknown",
        "projects_list_anonymous",
        "projects_list_invalid_token",
        "projects_list_session_member",
        "projects_list_session_expired",
    ] {
        assert_case(&router, "lists_run1", name).await;
    }

    let run1 = load_all_cases("lists_run1");
    let run2 = load_all_cases("lists_run2");
    assert_eq!(run1.len(), 45);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
