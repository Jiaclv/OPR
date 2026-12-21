//! Tests of `router.rs`: `db_filter`, the static file helpers (`static_path`,
//! `get_static_file`, `serve_static`, `safe_join`), `set_csp`, the session
//! and database detection (`_set_session_and_dbname`), the RPC hook and the
//! nodb serving (`serve_nodb`).
//!
//! The tests that mutate the global configuration are serialized through
//! `CONFIG_LOCK` (they run in parallel with the others otherwise).

use super::*;
use crate::requestlib::HttpRequest;
use crate::response::EndpointResult;
use crate::routing_map::{Auth, Controller, Readonly, RouteType};
use bytes::Bytes;

/// Serializes the tests that mutate the global configuration.
static CONFIG_LOCK: Mutex<()> = Mutex::new(());

/// A dummy request for the tests.
fn request_for(method: &str, uri: &str, headers: &[(&str, &str)]) -> Request {
    let mut builder = http::Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    Request::new(HttpRequest::new(builder.body(Bytes::new()).unwrap(), None))
}

// ---------------------------------------------------------------------------
// db_filter
// ---------------------------------------------------------------------------

/// `db_filter` with a dbfilter: the %h and %d substitutions, the `www.` prefix
/// and the port stripping (the comment of the Python source), and the plain
/// prefix matching of `re.match`.
#[tokio::test]
async fn test_db_filter() {
    let _guard = CONFIG_LOCK.lock().unwrap();
    let dbs = vec![
        "mydb".to_string(),
        "mydb2".to_string(),
        "other".to_string(),
        "example.com".to_string(),
    ];

    // `^\w*%d.*$`-style filter: the domain of the host
    config::update_config(|config| config.db_filter = Some("%d.*".to_string()));
    let filtered: Vec<String> = db_filter(&dbs, Some("www.example.com:80")).unwrap();
    // host = 'www.example.com:80' -> 'www.example.com' (port) -> 'example.com'
    // (www. stripped) -> domain 'example'
    assert_eq!(filtered, vec!["example.com"]);

    // %h: the host with the port stripped AND the www. prefix removed (the
    // Python code strips the prefix before substituting %h too)
    config::update_config(|config| config.db_filter = Some("^%h$".to_string()));
    let filtered = db_filter(&dbs, Some("www.example.com:80")).unwrap();
    assert_eq!(filtered, vec!["example.com"]);
    // a host without the prefix is substituted as is
    let filtered = db_filter(&dbs, Some("mydb.example.com:8069")).unwrap();
    assert!(filtered.is_empty());
    let filtered = db_filter(&dbs, Some("mydb")).unwrap();
    assert_eq!(filtered, vec!["mydb"]);

    // re.match is anchored at the start but not at the end: a prefix matches
    config::update_config(|config| config.db_filter = Some("mydb".to_string()));
    let filtered = db_filter(&dbs, Some("example.com")).unwrap();
    assert_eq!(filtered, vec!["mydb", "mydb2"]);

    // an invalid regex is the Python re.error
    config::update_config(|config| config.db_filter = Some("(".to_string()));
    assert!(db_filter(&dbs, Some("example.com")).is_err());

    config::update_config(|config| {
        config.db_filter = None;
        config.db_name = Some(vec!["mydb".to_string(), "other".to_string(), "mydb".to_string()]);
    });
    // the db_name branch: the intersection, sorted and deduplicated
    let filtered = db_filter(&dbs, None).unwrap();
    assert_eq!(filtered, vec!["mydb", "other"]);

    // no filter and no db_name: as-is
    config::update_config(|config| config.db_name = None);
    let filtered = db_filter(&dbs, None).unwrap();
    assert_eq!(filtered, dbs);

    // the host defaults to the one of the current request
    config::update_config(|config| config.db_filter = Some("^mydb$".to_string()));
    let request = request_for("GET", "/", &[("Host", "mydb")]);
    let filtered = root::with_request(request, async {
        db_filter(&dbs, None).unwrap()
    })
    .await;
    assert_eq!(filtered, vec!["mydb"]);

    config::update_config(|config| config.db_filter = None);
}

