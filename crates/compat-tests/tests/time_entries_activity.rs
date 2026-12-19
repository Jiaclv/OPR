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
async fn t04_time_entries_activity_success_cases() {
    let router = router().await;
    for name in ["tea_admin_default", "tea_admin_other", "tea_admin_params"] {
        assert_case(&router, "time_entries_activity_run1", name).await;
    }
}

#[tokio::test]
async fn t04_time_entries_activity_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "tea_admin_issue_priority",
        "tea_admin_missing",
        "tea_admin_invalid",
        "tea_admin_negative",
        "tea_member_default",
        "tea_share_default",
        "tea_outsider_default",
        "tea_anonymous",
        "tea_invalid_token",
        "tea_session_member",
        "tea_session_share",
        "tea_session_expired",
    ] {
        assert_case(&router, "time_entries_activity_run1", name).await;
    }

    let run1 = load_all_cases("time_entries_activity_run1");
    let run2 = load_all_cases("time_entries_activity_run2");
    assert_eq!(run1.len(), 15);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
