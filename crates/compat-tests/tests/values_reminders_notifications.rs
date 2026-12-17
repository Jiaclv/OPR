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
async fn t04_value_schemas_and_reminders() {
    let router = router().await;
    for name in [
        "val_start_admin",
        "val_due_admin",
        "val_date_admin",
        "val_note_admin",
        "val_start_member",
        "val_due_outsider",
        "val_foo_admin",
        "val_upper_admin",
        "val_underscore_admin",
        "val_anonymous",
        "val_invalid_token",
        "val_session_member",
        "val_session_expired",
        "rem_admin",
        "rem_member",
        "rem_share",
        "rem_outsider",
        "rem_page_params",
        "rem_filters",
        "rem_anonymous",
        "rem_invalid_token",
        "rem_session_member",
        "rem_session_expired",
    ] {
        assert_case(&router, "values_reminders_notifications_run1", name).await;
    }
}

#[tokio::test]
async fn t04_notifications_and_recording_consistency() {
    let router = router().await;
    for name in [
        "notif_admin",
        "notif_member",
        "notif_share",
        "notif_outsider",
        "notif_page",
        "notif_ps_neg",
        "notif_ps_0",
        "notif_ps_abc",
        "notif_offset_0",
        "notif_offset_abc",
        "notif_filters_empty",
        "notif_filters_badjson",
        "notif_filters_emptyval",
        "notif_filters_unknown",
        "notif_sort_id",
        "notif_sort_read",
        "notif_sort_empty",
        "notif_sort_bad",
        "notif_sort_foo",
        "notif_sort_baddir",
        "notif_anonymous",
        "notif_invalid_token",
        "notif_session_member",
        "notif_session_expired",
        "notif_detail_admin",
        "notif_detail_member",
        "notif_detail_abc",
        "notif_detail_anonymous",
        "notif_detail_invalid_token",
        "notif_detail_session_member",
        "notif_detail_session_expired",
    ] {
        assert_case(&router, "values_reminders_notifications_run1", name).await;
    }

    let run1 = load_all_cases("values_reminders_notifications_run1");
    let run2 = load_all_cases("values_reminders_notifications_run2");
    assert_eq!(run1.len(), 54);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
