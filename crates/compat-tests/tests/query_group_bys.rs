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
async fn t04_query_group_bys_success_cases() {
    let router = router().await;
    for name in [
        "qg_admin_status",
        "qg_admin_assignee",
        "qg_admin_priority",
        "qg_member_status",
        "qg_share_status",
        "qg_session_member",
    ] {
        assert_case(&router, "query_metadata_run1", name).await;
    }
}

#[tokio::test]
async fn t04_query_group_bys_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "qg_unknown",
        "qg_outsider_status",
        "qg_anonymous",
        "qg_invalid_token",
        "qg_session_expired",
    ] {
        assert_case(&router, "query_metadata_run1", name).await;
    }

    let run1 = load_all_cases("query_metadata_run1");
    let run2 = load_all_cases("query_metadata_run2");
    assert_eq!(run1.len(), 52);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
