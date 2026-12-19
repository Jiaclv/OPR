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
async fn t04_work_packages_available_projects_collection() {
    let router = router().await;
    for name in [
        "wcp_admin_default",
        "wcp_admin_page2",
        "wcp_admin_filters_empty",
    ] {
        assert_case(&router, "work_packages_available_projects_run1", name).await;
    }
}

#[tokio::test]
async fn t04_work_packages_available_projects_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "wcp_member_default",
        "wcp_share_default",
        "wcp_outsider_default",
        "wcp_anonymous",
        "wcp_invalid_token",
        "wcp_session_member",
        "wcp_session_expired",
    ] {
        assert_case(&router, "work_packages_available_projects_run1", name).await;
    }

    let run1 = load_all_cases("work_packages_available_projects_run1");
    let run2 = load_all_cases("work_packages_available_projects_run2");
    assert_eq!(run1.len(), 10);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
