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
    role: String,
    #[serde(default)]
    extra_headers: BTreeMap<String, String>,
    status: u16,
    headers: BTreeMap<String, String>,
    raw_body: String,
}

fn database_url(dataset: &str) -> String {
    let env_key = match dataset {
        "A_run1" | "A_run2" => "OPRS_TEST_DATABASE_A",
        "B_run1" | "B_run2" => "OPRS_TEST_DATABASE_B",
        other => panic!("unknown dataset {other}"),
    };
    if let Ok(value) = std::env::var(env_key) {
        return value;
    }
    let db = if env_key.ends_with("_A") {
        "oprs_fixture_a"
    } else {
        "oprs_fixture_b"
    };
    format!("postgres://rust_reader:RustReader_2026_ro!@db:5432/{db}")
}

fn reference_dir(dataset: &str) -> PathBuf {
    let base = if let Ok(value) = std::env::var("OPRS_COMPAT_REFERENCE_DIR") {
        PathBuf::from(value)
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("evidence")
            .join("T02")
            .join("reference")
    };
    base.join(dataset)
}

async fn router_for(dataset: &str) -> Router {
    router_for_config(dataset, "").await
}

async fn router_for_config(dataset: &str, url_root: &str) -> Router {
    let url = database_url(dataset);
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
        url_root: url_root.to_string(),
        host_name: "localhost:18081".to_string(),
        https: false,
        login_required: true,
        default_language: "en".to_string(),
        enable_test_identity: true,
    };
    build_router(AppState {
        service,
        auth,
        config: Arc::new(config),
    })
}

fn load_case(dataset: &str, name: &str) -> RecordedCase {
    let path = reference_dir(dataset).join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("parse {} failed: {error}", path.display()))
}

fn load_all_cases(dataset: &str) -> Vec<RecordedCase> {
    let manifest_path = reference_dir(dataset).join("manifest.json");
    let text = std::fs::read_to_string(&manifest_path)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", manifest_path.display()));
    let manifest: serde_json::Value = serde_json::from_str(&text).expect("manifest json");
    manifest["cases"]
        .as_array()
        .expect("manifest cases")
        .iter()
        .map(|entry| load_case(dataset, entry["case"].as_str().expect("case name")))
        .collect()
}

fn build_request(case: &RecordedCase) -> Request<Body> {
    assert_eq!(case.method, "GET", "only GET recorded so far");
    let mut builder = Request::builder()
        .method(case.method.as_str())
        .uri(case.path.as_str());
    if case.role != "anonymous" {
        builder = builder.header("x-oprs-test-user", case.role.as_str());
    }
    for (key, value) in &case.extra_headers {
        builder = builder.header(key.as_str(), value.as_str());
    }
    builder.body(Body::empty()).expect("request")
}

