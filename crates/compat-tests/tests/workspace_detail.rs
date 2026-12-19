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
async fn t04_workspace_detail_visible_projects() {
    let router = router().await;
    for name in [
        "wsd_admin_ws3",
        "wsd_admin_ws1",
        "wsd_admin_identifier",
        "wsd_member_ws3",
        "wsd_share_ws3",
        "wsd_session_member",
    ] {
        assert_case(&router, "workspace_detail_run1", name).await;
    }
}

#[tokio::test]
async fn t04_workspace_detail_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "wsd_outsider_ws3",
        "wsd_admin_missing",
        "wsd_admin_invalid",
        "wsd_anonymous",
        "wsd_invalid_token",
        "wsd_session_expired",
    ] {
        assert_case(&router, "workspace_detail_run1", name).await;
    }

    let run1 = load_all_cases("workspace_detail_run1");
    let run2 = load_all_cases("workspace_detail_run2");
    assert_eq!(run1.len(), 12);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
