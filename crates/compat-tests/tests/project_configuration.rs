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
async fn t04_project_configuration_visible_projects() {
    let router = router().await;
    for name in [
        "pcfg_admin_project1",
        "pcfg_admin_project3",
        "pcfg_admin_identifier",
        "pcfg_member_project3",
        "pcfg_share_project3",
        "pcfg_session_member_project3",
    ] {
        assert_case(&router, "project_configuration_run1", name).await;
    }
}

#[tokio::test]
async fn t04_project_configuration_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "pcfg_admin_missing",
        "pcfg_admin_invalid",
        "pcfg_member_project1",
        "pcfg_share_project1",
        "pcfg_outsider_project3",
        "pcfg_anonymous",
        "pcfg_invalid_token",
        "pcfg_session_expired",
    ] {
        assert_case(&router, "project_configuration_run1", name).await;
    }

    let run1 = load_all_cases("project_configuration_run1");
    let run2 = load_all_cases("project_configuration_run2");
    assert_eq!(run1.len(), 14);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
