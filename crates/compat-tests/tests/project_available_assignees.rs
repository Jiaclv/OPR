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
async fn t04_project_available_assignees_collection_and_alias() {
    let router = router().await;
    for name in [
        "pwa_ws_admin_1",
        "pwa_proj_admin_1",
        "pwa_ws_admin_2",
        "pwa_ws_admin_3",
        "pwa_ws_admin_4",
        "pwa_proj_admin_3",
    ] {
        assert_case(&router, "project_available_assignees_run1", name).await;
    }
}

#[tokio::test]
async fn t04_project_available_assignees_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "pwa_ws_member_3",
        "pwa_proj_member_3",
        "pwa_ws_share_3",
        "pwa_ws_outsider_3",
        "pwa_ws_member_1",
        "pwa_ws_admin_999",
        "pwa_ws_admin_abc",
        "pwa_ws_anonymous_1",
        "pwa_ws_invalid_1",
        "pwa_ws_session_member_3",
        "pwa_ws_session_expired_1",
    ] {
        assert_case(&router, "project_available_assignees_run1", name).await;
    }

    let run1 = load_all_cases("project_available_assignees_run1");
    let run2 = load_all_cases("project_available_assignees_run2");
    assert_eq!(run1.len(), 17);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