// ---------------------------------------------------------------------------
// static_path / get_static_file / safe_join / serve_static
// ---------------------------------------------------------------------------

/// A temporary module directory added to the addons paths.
struct TempAddon {
    #[allow(dead_code)]
    dir: std::path::PathBuf,
}

impl TempAddon {
    fn new(module: &str) -> TempAddon {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "odoo-http-routing-{}-{}-{}",
            module,
            std::process::id(),
            unique
        ));
        std::fs::create_dir_all(dir.join(module).join("static").join("css")).unwrap();
        std::fs::write(dir.join(module).join("static").join("css").join("x.css"), b"body{}").unwrap();
        std::fs::write(dir.join(module).join("static").join("logo.png"), b"PNG").unwrap();
        TempAddon { dir }
    }
}

impl Drop for TempAddon {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `static_path` finds `<addons>/<module>/static` for valid module names.
#[test]
fn test_static_path() {
    let addon = TempAddon::new("router_test_mod");
    let _guard = CONFIG_LOCK.lock().unwrap();
    let addons_path = vec![addon.dir.to_string_lossy().into_owned()];
    config::update_config(|config| config.addons_path = addons_path);

    let application = Application::default();
    let path = application.static_path("router_test_mod").expect("static path found");
    assert!(Path::new(&path).is_dir());
    assert!(path.ends_with("static"));

    // an invalid module name (MODULE_NAME_RE) is not found
    assert!(application.static_path("not-a-module").is_none());
    assert!(application.static_path("unknown_module").is_none());
}

/// `get_static_file`: the four-segment split, the netloc validation and the
/// resolution through `file_path`.
#[test]
fn test_get_static_file() {
    let addon = TempAddon::new("router_test_mod");
    let _guard = CONFIG_LOCK.lock().unwrap();
    let addons_path = vec![addon.dir.to_string_lossy().into_owned()];
    config::update_config(|config| config.addons_path = addons_path);

    let application = Application::default();
    // an absolute url resolves
    let filepath =
        application.get_static_file("/router_test_mod/static/css/x.css", "").expect("found");
    assert!(Path::new(&filepath).is_file());

    // a full URI with a matching authority resolves too
    let filepath = application
        .get_static_file("http://example.com/router_test_mod/static/logo.png", "example.com")
        .expect("found");
    assert!(Path::new(&filepath).is_file());
    // ... and a mismatching authority is refused
    assert!(
        application
            .get_static_file("http://evil.com/router_test_mod/static/logo.png", "example.com")
            .is_none()
    );

    // the segments must be exactly [_, module, static, resource]
    assert!(application.get_static_file("/router_test_mod/static", "").is_none());
    assert!(application.get_static_file("/router_test_mod", "").is_none());
    assert!(application.get_static_file("/router_test_mod/notstatic/logo.png", "").is_none());

    // an unknown module has no static path
    assert!(application.get_static_file("/unknown_mod/static/logo.png", "").is_none());
    // a missing file is None (the FileNotFoundError of file_path)
    assert!(application.get_static_file("/router_test_mod/static/css/missing.css", "").is_none());
    // a traversal escapes the module: the file_path containment check refuses
    assert!(
        application
            .get_static_file("/router_test_mod/static/css/../../../elsewhere/x.css", "")
            .is_none()
    );

    config::update_config(|config| config.addons_path = Vec::new());
}

/// `safe_join`: the werkzeug checks (absolute paths, drive letters, `..`).
#[test]
fn test_safe_join() {
    assert_eq!(safe_join("/addons/mod/static", "css/x.css"), Some("/addons/mod/static/css/x.css".to_string()));
    assert_eq!(safe_join("/addons/mod/static", ""), Some("/addons/mod/static".to_string()));
    // absolute paths, drive letters and `..` segments escape
    assert_eq!(safe_join("/addons/mod/static", "/etc/passwd"), None);
    assert_eq!(safe_join("/addons/mod/static", "C:/windows"), None);
    assert_eq!(safe_join("/addons/mod/static", "../secret"), None);
    assert_eq!(safe_join("/addons/mod/static", "css/../../secret"), None);
    assert_eq!(safe_join("/addons/mod/static", "..\\secret"), None);
}

/// `serve_static` parses the url into module and path, and maps its errors to
/// the 404 of the Python code.
#[tokio::test]
async fn test_serve_static_url_parsing() {
    let request = request_for("GET", "/unknown_module/static/css/x.css", &[]);
    let error = serve_static(&request).await.unwrap_err();
    assert_eq!(error.http_status(), 404);
    assert!(error.to_string().contains("Module \"unknown_module\" not found."));

    // without /static/ in the path, the whole path is the module
    let request = request_for("GET", "/nomodule", &[]);
    let error = serve_static(&request).await.unwrap_err();
    assert!(error.to_string().contains("Module \"nomodule\" not found."));

    // an existing file is served (with the temporary addons path)
    let addon = TempAddon::new("router_test_mod");
    let _guard = CONFIG_LOCK.lock().unwrap();
    let addons_path = vec![addon.dir.to_string_lossy().into_owned()];
    config::update_config(|config| config.addons_path = addons_path);
    let request = request_for("GET", "/router_test_mod/static/css/x.css", &[]);
    let response = serve_static(&request).await.unwrap();
    assert_eq!(response.status(), 200);
    // the body of a path stream is streamed (not buffered): check the length
    // header
    let content_length = response
        .headers()
        .get(http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    assert_eq!(content_length, Some(6)); // b"body{}"
    // the csp of the application was applied
    assert_eq!(
        response.headers().get(X_CONTENT_TYPE_OPTIONS).unwrap().to_str().unwrap(),
        "nosniff"
    );
    config::update_config(|config| config.addons_path = Vec::new());
}

// ---------------------------------------------------------------------------
// set_csp
// ---------------------------------------------------------------------------

/// `set_csp`: the nosniff header always; the CSP only for images without one.
#[test]
fn test_set_csp() {
    let application = Application::default();

    let mut response = Response::new("body");
    application.set_csp(&mut response);
    assert_eq!(response.headers().get(X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
    assert!(response.headers().get(CONTENT_SECURITY_POLICY).is_none());

    // an image without a CSP gets the restrictive one
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("image/png"));
    let mut response = Response::with("img", 200, headers);
    application.set_csp(&mut response);
    assert_eq!(
        response.headers().get(CONTENT_SECURITY_POLICY).unwrap(),
        "default-src 'none'; form-action 'none'"
    );

    // an existing CSP is kept
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("image/png"));
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("frame-ancestors 'self'"));
    let mut response = Response::with("img", 200, headers);
    application.set_csp(&mut response);
    assert_eq!(response.headers().get(CONTENT_SECURITY_POLICY).unwrap(), "frame-ancestors 'self'");
}

// ---------------------------------------------------------------------------
// dispatch_rpc / RpcServices
// ---------------------------------------------------------------------------

/// The dummy RPC services of the tests.
struct TestRpcServices;

impl RpcServices for TestRpcServices {
    fn call<'a>(
        &'a self,
        service: &'a str,
        method: &'a str,
        _args: &'a [Value],
    ) -> Pin<Box<dyn Future<Output = OdooResult<Value>> + Send + 'a>> {
        Box::pin(async move { Ok(Value::from(format!("{service}.{method}"))) })
    }
}

