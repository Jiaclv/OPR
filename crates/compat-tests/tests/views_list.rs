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
async fn t04_views_list_collections() {
    let router = router().await;
    for name in [
        "vw_admin_default",
        "vw_admin_page2",
        "vw_admin_filters_empty",
        "vw_member_default",
        "vw_share_default",
        "vw_outsider_default",
        "vw_session_member",
    ] {
        assert_case(&router, "views_list_run1", name).await;
    }
}

#[tokio::test]
async fn t04_views_list_errors_and_recording_consistency() {
    let router = router().await;
    for name in ["vw_anonymous", "vw_invalid_token", "vw_session_expired"] {
        assert_case(&router, "views_list_run1", name).await;
    }

    let run1 = load_all_cases("views_list_run1");
    let run2 = load_all_cases("views_list_run2");
    assert_eq!(run1.len(), 10);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
