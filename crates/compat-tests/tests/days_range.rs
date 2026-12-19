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
async fn t04_days_range_filters_and_auth() {
    let router = router().await;
    for name in [
        "days_date_range",
        "days_date_range_member",
        "days_date_range_outsider",
        "days_weekend",
        "days_working_true",
        "days_working_false",
        "days_working_not_false",
        "days_working_not_true",
        "days_date_single_from",
        "days_date_single_to",
        "days_date_three_values",
        "days_date_same_day",
        "days_date_reversed",
        "days_anonymous",
        "days_invalid_token",
        "days_session_member",
        "days_session_expired",
    ] {
        assert_case(&router, "days_range_run1", name).await;
    }
}

#[tokio::test]
async fn t04_days_range_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "days_date_malformed",
        "days_date_empty_filters",
        "days_date_unknown_filter",
        "days_date_bad_operator",
        "days_date_bad_value",
        "days_working_bad_operator",
        "days_working_bad_value",
    ] {
        assert_case(&router, "days_range_run1", name).await;
    }

    let run1 = load_all_cases("days_range_run1");
    let run2 = load_all_cases("days_range_run2");
    assert_eq!(run1.len(), 24);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
