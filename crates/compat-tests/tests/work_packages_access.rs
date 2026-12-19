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
async fn t04_work_package_detail_member_and_share_access() {
    let router = router().await;
    for name in [
        "wp38_admin",
        "wp39_admin",
        "wp38_member",
        "wp39_member",
        "wp38_share",
        "wp38_session_member",
        "wp39_session_member",
        "wp38_session_share",
    ] {
        assert_case(&router, "work_packages_access_run1", name).await;
    }
}

#[tokio::test]
async fn t04_work_package_detail_non_admin_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "wp39_share",
        "wp38_outsider",
        "wp39_outsider",
        "wp38_anonymous",
        "wp38_invalid",
        "wp38_session_expired",
    ] {
        assert_case(&router, "work_packages_access_run1", name).await;
    }

    let run1 = load_all_cases("work_packages_access_run1");
    let run2 = load_all_cases("work_packages_access_run2");
    assert_eq!(run1.len(), 14);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
