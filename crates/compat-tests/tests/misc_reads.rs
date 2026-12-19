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
async fn t04_project_statuses_codes_and_errors() {
    let router = router().await;
    for name in [
        "project_status_member_on_track",
        "project_status_member_at_risk",
        "project_status_member_off_track",
        "project_status_member_not_started",
        "project_status_member_finished",
        "project_status_member_discontinued",
        "project_status_member_bogus",
        "project_status_outsider_on_track",
        "project_status_anonymous_on_track",
        "project_status_invalid_on_track",
        "project_status_session_member_on_track",
        "project_status_session_expired_on_track",
    ] {
        assert_case(&router, "misc_reads_run1", name).await;
    }
}

#[tokio::test]
async fn t04_configuration_and_embedded_user_preferences() {
    let router = router().await;
    for name in [
        "config_admin",
        "config_member",
        "config_share",
        "config_outsider",
        "config_anonymous",
        "config_invalid",
        "config_session_member",
        "config_session_expired",
    ] {
        assert_case(&router, "misc_reads_run1", name).await;
    }

    let run1 = load_all_cases("misc_reads_run1");
    let run2 = load_all_cases("misc_reads_run2");
    assert_eq!(run1.len(), 20);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
