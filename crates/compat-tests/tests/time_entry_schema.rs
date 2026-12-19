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
async fn t04_time_entry_schema_success_cases() {
    let router = router().await;
    for name in ["ts_admin_schema", "ts_admin_params"] {
        assert_case(&router, "time_entry_schema_run1", name).await;
    }
}

#[tokio::test]
async fn t04_time_entry_schema_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "ts_member_schema",
        "ts_share_schema",
        "ts_outsider_schema",
        "ts_anonymous",
        "ts_invalid_token",
        "ts_session_member",
        "ts_session_expired",
    ] {
        assert_case(&router, "time_entry_schema_run1", name).await;
    }

    let run1 = load_all_cases("time_entry_schema_run1");
    let run2 = load_all_cases("time_entry_schema_run2");
    assert_eq!(run1.len(), 9);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