async fn assert_case(router: &Router, dataset: &str, name: &str) -> RecordedCase {
    let case = load_case(dataset, name);
    let response = router
        .clone()
        .oneshot(build_request(&case))
        .await
        .expect("response");
    let status = response.status();
    assert_eq!(
        status.as_u16(),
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

async fn assert_cases(dataset: &str, names: &[&str]) {
    let router = router_for(dataset).await;
    for name in names {
        assert_case(&router, dataset, name).await;
    }
}

#[tokio::test]
async fn s01_collection_for_admin_member_and_second_project_member() {
    assert_cases(
        "A_run1",
        &["S01_list_admin", "S01_list_member", "S01_list_p2member"],
    )
    .await;
}

#[tokio::test]
async fn s02_detail_existing_missing_and_invalid_ids() {
    assert_cases(
        "A_run1",
        &[
            "S02_detail_admin_1",
            "S02_detail_admin_2",
            "S02_detail_admin_3",
            "S02_detail_admin_4",
            "S02_detail_admin_6",
            "S02_detail_member_1",
            "S02_detail_p2member_3",
            "S02_detail_missing_admin",
            "S02_detail_invalid_admin",
            "S02_detail_zero_admin",
            "S02_detail_negative_admin",
        ],
    )
    .await;
}

#[tokio::test]
async fn s03_admin_member_outsider_and_invalid_token() {
    assert_cases(
        "A_run1",
        &[
            "S03_list_outsider",
            "S03_detail_outsider_1",
            "S03_list_invalid_token",
            "S03_missing_permission_de",
        ],
    )
    .await;
}

#[tokio::test]
async fn s04_anonymous_and_missing_credentials_request_handling() {
    // T02: exercises handler/auth-failure branch with test harness. The real
    // login, session expiry and revocation chain is verified in T03 and S04
    // must be rerun against real test sessions before being marked passed.
    assert_cases(
        "A_run1",
        &[
            "S04_list_anonymous",
            "S04_detail_anonymous_1",
            "S04_anonymous_accept_hal",
        ],
    )
    .await;
}

#[tokio::test]
async fn s05_share_only_user_sees_empty_collection_and_404_detail() {
    assert_cases("A_run1", &["S05_list_share", "S05_detail_share_1"]).await;
}

#[tokio::test]
async fn s06_readonly_color_default_closed_and_null_fields() {
    // Collection and detail responses cover colored/uncolored, closed,
    // default, db-readonly (forced false without entitlement), excluded from
    // totals and NULL position values; compared byte-exactly above.
    assert_cases(
        "A_run1",
        &[
            "S01_list_admin",
            "S02_detail_admin_3",
            "S02_detail_admin_4",
            "S02_detail_admin_6",
        ],
    )
    .await;
}

#[tokio::test]
async fn s07_localized_error_messages_and_self_links() {
    assert_cases(
        "A_run1",
        &[
            "S07_missing_admin_de",
            "S07_missing_admin_zh",
            "S07_missing_admin_fr",
        ],
    )
    .await;

    // Relative deployment root (/opref) recordings were taken with a cold cache
    // against dataset B. The Link header stays unprefixed while collection and
    // element self links include the relative root.
    let router_prefix = router_for_config("B_run1", "/opref").await;
    for name in [
        "S07_prefix_list_admin",
        "S07_prefix_detail_admin_2",
        "S07_prefix_detail_missing_de",
        "S07_prefix_detail_missing_zh",
        "S07_prefix_list_outsider_de",
        "S07_prefix_list_outsider_zh",
        "S07_prefix_detail_invalid_id_de",
    ] {
        let checked = assert_case(&router_prefix, "prefix_run1", name).await;
        if name == "S07_prefix_list_admin" {
            assert!(checked.raw_body.contains("\"/opref/api/v3/statuses\""));
            assert!(checked.raw_body.contains("\"/opref/api/v3/statuses/6\""));
        }
    }

    let prefix_run1 = load_all_cases("prefix_run1");
    let prefix_run2 = load_all_cases("prefix_run2");
    assert_eq!(prefix_run1.len(), prefix_run2.len());
    assert_eq!(prefix_run1.len(), 7);
    for (left, right) in prefix_run1.iter().zip(prefix_run2.iter()) {
        assert_eq!(left.case, right.case);
        assert_eq!(left.status, right.status);
        assert_eq!(left.raw_body, right.raw_body);
    }
}

#[tokio::test]
async fn s08_dataset_a_and_b_match_reference_and_change_with_input() {
    let router_a = router_for("A_run1").await;
    let cases_a = load_all_cases("A_run1");
    let mut a_bodies = BTreeMap::new();
    for case in &cases_a {
        let checked = assert_case(&router_a, "A_run1", &case.case).await;
        a_bodies.insert(case.case.clone(), checked.raw_body);
    }

    let router_b = router_for("B_run1").await;
    let cases_b = load_all_cases("B_run1");
    for case in &cases_b {
        assert_case(&router_b, "B_run1", &case.case).await;
    }

    for name in [
        "S01_list_admin",
        "S02_detail_admin_1",
        "S02_detail_admin_2",
        "S02_detail_admin_3",
        "S02_detail_admin_6",
    ] {
        let a = load_case("A_run1", name);
        let b = load_case("B_run1", name);
        assert_ne!(a.raw_body, b.raw_body, "{name}: A and B must differ");
        assert_eq!(a_bodies.get(name).expect("A body"), &a.raw_body);
    }

    // Repeatability: both original runs of each dataset produced identical bodies.
    for dataset in ["A", "B"] {
        let run1 = load_all_cases(&format!("{dataset}_run1"));
        let run2 = load_all_cases(&format!("{dataset}_run2"));
        assert_eq!(run1.len(), run2.len());
        for (left, right) in run1.iter().zip(run2.iter()) {
            assert_eq!(left.case, right.case);
            assert_eq!(left.status, right.status);
            assert_eq!(left.raw_body, right.raw_body);
        }
    }
}
