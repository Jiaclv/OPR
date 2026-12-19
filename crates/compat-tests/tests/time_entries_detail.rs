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
async fn t04_time_entries_detail_not_found_cases() {
    let router = router().await;
    for name in [
        "ted_admin_id1",
        "ted_admin_missing",
        "ted_admin_invalid",
        "ted_admin_negative",
        "ted_member_id1",
        "ted_share_id1",
        "ted_outsider_id1",
    ] {
        assert_case(&router, "time_entries_detail_run1", name).await;
    }
}

#[tokio::test]
async fn t04_time_entries_detail_auth_and_recording_consistency() {
    let router = router().await;
    for name in [
        "ted_anonymous",
        "ted_invalid_token",
        "ted_session_member",
        "ted_session_expired",
    ] {
        assert_case(&router, "time_entries_detail_run1", name).await;
    }

    let run1 = load_all_cases("time_entries_detail_run1");
    let run2 = load_all_cases("time_entries_detail_run2");
    assert_eq!(run1.len(), 11);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
