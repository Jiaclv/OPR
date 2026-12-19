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
async fn t04_work_package_available_projects_collection() {
    let router = router().await;
    for name in ["wpe_admin_wp38", "wpe_admin_wp38_page2", "wpe_admin_wp1"] {
        assert_case(&router, "work_package_available_projects_run1", name).await;
    }
}

#[tokio::test]
async fn t04_work_package_available_projects_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "wpe_admin_missing",
        "wpe_admin_invalid",
        "wpe_member_wp38",
        "wpe_share_wp38",
        "wpe_outsider_wp38",
        "wpe_anonymous",
        "wpe_invalid_token",
        "wpe_session_member",
        "wpe_session_expired",
    ] {
        assert_case(&router, "work_package_available_projects_run1", name).await;
    }

    let run1 = load_all_cases("work_package_available_projects_run1");
    let run2 = load_all_cases("work_package_available_projects_run2");
    assert_eq!(run1.len(), 12);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
