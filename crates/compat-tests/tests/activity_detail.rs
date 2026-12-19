#![allow(unused_imports)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::Request;
use axum::Router;
use compat_tests::*;
use oprs_application::{AuthService, StatusService};
use oprs_domain::Entitlements;
use oprs_store::PgStatusRepository;
use oprs_web::{build_router, AppState, WebConfig};
use serde::Deserialize;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

#[tokio::test]
async fn t04_activity_detail_embedded_work_package_and_permissions() {
    let router = router().await;
    for name in [
        "actd_admin_5",
        "actd_admin_6",
        "actd_admin_13",
        "actd_admin_15",
        "actd_admin_16",
        "actd_admin_18",
        "actd_admin_61",
        "actd_member_61",
        "actd_share_61",
        "actd_session_member_61",
    ] {
        assert_case(&router, "activity_detail_run1", name).await;
    }
}

#[tokio::test]
async fn t04_activity_detail_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "actd_admin_21",
        "actd_member_13",
        "actd_outsider_61",
        "actd_admin_999",
        "actd_admin_abc",
        "actd_anonymous_61",
        "actd_invalid_61",
        "actd_session_expired_61",
    ] {
        assert_case(&router, "activity_detail_run1", name).await;
    }

    let run1 = load_all_cases("activity_detail_run1");
    let run2 = load_all_cases("activity_detail_run2");
    assert_eq!(run1.len(), 18);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
