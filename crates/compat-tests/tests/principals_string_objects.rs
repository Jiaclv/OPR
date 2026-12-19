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
async fn t04_principals_collection_visibility_pagination_sort_and_errors() {
    let router = router().await;
    for name in [
        "principals_admin_default",
        "principals_member_default",
        "principals_share_default",
        "principals_outsider_default",
        "principals_anonymous",
        "principals_invalid",
        "principals_session_member",
        "principals_session_expired",
        "principals_page2_size5",
        "principals_filters_empty",
        "principals_filter_unknown",
        "principals_filters_malformed",
        "principals_sort_id_asc",
        "principals_sort_name_asc",
        "principals_sort_name_desc",
        "principals_sort_malformed",
        "principals_sort_unknown",
    ] {
        assert_case(&router, "principals_so_run1", name).await;
    }
}

#[tokio::test]
async fn t04_principal_detail_visibility_and_errors() {
    let router = router().await;
    for name in [
        "principal_admin_5",
        "principal_member_5",
        "principal_admin_4",
        "principal_member_6",
        "principal_outsider_4",
        "principal_outsider_7",
        "principal_admin_999",
        "principal_admin_abc",
        "principal_anonymous_5",
        "principal_invalid_5",
        "principal_session_member_5",
        "principal_session_expired_5",
    ] {
        assert_case(&router, "principals_so_run1", name).await;
    }
}

#[tokio::test]
async fn t04_string_objects_gone_bad_request_and_auth() {
    let router = router().await;
    for name in [
        "string_objects_value",
        "string_objects_missing",
        "string_objects_anonymous",
        "string_objects_invalid",
        "string_objects_session_member",
        "string_objects_session_expired",
    ] {
        assert_case(&router, "principals_so_run1", name).await;
    }

    let run1 = load_all_cases("principals_so_run1");
    let run2 = load_all_cases("principals_so_run2");
    assert_eq!(run1.len(), 35);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
