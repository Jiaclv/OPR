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
async fn t04_phase_definitions_collection_pagination_and_errors() {
    let router = router().await;
    for name in [
        "ppd_admin_default",
        "ppd_admin_filters_empty",
        "ppd_admin_offset_page2_size2",
        "ppd_admin_size0",
        "ppd_member_default",
        "ppd_share_forbidden",
        "ppd_outsider_forbidden",
        "ppd_anonymous",
        "ppd_invalid",
        "ppd_session_member",
        "ppd_session_expired",
        "ppd_filter_unknown",
        "ppd_filters_malformed",
        "ppd_sort_unknown",
        "ppd_sort_malformed",
    ] {
        assert_case(&router, "phases_run1", name).await;
    }
}

#[tokio::test]
async fn t04_phase_definition_detail_and_errors() {
    let router = router().await;
    for name in [
        "ppd_admin_1",
        "ppd_admin_4",
        "ppd_admin_999",
        "ppd_admin_abc",
        "ppd_member_1",
        "ppd_outsider_1",
        "ppd_share_1",
        "ppd_anonymous_1",
        "ppd_invalid_1",
        "ppd_session_member_1",
        "ppd_session_expired_1",
    ] {
        assert_case(&router, "phases_run1", name).await;
    }
}

#[tokio::test]
async fn t04_project_phase_detail_visibility_and_errors() {
    let router = router().await;
    for name in [
        "pp_admin_1",
        "pp_admin_2",
        "pp_admin_4",
        "pp_admin_999",
        "pp_admin_abc",
        "pp_member_1",
        "pp_share_1",
        "pp_outsider_1",
        "pp_anonymous_1",
        "pp_invalid_1",
        "pp_session_member_1",
        "pp_session_expired_1",
    ] {
        assert_case(&router, "phases_run1", name).await;
    }

    let run1 = load_all_cases("phases_run1");
    let run2 = load_all_cases("phases_run2");
    assert_eq!(run1.len(), 38);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
