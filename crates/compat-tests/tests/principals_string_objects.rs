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
async fn t04_principals_collection_visibility_pagination_sort_and_errors() {
    let router = router().await;
    for name in [
        "principals_admin_default",
        "principals_member_default",
        "principals_share_default",
        "principals_outsider_default",
        "principals_anonymous",
        "principals_invalid",
        "principals_session_member",
        "principals_session_expired",
        "principals_page2_size5",
        "principals_filters_empty",
        "principals_filter_unknown",
        "principals_filters_malformed",
        "principals_sort_id_asc",
        "principals_sort_name_asc",
        "principals_sort_name_desc",
        "principals_sort_malformed",
        "principals_sort_unknown",
    ] {
        assert_case(&router, "principals_so_run1", name).await;
    }
}

#[tokio::test]
async fn t04_principal_detail_visibility_and_errors() {
    let router = router().await;
    for name in [
        "principal_admin_5",
        "principal_member_5",
        "principal_admin_4",
        "principal_member_6",
        "principal_outsider_4",
        "principal_outsider_7",
        "principal_admin_999",
        "principal_admin_abc",
        "principal_anonymous_5",
        "principal_invalid_5",
        "principal_session_member_5",
        "principal_session_expired_5",
    ] {
        assert_case(&router, "principals_so_run1", name).await;
    }
}

#[tokio::test]
async fn t04_string_objects_gone_bad_request_and_auth() {
    let router = router().await;
    for name in [
        "string_objects_value",
        "string_objects_missing",
        "string_objects_anonymous",
        "string_objects_invalid",
        "string_objects_session_member",
        "string_objects_session_expired",
    ] {
        assert_case(&router, "principals_so_run1", name).await;
    }

    let run1 = load_all_cases("principals_so_run1");
    let run2 = load_all_cases("principals_so_run2");
    assert_eq!(run1.len(), 35);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
