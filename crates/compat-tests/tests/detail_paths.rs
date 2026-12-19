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
async fn t04_working_time_record_and_day_detail_paths() {
    let router = router().await;
    for name in [
        "whrec_admin",
        "whrec_member_self",
        "whrec_member_other",
        "whrec_me",
        "whrec_login",
        "whrec_abc",
        "whrec_0",
        "whrec_anonymous",
        "whrec_invalid_token",
        "whrec_session_member",
        "whrec_session_expired",
        "nwt_admin",
        "nwt_member_self",
        "nwt_member_other",
        "nwt_me",
        "nwt_login",
        "nwt_abc",
        "nwt_anonymous",
        "nwt_invalid_token",
        "nwt_session_member",
        "nwt_session_expired",
        "day_old_admin",
        "day_old_member",
        "day_old_session",
        "day_abc",
        "day_anonymous",
        "day_invalid_token",
        "day_session_expired",
    ] {
        assert_case(&router, "detail_paths_run1", name).await;
    }
}

#[tokio::test]
async fn t04_detail_paths_recording_consistency() {
    let run1 = load_all_cases("detail_paths_run1");
    let run2 = load_all_cases("detail_paths_run2");
    assert_eq!(run1.len(), 28);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
