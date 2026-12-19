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
async fn t04_project_types_collections() {
    let router = router().await;
    for name in [
        "pt_admin_p1",
        "pt_admin_p2",
        "pt_admin_ws1",
        "pt_admin_p3_empty",
        "pt_admin_identifier3",
        "pt_member_p3",
        "pt_session_member_p3",
    ] {
        assert_case(&router, "project_types_run1", name).await;
    }
}

#[tokio::test]
async fn t04_project_types_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "pt_admin_missing",
        "pt_share_p3",
        "pt_outsider_p3",
        "pt_anonymous",
        "pt_invalid_token",
        "pt_session_expired",
    ] {
        assert_case(&router, "project_types_run1", name).await;
    }

    let run1 = load_all_cases("project_types_run1");
    let run2 = load_all_cases("project_types_run2");
    assert_eq!(run1.len(), 13);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
