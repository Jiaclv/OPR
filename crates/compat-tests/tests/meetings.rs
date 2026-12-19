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
async fn t04_meetings_list_detail_and_errors() {
    let router = router().await;
    for name in [
        "meetings_admin_default",
        "meetings_admin_page_next",
        "meetings_admin_page_middle",
        "meetings_admin_page_prev",
        "meetings_admin_filters_empty",
        "meetings_member",
        "meetings_outsider",
        "meetings_share",
        "meetings_anonymous",
        "meetings_invalid_token",
        "meetings_session_member",
        "meetings_session_expired",
        "meeting1_admin",
        "meeting2_admin",
        "meeting3_admin",
        "meeting4_admin",
        "meeting5_admin",
        "meeting6_admin",
        "meeting_missing_999",
        "meeting_abc",
        "meeting1_member",
        "meeting1_outsider",
        "meeting1_share",
        "meeting1_anonymous",
        "meeting1_invalid_token",
        "meeting1_session_member",
        "meeting1_session_expired",
    ] {
        assert_case(&router, "meetings_run1", name).await;
    }
}

#[tokio::test]
async fn t04_meetings_recording_consistency() {
    let run1 = load_all_cases("meetings_run1");
    let run2 = load_all_cases("meetings_run2");
    assert_eq!(run1.len(), 27);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
