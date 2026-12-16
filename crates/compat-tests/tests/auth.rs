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

fn database_url(phase: &str) -> String {
    let (env_key, default_db) = match phase {
        "pre" => ("OPRS_TEST_DATABASE_AUTH_PRE", "oprs_fixture_auth_pre"),
        "post" => ("OPRS_TEST_DATABASE_AUTH_POST", "oprs_fixture_auth_post"),
        "session_pre" => ("OPRS_TEST_DATABASE_SESSION_PRE", "oprs_fixture_session_pre"),
        "session_post" => (
            "OPRS_TEST_DATABASE_SESSION_POST",
            "oprs_fixture_session_post",
        ),
        other => panic!("unknown auth phase {other}"),
    };
    if let Ok(value) = std::env::var(env_key) {
        return value;
    }
    format!("postgres://rust_reader:RustReader_2026_ro!@db:5432/{default_db}")
}

fn reference_dir(record_dir: &str) -> PathBuf {
    let base = if let Ok(value) = std::env::var("OPRS_COMPAT_REFERENCE_ROOT") {
        PathBuf::from(value).join("T03").join("reference")
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("evidence")
            .join("T03")
            .join("reference")
    };
    base.join(record_dir)
}

async fn router_for(phase: &str) -> Router {
    let url = database_url(phase);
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

fn build_request(case: &RecordedCase) -> Request<Body> {
    assert_eq!(case.method, "GET");
    let mut builder = Request::builder().method("GET").uri(case.path.as_str());
    for (key, value) in &case.extra_headers {
        builder = builder.header(key.as_str(), value.as_str());
    }
    builder.body(Body::empty()).expect("request")
}

async fn assert_case(router: &Router, record_dir: &str, name: &str) -> RecordedCase {
    let case = load_case(record_dir, name);
    let response = router
        .clone()
        .oneshot(build_request(&case))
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

async fn assert_cases(router: &Router, phase: &str, record_dir: &str, names: &[&str]) {
    let _ = phase;
    for name in names {
        assert_case(router, record_dir, name).await;
    }
}

#[tokio::test]
async fn t03_s04_real_api_token_basic_and_bearer_authentication() {
    let router = router_for("pre").await;
    assert_cases(
        &router,
        "pre",
        "auth_pre_run1",
        &[
            "S04_valid_admin_basic",
            "S04_valid_admin_bearer",
            "S04_valid_member_basic",
            "S04_valid_member_bearer",
            "S04_valid_member_lowercase_bearer",
        ],
    )
    .await;
}

#[tokio::test]
async fn t03_s04_real_token_share_and_outsider_authorization() {
    let router = router_for("pre").await;
    assert_cases(
        &router,
        "pre",
        "auth_pre_run1",
        &["S04_valid_share_bearer", "S04_valid_outsider_bearer"],
    )
    .await;
}

#[tokio::test]
async fn t03_s04_invalid_credentials_malformed_locked_expired_deleted() {
    let router = router_for("pre").await;
    assert_cases(
        &router,
        "pre",
        "auth_pre_run1",
        &[
            "S04_basic_oauth2_prefix",
            "S04_basic_userpass",
            "S04_basic_invalid_token",
            "S04_bearer_invalid_token",
            "S04_bearer_empty",
            "S04_basic_malformed",
            "S04_digest_scheme",
            "S04_anonymous_no_header",
            "S04_locked_bearer",
            "S04_locked_basic",
            "S04_expired_bearer",
            "S04_expired_basic",
            "S04_deleted_bearer",
            "S04_deleted_basic",
        ],
    )
    .await;
}

#[tokio::test]
async fn t03_s04_token_revocation_and_membership_removal() {
    let pre_router = router_for("pre").await;
    for name in [
        "S04_revoke_before_bearer",
        "S04_unshare_before_bearer",
        "S04_revoke_pre_control_bearer",
        "S04_unshare_pre_control_bearer",
    ] {
        assert_case(&pre_router, "auth_pre_run1", name).await;
    }

    let post_router = router_for("post").await;
    for name in [
        "S04_revoked_token_basic",
        "S04_revoked_token_bearer",
        "S04_revoked_token_detail",
        "S04_revoked_membership_bearer",
        "S04_revoke_pre_control_post_bearer",
        "S04_unshare_pre_control_post_bearer",
        "S04_valid_member_post_bearer",
        "S04_unshare_pre_control_detail",
    ] {
        assert_case(&post_router, "auth_post_run1", name).await;
    }

    for (left_dir, right_dir) in [
        ("auth_pre_run1", "auth_pre_run2"),
        ("auth_post_run1", "auth_post_run2"),
    ] {
        let left = load_all_cases(left_dir);
        let right = load_all_cases(right_dir);
        assert_eq!(left.len(), right.len());
        for (a, b) in left.iter().zip(right.iter()) {
            assert_eq!(a.case, b.case);
            assert_eq!(a.status, b.status);
            assert_eq!(a.raw_body, b.raw_body);
        }
    }
}

#[tokio::test]
async fn t03_s04_rails_session_cookie_authentication() {
    let router = router_for("session_pre").await;
    for name in [
        "S04_session_valid_member_list",
        "S04_session_valid_member_detail",
        "S04_session_valid_member_multi_cookie",
        "S04_session_valid_share_list",
        "S04_session_valid_outsider_list",
        "S04_session_valid_locked_list",
        "S04_session_valid_deleted_list",
    ] {
        assert_case(&router, "session_pre_run1", name).await;
    }
}

#[tokio::test]
async fn t03_s04_rails_session_expiry_revocation_and_unknown_cookie() {
    let pre_router = router_for("session_pre").await;
    for name in [
        "S04_session_expired_member_list",
        "S04_session_unknown_cookie_list",
        "S04_session_revoke_before_list",
        "S04_session_valid_member_second_list",
    ] {
        assert_case(&pre_router, "session_pre_run1", name).await;
    }

    let post_router = router_for("session_post").await;
    for name in [
        "S04_session_revoked_cookie_list",
        "S04_session_valid_member_post_list",
        "S04_session_expired_post_list",
    ] {
        assert_case(&post_router, "session_post_run1", name).await;
    }

    for (left_dir, right_dir) in [
        ("session_pre_run1", "session_pre_run2"),
        ("session_post_run1", "session_post_run2"),
    ] {
        let left = load_all_cases(left_dir);
        let right = load_all_cases(right_dir);
        assert_eq!(left.len(), right.len());
        for (a, b) in left.iter().zip(right.iter()) {
            assert_eq!(a.case, b.case);
            assert_eq!(a.status, b.status);
            assert_eq!(a.raw_body, b.raw_body);
        }
    }
}
