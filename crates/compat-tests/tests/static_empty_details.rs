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
async fn t04_static_and_empty_detail_paths() {
    let router = router().await;
    for name in [
        "cap_admin",
        "cap_member",
        "cap_share",
        "cap_anonymous",
        "cap_invalid_token",
        "cap_session_member",
        "cap_session_expired",
        "cap_params",
        "ai_admin",
        "ai_member",
        "ai_share",
        "ai_outsider",
        "ai_anonymous",
        "ai_invalid_token",
        "ai_session_member",
        "ai_session_expired",
        "ai_params",
        "rev_admin",
        "rev_member",
        "rev_abc",
        "rev_anonymous",
        "rev_invalid_token",
        "rev_session_member",
        "rev_session_expired",
        "cf_admin",
        "cf_member",
        "cf_abc",
        "cf_anonymous",
        "cf_invalid_token",
        "cf_session_member",
        "cf_session_expired",
        "co_admin",
        "co_member",
        "co_abc",
        "co_anonymous",
        "co_invalid_token",
        "co_session_member",
        "co_session_expired",
        "post_admin",
        "post_member",
        "post_abc",
        "post_anonymous",
        "post_invalid_token",
        "post_session_member",
        "post_session_expired",
    ] {
        assert_case(&router, "static_empty_details_run1", name).await;
    }
}

#[tokio::test]
async fn t04_static_empty_details_recording_consistency() {
    let run1 = load_all_cases("static_empty_details_run1");
    let run2 = load_all_cases("static_empty_details_run2");
    assert_eq!(run1.len(), 45);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
