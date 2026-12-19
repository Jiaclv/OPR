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
async fn t04_query_filters_success_cases() {
    let router = router().await;
    for name in [
        "qf_admin_status",
        "qf_admin_assignee",
        "qf_admin_priority",
        "qf_admin_project",
        "qf_admin_version",
        "qf_admin_type",
        "qf_admin_subject",
        "qf_admin_createdAt",
        "qf_admin_updatedAt",
        "qf_member_status",
        "qf_share_status",
        "qf_session_member",
    ] {
        assert_case(&router, "query_filters_run1", name).await;
    }
}

#[tokio::test]
async fn t04_query_filters_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "qf_unknown",
        "qf_outsider_status",
        "qf_anonymous",
        "qf_invalid_token",
        "qf_session_expired",
    ] {
        assert_case(&router, "query_filters_run1", name).await;
    }

    let run1 = load_all_cases("query_filters_run1");
    let run2 = load_all_cases("query_filters_run2");
    assert_eq!(run1.len(), 17);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