/// `dispatch_rpc`: an invalid service name and the hook dispatch.
#[tokio::test]
async fn test_dispatch_rpc() {
    // Python: `raise ValueError(f"Invalid service name: {service_name}")`
    let error = dispatch_rpc("db", "list", &[]).await.unwrap_err();
    assert!(error.to_string().contains("Invalid service name: db"));

    // without services, the hook is missing (the ValueError check passed)
    if rpc_services().is_none() {
        let error = dispatch_rpc("common", "version", &[]).await.unwrap_err();
        assert!(error.to_string().contains("no RPC services registered"));
    }

    // a registered hook serves the valid services
    set_rpc_services(Arc::new(TestRpcServices));
    let result = dispatch_rpc("common", "version", &[]).await.unwrap();
    assert_eq!(result, Value::from("common.version"));
    let result = dispatch_rpc("object", "execute_kw", &[]).await.unwrap();
    assert_eq!(result, Value::from("object.execute_kw"));
    let error = dispatch_rpc("db", "list", &[]).await.unwrap_err();
    assert!(error.to_string().contains("Invalid service name: db"));
}

// ---------------------------------------------------------------------------
// RegistryError
// ---------------------------------------------------------------------------

/// The RegistryError marker: `serve_db` wraps its failures into it and the
/// application recognizes it.
#[test]
fn test_registry_error_marker() {
    let error = registry_error("mydb");
    assert!(is_registry_error(&error));
    assert!(!is_registry_error(&OdooError::internal("Cannot get something else")));
    assert!(!is_registry_error(&OdooError::user("Cannot get registry")));
}

