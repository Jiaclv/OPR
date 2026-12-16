use std::net::SocketAddr;
use std::sync::Arc;

use oprs_application::{AuthService, StatusService};
use oprs_domain::Entitlements;
use oprs_store::PgStatusRepository;
use oprs_web::{build_router, AppState, WebConfig};
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() {
    let database_url = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        eprintln!("DATABASE_URL must be set");
        std::process::exit(2);
    });
    let bind = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
    let config = WebConfig {
        url_root: WebConfig::normalize_url_root(
            &std::env::var("OPENPROJECT_RAILS__RELATIVE__URL__ROOT").unwrap_or_default(),
        ),
        host_name: std::env::var("OPENPROJECT_HOST__NAME")
            .unwrap_or_else(|_| "localhost:8080".to_string()),
        https: std::env::var("OPENPROJECT_HTTPS")
            .map(|value| value.eq_ignore_ascii_case("true"))
            .unwrap_or(false),
        login_required: std::env::var("OPRS_LOGIN_REQUIRED")
            .map(|value| !value.eq_ignore_ascii_case("false"))
            .unwrap_or(true),
        default_language: std::env::var("OPENPROJECT_DEFAULT__LANGUAGE")
            .unwrap_or_else(|_| "en".to_string()),
        enable_test_identity: std::env::var("OPRS_ENABLE_TEST_IDENTITY")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false),
    };
    let entitlements = Entitlements {
        readonly_work_packages: std::env::var("OPRS_ENTITLEMENT_READONLY_WORK_PACKAGES")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false),
    };

    let pool = match PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await
    {
        Ok(pool) => pool,
        Err(error) => {
            eprintln!("failed to connect to database: {error}");
            std::process::exit(1);
        }
    };
    let repo = PgStatusRepository::new(pool);
    let service = Arc::new(StatusService::new(repo.clone(), entitlements));
    let legacy_secret = std::env::var("SECRET_KEY_BASE")
        .ok()
        .filter(|value| !value.is_empty());
    let auth = Arc::new(AuthService::new(repo, legacy_secret));
    let state = AppState {
        service,
        auth,
        config: Arc::new(config),
    };
    let router = build_router(state);

    let addr: SocketAddr = match bind.parse() {
        Ok(addr) => addr,
        Err(error) => {
            eprintln!("invalid BIND address {bind}: {error}");
            std::process::exit(2);
        }
    };
    let listener = match TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("failed to bind {addr}: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = axum::serve(listener, router).await {
        eprintln!("server error: {error}");
        std::process::exit(1);
    }
}
