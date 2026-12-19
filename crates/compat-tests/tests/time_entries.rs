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
async fn t04_time_entries_empty_collection_and_roles() {
    let router = router().await;
    for name in [
        "te_admin_default",
        "te_admin_off2_size2",
        "te_admin_filters_empty",
        "te_member_default",
        "te_share_default",
        "te_outsider_default",
        "te_session_member_default",
    ] {
        assert_case(&router, "time_entries_run1", name).await;
    }
}

#[tokio::test]
async fn t04_time_entries_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "te_admin_malformed",
        "te_admin_unknown_filter",
        "te_admin_bad_sort",
        "te_admin_sort_unknown",
        "te_anonymous",
        "te_invalid",
        "te_session_expired",
    ] {
        assert_case(&router, "time_entries_run1", name).await;
    }

    let run1 = load_all_cases("time_entries_run1");
    let run2 = load_all_cases("time_entries_run2");
    assert_eq!(run1.len(), 14);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