// ---------------------------------------------------------------------------
// set_session_and_dbname
// ---------------------------------------------------------------------------

/// `_set_session_and_dbname` picks the database of the session and of the
/// `X-Odoo-Database` header under the dbfilter. A session with a database is
/// pre-written into the session store: the store is a process global built
/// from the configuration on first use, so this test points `data_dir` at
/// the SAME scratch directory as `session::tests::test_save_session_dirty_and_can_save`
/// (whatever runs first initializes the store) and leaves the directory in
/// place.
#[tokio::test]
async fn test_set_session_and_dbname() {
    let _guard = CONFIG_LOCK.lock().unwrap();
    let data_dir = std::env::temp_dir().join(format!("odoo_http_save_session_{}", std::process::id()));
    config::update_config(|config| {
        config.db_filter = Some("^routerdb$".to_string());
        config.data_dir = Some(data_dir.to_string_lossy().into_owned());
    });

    // a session logged into routerdb, on disk
    let store = session::session_store();
    let mut stored = store.new_session();
    stored.set_db("routerdb");
    store.save(&stored).unwrap();
    let sid = stored.sid().to_string();

    // the session database, filtered in
    let request = request_for(
        "GET",
        "/web/login",
        &[("Cookie", &format!("session_id={sid}")), ("Host", "routerdb.example.com")],
    );
    set_session_and_dbname(&request).await.unwrap();
    assert_eq!(request.db().as_deref(), Some("routerdb"));
    assert_eq!(request.session_id(), sid);
    // the defaults of get_default_session were applied, with the lang
    assert_eq!(
        request.session().context().unwrap().get("lang").and_then(Value::as_str),
        Some("en_US")
    );
    assert!(request.session().contains("create_time"));

    // the header database, without a session database
    let request = request_for(
        "GET",
        "/web/login",
        &[("Host", "routerdb.example.com"), ("X-Odoo-Database", "routerdb")],
    );
    set_session_and_dbname(&request).await.unwrap();
    assert_eq!(request.db().as_deref(), Some("routerdb"));
    assert!(!request.session().can_save()); // stateless

    // session database and a conflicting header
    let request = request_for(
        "GET",
        "/web/login",
        &[
            ("Cookie", &format!("session_id={sid}")),
            ("Host", "routerdb.example.com"),
            ("X-Odoo-Database", "otherdb"),
        ],
    );
    let error = set_session_and_dbname(&request).await.unwrap_err();
    assert_eq!(error.http_status(), 403);
    assert!(error.to_string().contains("Cannot use both the session_id cookie"));

    // a session database rejected by the dbfilter: the session is logged out
    // (the monodb branch that would follow needs `db_list`, a `todo!()` until
    // the modules-db unit lands, so this case ends the test here)
    let mut stored = store.new_session();
    stored.set_db("otherdb");
    store.save(&stored).unwrap();
    let sid = stored.sid().to_string();
    let request = request_for(
        "GET",
        "/web/login",
        &[("Cookie", &format!("session_id={sid}")), ("Host", "routerdb.example.com")],
    );
    set_session_and_dbname(&request).await.unwrap();
    // "no database" is the empty string on the request (the port's None)
    assert_eq!(request.db().as_deref(), Some(""));
    assert!(request.session().db().as_str().is_none()); // logged out

    // the scratch directory and the data_dir stay as they are: the global
    // session store was built from it and the session test of the session
    // unit keeps using it (the leftover session files are in %TEMP%)
    config::update_config(|config| config.db_filter = None);
}

