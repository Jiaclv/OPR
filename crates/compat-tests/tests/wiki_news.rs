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
async fn t04_wiki_page_detail_embedded_collections_and_errors() {
    let router = router().await;
    for name in [
        "wiki_admin_1",
        "wiki_admin_2",
        "wiki_admin_3",
        "wiki_member_1",
        "wiki_share_1",
        "wiki_outsider_1",
        "wiki_admin_999",
        "wiki_admin_abc",
        "wiki_anonymous_1",
        "wiki_invalid_1",
        "wiki_session_member_1",
        "wiki_session_expired_1",
    ] {
        assert_case(&router, "wiki_news_run1", name).await;
    }
}

#[tokio::test]
async fn t04_news_collection_pagination_filters_sort_and_errors() {
    let router = router().await;
    for name in [
        "news_admin_default",
        "news_admin_filters_empty",
        "news_admin_page2_size1",
        "news_admin_offset_abc_size1",
        "news_admin_size0",
        "news_admin_filter_project_eq",
        "news_admin_filter_project_not",
        "news_admin_filter_unknown",
        "news_admin_filters_malformed",
        "news_admin_sort_id_asc",
        "news_admin_sort_created_desc",
        "news_admin_sort_unknown",
        "news_admin_sort_malformed",
        "news_member_default",
        "news_share_default",
        "news_outsider_default",
        "news_anonymous",
        "news_invalid_token",
        "news_session_member",
        "news_session_expired",
    ] {
        assert_case(&router, "wiki_news_run1", name).await;
    }
}

#[tokio::test]
async fn t04_news_detail_embedded_author_project_and_errors() {
    let router = router().await;
    for name in [
        "news_admin_1",
        "news_admin_2",
        "news_admin_999",
        "news_admin_abc",
        "news_member_1",
        "news_share_1",
        "news_outsider_1",
        "news_anonymous_1",
        "news_invalid_token_1",
        "news_session_member_1",
        "news_session_expired_1",
    ] {
        assert_case(&router, "wiki_news_run1", name).await;
    }

    let run1 = load_all_cases("wiki_news_run1");
    let run2 = load_all_cases("wiki_news_run2");
    assert_eq!(run1.len(), 43);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
