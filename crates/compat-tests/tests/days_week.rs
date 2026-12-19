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
async fn t04_days_week_collections_and_show() {
    let router = router().await;
    for name in [
        "dw_week_admin",
        "dw_week_member",
        "dw_week_share",
        "dw_week_outsider",
        "dw_week_session_member",
        "dw_week_day1",
        "dw_week_day6",
        "dw_week_day7",
        "dw_week_day1_member",
    ] {
        assert_case(&router, "days_run1", name).await;
    }
}

#[tokio::test]
async fn t04_days_week_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "dw_week_anonymous",
        "dw_week_invalid_token",
        "dw_week_session_expired",
        "dw_week_day8",
        "dw_week_day0",
        "dw_week_invalid_day",
        "dw_week_day1_anonymous",
        "dw_week_day1_session_expired",
    ] {
        assert_case(&router, "days_run1", name).await;
    }

    let run1 = load_all_cases("days_run1");
    let run2 = load_all_cases("days_run2");
    assert_eq!(run1.len(), 30);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
