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
async fn t04_projects_available_parent_projects_collection() {
    let router = router().await;
    for name in [
        "avp_admin_default",
        "avp_admin_page2",
        "avp_admin_of3",
        "avp_admin_of4",
        "avp_admin_wt_program",
        "avp_admin_wt_portfolio",
    ] {
        assert_case(&router, "projects_available_parent_projects_run1", name).await;
    }
}

#[tokio::test]
async fn t04_projects_available_parent_projects_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "avp_admin_of999",
        "avp_admin_ofabc",
        "avp_member_default",
        "avp_share_default",
        "avp_outsider_default",
        "avp_anonymous",
        "avp_invalid_token",
        "avp_session_member",
        "avp_session_expired",
    ] {
        assert_case(&router, "projects_available_parent_projects_run1", name).await;
    }

    let run1 = load_all_cases("projects_available_parent_projects_run1");
    let run2 = load_all_cases("projects_available_parent_projects_run2");
    assert_eq!(run1.len(), 15);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
