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
async fn t04_ai_hierarchy_and_oauth_details() {
    let router = router().await;
    for name in [
        "wp_ai_admin_wp1",
        "wp_ai_admin_wp38",
        "wp_ai_member_wp1",
        "wp_ai_member_wp38",
        "wp_ai_share_wp38",
        "wp_ai_missing_999",
        "wp_ai_abc",
        "wp_ai_anonymous",
        "wp_ai_invalid_token",
        "wp_ai_session_member_wp1",
        "wp_ai_session_member_wp38",
        "wp_ai_session_expired",
        "proj_ai_admin_p1_t1",
        "proj_ai_admin_p2_t3",
        "proj_ai_missing_type",
        "proj_ai_bad_type_abc",
        "proj_ai_bad_type_999",
        "proj_ai_member_p3_t1",
        "proj_ai_member_p3_notype",
        "proj_ai_member_p1_t1",
        "proj_ai_share_p1_t1",
        "proj_ai_anonymous",
        "proj_ai_invalid_token",
        "proj_ai_session_member_p3_t1",
        "proj_ai_session_expired",
        "run_admin",
        "run_member",
        "run_abc",
        "run_anonymous",
        "run_invalid_token",
        "run_session_member",
        "run_session_expired",
        "oauth_admin_1",
        "oauth_admin_abc",
        "oauth_member_1",
        "oauth_share_1",
        "oauth_anonymous",
        "oauth_invalid_token",
        "oauth_session_member",
        "oauth_session_expired",
        "cf_items_admin_1",
        "cf_items_member_1",
        "cf_items_admin_abc",
        "cf_items_anonymous",
        "cf_items_invalid_token",
        "cf_items_session_member",
        "cf_items_session_expired",
        "cf_item_admin_1",
        "cf_item_member_1",
        "cf_item_abc",
        "cf_item_anonymous",
        "cf_item_invalid_token",
        "cf_item_session_member",
        "cf_item_session_expired",
        "cf_branch_admin_1",
        "cf_branch_member_1",
        "cf_branch_abc",
        "cf_branch_anonymous",
        "cf_branch_invalid_token",
        "cf_branch_session_member",
        "cf_branch_session_expired",
    ] {
        assert_case(&router, "ai_hierarchy_details_run1", name).await;
    }
}

#[tokio::test]
async fn t04_ai_hierarchy_details_recording_consistency() {
    let run1 = load_all_cases("ai_hierarchy_details_run1");
    let run2 = load_all_cases("ai_hierarchy_details_run2");
    assert_eq!(run1.len(), 61);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