// ---------------------------------------------------------------------------
// serve_nodb
// ---------------------------------------------------------------------------

/// `serve_nodb` dispatches an `auth='none'` route through the nodb routing
/// map and the dispatcher pipeline. Ignored until the integrator wires the
/// `root().set_csp` todo of `Dispatcher::post_dispatch` (dispatcher.rs:145,
/// unit http-dispatch): the test panics there right now.
#[tokio::test]
#[ignore = "blocked by the post_dispatch set_csp todo of unit http-dispatch (integrator)"]
async fn test_serve_nodb_dispatch() {
    let route = Route {
        path: "/router_nodb_test",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &Request, _args: RouteArgs| -> crate::routing_map::BoxedHandler<'_> {
            Box::pin(async move { Ok(req.make_response("nodb ok", HeaderMap::new(), None, 200).await?) })
        }),
    };
    Controller::register("", vec![route]);

    let request = request_for("GET", "/router_nodb_test", &[]);
    let response = serve_nodb(&request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.data().unwrap().as_ref(), b"nodb ok");
    // the request carries the matched route and its dispatcher
    assert_eq!(request.endpoint().unwrap().route.path, "/router_nodb_test");
    assert!(request.dispatcher().is_ok());
}

/// `serve_nodb` maps an unmatched path to the 404 the dispatcher renders.
#[tokio::test]
async fn test_serve_nodb_not_found() {
    let request = request_for("GET", "/router_nodb_missing", &[]);
    let error = serve_nodb(&request).await.unwrap_err();
    assert_eq!(error.http_status(), 404);
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// `normpath_normcase` and `split_url_netloc_path`, the urlparse/normpath
/// stand-ins of `get_static_file`.
#[cfg(windows)]
#[test]
fn test_normpath_helpers_windows() {
    assert_eq!(normpath_normcase("/Web/Static/CSS/../x.css"), "\\web\\static\\x.css");
    assert_eq!(normpath_normcase("relative//path/./x"), "relative\\path\\x");
    assert_eq!(split_url_netloc_path("/a/static/b"), (None, "/a/static/b".to_string()));
    assert_eq!(
        split_url_netloc_path("https://odoo.com:8069/a/static/b"),
        (Some("odoo.com:8069".to_string()), "/a/static/b".to_string())
    );
}

#[cfg(not(windows))]
#[test]
fn test_normpath_helpers_posix() {
    assert_eq!(normpath_normcase("/Web/Static/CSS/../x.css"), "/Web/Static/CSS/../x.css".to_lowercase());
    assert_eq!(split_url_netloc_path("/a/static/b"), (None, "/a/static/b".to_string()));
}

/// The `EVENTED` module global.
#[test]
fn test_evented() {
    assert!(!EVENTED.load(Ordering::Relaxed));
    EVENTED.store(true, Ordering::Relaxed);
    assert!(EVENTED.load(Ordering::Relaxed));
    EVENTED.store(false, Ordering::Relaxed);
}

/// The error rendering of `serve` (`__call__`'s `except Exception`): the
/// dispatcher renders the errors.
#[tokio::test]
async fn test_error_response() {
    let application = Application::default();
    let request = request_for("GET", "/", &[]);
    root::with_request(request.clone(), async {
        let response = application.error_response(&request, request.not_found(None)).await;
        assert_eq!(response.status(), 404);
        let response =
            application.error_response(&request, OdooError::user("nope")).await;
        assert_eq!(response.status(), 422);
    })
    .await;
}

/// `EndpointResult`-shaped handler results flow through `Response::load`
/// when a route handler returns plain data (the `type='http'` contract).
#[test]
fn test_response_load_still_used_by_handlers() {
    let loaded = Response::load(EndpointResult::Text("ok".to_string()), "<function f>").unwrap();
    assert_eq!(loaded.data().unwrap().as_ref(), b"ok");
}
