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
async fn t04_actions_list_detail_and_errors() {
    let router = router().await;
    for name in [
        "actions_admin_default",
        "actions_member_default",
        "actions_page2",
        "actions_all",
        "actions_filters_empty",
        "actions_filter_id",
        "actions_filter_duplicate",
        "actions_filter_unknown",
        "actions_filter_malformed",
        "actions_sort_id",
        "actions_page_bad",
        "actions_anonymous",
        "actions_invalid_token",
        "actions_session_member",
        "actions_session_expired",
        "action_detail_admin",
        "action_detail_member",
        "action_detail_multi",
        "action_detail_unknown",
        "action_detail_anonymous",
        "action_detail_invalid_token",
        "action_detail_session_member",
        "action_detail_session_expired",
    ] {
        assert_case(&router, "actions_run1", name).await;
    }
}

#[tokio::test]
async fn t04_actions_recording_consistency() {
    let run1 = load_all_cases("actions_run1");
    let run2 = load_all_cases("actions_run2");
    assert_eq!(run1.len(), 23);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
