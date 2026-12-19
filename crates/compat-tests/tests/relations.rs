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
async fn t04_relations_collection_pagination_filters_sort_and_errors() {
    let router = router().await;
    for name in [
        "relations_admin_default",
        "relations_admin_filters_empty",
        "relations_admin_page2_size3",
        "relations_admin_size0",
        "relations_admin_filter_involved3",
        "relations_admin_filter_involved_not3",
        "relations_admin_filter_from14",
        "relations_admin_filter_to11",
        "relations_admin_filter_type_follows",
        "relations_admin_filter_type_precedes",
        "relations_admin_filter_type_relates",
        "relations_admin_filter_unknown",
        "relations_admin_filters_malformed",
        "relations_admin_sort_id_asc",
        "relations_admin_sort_unknown",
        "relations_admin_sort_malformed",
    ] {
        assert_case(&router, "relations_run1", name).await;
    }
}

#[tokio::test]
async fn t04_relations_collection_visibility_and_session_errors() {
    let router = router().await;
    for name in [
        "relations_member_default",
        "relations_share_default",
        "relations_outsider_default",
        "relations_session_member",
        "relations_session_expired",
        "relations_anonymous",
        "relations_invalid",
    ] {
        assert_case(&router, "relations_run1", name).await;
    }

    let run1 = load_all_cases("relations_run1");
    let run2 = load_all_cases("relations_run2");
    assert_eq!(run1.len(), 23);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
