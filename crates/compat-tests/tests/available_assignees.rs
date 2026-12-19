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
async fn t04_available_assignees_collection() {
    let router = router().await;
    for name in ["wa_admin_14", "wa_admin_11", "wa_admin_38", "wa_admin_39"] {
        assert_case(&router, "available_assignees_run1", name).await;
    }
}

#[tokio::test]
async fn t04_available_assignees_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "wa_member_38",
        "wa_share_38",
        "wa_outsider_38",
        "wa_member_14",
        "wa_admin_999",
        "wa_admin_abc",
        "wa_anonymous_14",
        "wa_invalid_14",
        "wa_session_member_38",
        "wa_session_expired_14",
    ] {
        assert_case(&router, "available_assignees_run1", name).await;
    }

    let run1 = load_all_cases("available_assignees_run1");
    let run2 = load_all_cases("available_assignees_run2");
    assert_eq!(run1.len(), 14);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
