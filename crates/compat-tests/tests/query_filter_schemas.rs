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
async fn t04_query_filter_schemas_success_cases() {
    let router = router().await;
    for name in [
        "qfs_admin_status",
        "qfs_admin_assignee",
        "qfs_admin_priority",
        "qfs_member_status",
        "qfs_member_assignee",
        "qfs_share_status",
        "qfs_share_priority",
        "qfs_session_member",
    ] {
        assert_case(&router, "query_filter_schemas_run1", name).await;
    }
}

#[tokio::test]
async fn t04_query_filter_schemas_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "qfs_unknown",
        "qfs_outsider_status",
        "qfs_anonymous",
        "qfs_invalid_token",
        "qfs_session_expired",
    ] {
        assert_case(&router, "query_filter_schemas_run1", name).await;
    }

    let run1 = load_all_cases("query_filter_schemas_run1");
    let run2 = load_all_cases("query_filter_schemas_run2");
    assert_eq!(run1.len(), 13);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
