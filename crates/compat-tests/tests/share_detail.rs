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
async fn t04_share_detail_and_errors() {
    let router = router().await;
    for name in [
        "share_admin_5",
        "share_member_5",
        "share_admin_1",
        "share_member_1",
        "share_share_5",
        "share_outsider_5",
        "share_admin_abc",
        "share_admin_999",
        "share_anonymous",
        "share_invalid_token",
        "share_session_member_5",
        "share_session_expired",
    ] {
        assert_case(&router, "share_detail_run1", name).await;
    }
}

#[tokio::test]
async fn t04_share_detail_recording_consistency() {
    let run1 = load_all_cases("share_detail_run1");
    let run2 = load_all_cases("share_detail_run2");
    assert_eq!(run1.len(), 12);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
