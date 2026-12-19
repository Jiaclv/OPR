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
async fn t04_work_package_detail_admin_milestones_and_tasks() {
    let router = router().await;
    for name in [
        "wp_admin_14",
        "wp_admin_1",
        "wp_admin_10",
        "wp_admin_15",
        "wp_admin_9",
    ] {
        assert_case(&router, "work_packages_run1", name).await;
    }
}

#[tokio::test]
async fn t04_work_package_detail_visibility_and_errors() {
    let router = router().await;
    for name in [
        "wp_admin_999",
        "wp_admin_abc",
        "wp_member_14",
        "wp_share_14",
        "wp_outsider_14",
        "wp_anonymous_14",
        "wp_invalid_14",
        "wp_session_member_14",
        "wp_session_expired_14",
    ] {
        assert_case(&router, "work_packages_run1", name).await;
    }

    let run1 = load_all_cases("work_packages_run1");
    let run2 = load_all_cases("work_packages_run2");
    assert_eq!(run1.len(), 14);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
