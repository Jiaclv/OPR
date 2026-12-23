//! Port of `odoo/addons/web/controllers/utils.py` (unit web-ctl-session).
//!
//! The helpers shared by the web controllers: `og_title_from_path`,
//! `clean_action`, `ensure_db`, `generate_views`, `get_action`,
//! `get_action_triples`, `_get_login_redirect_url`, `is_user_internal` and
//! `_local_web_translations`.
//!
//! The functions that read the Python global `request` (`ensure_db`,
//! `_get_login_redirect_url`, `is_user_internal`) read the task-local request
//! of the port (`odoo_http::root::request()`), like every ported controller.

use std::collections::{HashSet, VecDeque};
use std::io::Read as _;

use odoo::prelude::*;
use odoo_http::requestlib::{url_encode, Request};
use odoo_http::response::Response;
use odoo_http::root;
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;

use super::ret_value;

/// `_logger = logging.getLogger(__name__)`.
fn logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.web.controllers.utils")
}

//
// The `odoo.http.router` helpers (`db_filter`, `db_list`) and the
// `odoo.modules.db.list_dbs` they lean on, ported locally because the unit
// crate's odoo-http shim does not include the `router` module (unit
// http-routing owns them; the same stand-ins live in controllers/database.rs).
//
// NOTE(integrator): replace the call sites with
// `odoo_http::router::{db_filter, db_list}` once the real crate is used.
//

/// `request.httprequest.environ.get('HTTP_HOST', '')`: the Host header of the
/// current request (the Python global `request`), empty outside a request.
fn current_host() -> Option<String> {
    root::request_opt().and_then(|request| request.header("host"))
}

/// `psycopg2.errors.OperationalError` for the operations that can only fail
/// on the connection phase: in the Rust connector every `OdooError::Sql`
/// raised by a connect attempt is a connection failure.
fn is_operational_error(e: &OdooError) -> bool {
    matches!(e, OdooError::Sql(_))
}

/// `re.escape(string)` (Python 3.7+): escape the special characters with a
/// backslash (the exact `_special_chars_map` of `Lib/re/__init__.py`).
fn re_escape(string: &str) -> String {
    let mut out = String::with_capacity(string.len());
    for c in string.chars() {
        if matches!(
            c,
            '(' | ')' | '[' | ']' | '{' | '}' | '?' | '*' | '+' | '-' | '|' | '^' | '$' | '\\' | '.' | '&'
                | '~' | '#' | ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}'
        ) {
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// `list_dbs(force=False)` (modules/db.py:714): the names of the databases
/// the current user owns, sorted, without the templates.
pub async fn list_dbs(force: bool) -> OdooResult<Vec<String>> {
    if !force {
        let config = odoo::config::config();
        if !config.list_db {
            let e = "Database management functions blocked, admin disabled database listing.";
            return Err(OdooError::AccessDenied(e.to_string()));
        }
    }

    let config = odoo::config::config();
    let has_filter = config.db_filter.as_deref().is_some_and(|filter| !filter.is_empty());
    if !has_filter {
        // In case --db-filter is not provided and --database is passed, Odoo will not
        // fetch the list of databases available on the postgres server and instead will
        // use the value of --database as comma seperated list of exposed databases.
        if let Some(db_name) = config.db_name.as_ref().filter(|names| !names.is_empty()) {
            let mut names = db_name.clone();
            names.sort();
            return Ok(names);
        }
    }

    let chosen_template = config.db_template.clone();
    // tuple({'postgres', chosen_template}) -- a set, rendered as a tuple
    let ignore_templates_list = Value::Tuple(vec![Value::from("postgres"), Value::from(chosen_template)]);
    let db_system = config.db_system.clone().unwrap_or_else(|| "postgres".to_string());
    let db = odoo::sql_db::db_connect(&db_system, false, false)?;
    let cr = db.cursor(None).await?;
    let listed: OdooResult<Vec<String>> = async {
        cr.execute(
            r#"
                SELECT datname
                  FROM pg_database
                 WHERE datdba = (
                      SELECT usesysid
                        FROM pg_user
                       WHERE usename = current_user
                   )
                   AND NOT datistemplate
                   AND datallowconn
                   AND datname NOT IN %s
              ORDER BY datname
            "#,
            &[ignore_templates_list],
        )
        .await?;
        // fetchall: the first column of each row, as strings
        let rows = cr.fetchall().await?;
        rows.into_iter()
            .map(|mut row| match row.drain(..).next() {
                Some(Value::Str(name)) => Ok(name),
                Some(value) => Err(OdooError::internal(format!("expected a string column value, got {value}"))),
                None => Err(OdooError::internal("empty row")),
            })
            .collect()
    }
    .await;
    let _ = cr; // the cursor closes, like the Python `with closing(cr)`
    match listed {
        Ok(names) => Ok(names),
        // except psycopg2.Error
        Err(OdooError::Sql(e)) => {
            logger().error(format!("Listing databases failed:\n{e}"));
            Ok(Vec::new())
        }
        Err(e) => Err(e),
    }
}

/// `db_filter(dbs, host=None)` (router.py:89): return the subset of `dbs`
/// that match the dbfilter or the dbname server configuration. In case
/// neither are configured, return `dbs` as-is.
///
/// The `--db-filter` branch compiles the pattern with the `regex` crate; the
/// `re.match` anchoring is reproduced by keeping only the matches starting at
/// position 0.
pub async fn db_filter(dbs: &[String], host: Option<&str>) -> OdooResult<Vec<String>> {
    let config = odoo::config::config();
    let dbfilter = config.db_filter.as_deref().unwrap_or("");
    if !dbfilter.is_empty() {
        //        host
        //     -----------
        // www.example.com:80
        //     -------
        //     domain
        let host = match host {
            Some(host) => host.to_string(),
            None => current_host().unwrap_or_default(),
        };
        let host = host.split(':').next().unwrap_or("");
        let host = host.strip_prefix("www.").unwrap_or(host);
        let domain = host.split('.').next().unwrap_or("");
        // dbfilter_re = re.compile(
        //     config["dbfilter"].replace(R"%h", re.escape(host))
        //                       .replace(R"%d", re.escape(domain)))
        let pattern = dbfilter.replace("%h", &re_escape(host));
        let pattern = pattern.replace("%d", &re_escape(domain));
        let dbfilter_re = regex::Regex::new(&pattern)
            .map_err(|e| OdooError::internal(format!("invalid db_filter {dbfilter:?}: {e}")))?;
        // return [db for db in dbs if dbfilter_re.match(db)] — re.match
        // anchors at the beginning of the database name (not at the end)
        return Ok(dbs
            .iter()
            .filter(|db| dbfilter_re.find(db).is_some_and(|m| m.start() == 0))
            .cloned()
            .collect());
    }

    if let Some(db_name) = config.db_name.as_ref().filter(|names| !names.is_empty()) {
        // In case --db-filter is not provided and --database is passed, Odoo will
        // use the value of --database as a comma separated list of exposed databases.
        // Python: sorted(set(config['db_name']).intersection(dbs))
        let mut names: Vec<String> = db_name.iter().filter(|name| dbs.contains(name)).cloned().collect();
        names.sort();
        names.dedup();
        return Ok(names);
    }

    Ok(dbs.to_vec())
}

/// `db_list(force=False, host=None)` (router.py:72): get the list of
/// available databases.
pub async fn db_list(force: bool, host: Option<&str>) -> OdooResult<Vec<String>> {
    let dbs = match list_dbs(force).await {
        Ok(dbs) => dbs,
        // except OperationalError
        Err(e) if is_operational_error(&e) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    db_filter(&dbs, host).await
}

/// `odoo.tools.translate.JAVASCRIPT_TRANSLATION_COMMENT` — the auto-comment
/// marking the translations the web client loads (`utils.py:279`); the
/// `_local_web_translations` filter below cannot consume it until a PO
/// parser is ported.
pub const JAVASCRIPT_TRANSLATION_COMMENT: &str = "odoo-javascript";

/// `urlsplit(path).path`: the path component of a URL, like
/// `urllib.parse.urlsplit` (`#fragment` splits first, then `?query`, and the
/// netloc of an absolute URL is not part of the path).
pub(crate) fn urlsplit_path(url: &str) -> String {
    let without_fragment = url.split('#').next().unwrap_or(url);
    let rest = match without_fragment.find("://") {
        // scheme://netloc/path — the path starts at the `/` ending the netloc
        Some(i) => {
            let after = &without_fragment[i + 3..];
            match after.find('/') {
                Some(j) => &after[j..],
                None => "",
            }
        }
        None => without_fragment,
    };
    rest.split('?').next().unwrap_or(rest).to_string()
}

/// `urlsplit(url).hostname`: the lowercase host without userinfo and port
/// (`None` when the URL has no netloc).
pub(crate) fn urlsplit_hostname(url: &str) -> Option<String> {
    let without_fragment = url.split('#').next().unwrap_or(url);
    let after_scheme = without_fragment.split("://").nth(1)?;
    let netloc = after_scheme.split(['/', '?']).next().unwrap_or_default();
    let host = netloc.rsplit('@').next().unwrap_or(netloc);
    // `[::1]:8069` — the port of an IPv6 literal sits behind the `]`
    let host = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next()?
    } else {
        match host.rsplit_once(':') {
            Some((before, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => before,
            _ => host,
        }
    };
    Some(host.to_lowercase())
}

/// `werkzeug.urls.iri_to_uri(query_string.decode())`: percent-encode the bytes
/// that are not plain URL characters. Existing `%XX` escapes survive (`%` is
/// safe), so an already-encoded query string goes through unchanged.
pub(crate) fn iri_to_uri(iri: &str) -> String {
    let mut out = String::with_capacity(iri.len());
    for &byte in iri.as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9'
            | b'-' | b'.' | b'_' | b'~'
            | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'='
            | b':' | b'@' | b'/' | b'?' | b'#' | b'[' | b']' | b'%' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `urllib.parse.unquote(string)`: percent-decode into UTF-8 (invalid escapes
/// stay as they are; invalid UTF-8 is replaced, like werkzeug's decoder).
pub(crate) fn unquote(string: &str) -> String {
    percent_decode(string, false)
}

/// `urllib.parse.unquote_plus(string)`: like [`unquote`] and `+` means space
/// (the form/query encoding).
pub(crate) fn unquote_plus(string: &str) -> String {
    percent_decode(string, true)
}

/// The shared decoder of [`unquote`] / [`unquote_plus`].
fn percent_decode(string: &str, plus_as_space: bool) -> String {
    let bytes = string.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|hex| u8::from_str_radix(hex, 16).ok());
                match hex {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `parsed.decode_query()` (werkzeug): the query string as an ordered map
/// (`parse_qsl` with blank values kept; a repeated key keeps its first value,
/// like the port's `Object` stands in for a `MultiDict`).
pub(crate) fn decode_query(query: &str) -> Object {
    let mut out = Object::new();
    for part in query.split('&') {
        if part.is_empty() {
            continue;
        }
        let (key, value) = match part.split_once('=') {
            Some((key, value)) => (key, value),
            None => (part, ""),
        };
        out.entry(unquote_plus(key)).or_insert(Value::from(unquote_plus(value)));
    }
    out
}

/// `werkzeug.urls.url_parse(url)` split into its base and its query: the
/// `parsed.replace(query=...).to_url()` dance only swaps the query, so the
/// port keeps the base verbatim and rebuilds the tail.
pub(crate) fn url_split_query(url: &str) -> (String, Option<String>) {
    match url.split_once('?') {
        Some((base, query)) => (base.to_string(), Some(query.to_string())),
        None => (url.to_string(), None),
    }
}

/// `str.isdigit()` for the ASCII digits the routing paths carry.
pub(crate) fn is_digit(string: &str) -> bool {
    !string.is_empty() && string.chars().all(|c| c.is_ascii_digit())
}

/// `request.httprequest.base_url`: the scheme (assumed `http`, like the
/// http-core port of the raw request) with the host of the request.
pub(crate) fn base_url(request: &Request) -> String {
    format!("http://{}", request.httprequest().host().unwrap_or_default())
}

/// `request.httprequest.url`: the full URL (base URL + full path).
pub(crate) fn full_url(request: &Request) -> String {
    format!("http://{}{}", request.httprequest().host().unwrap_or_default(), request.httprequest().full_path())
}

/// `og_title_from_path(env, path)`: the title of an /odoo path, from the name
/// of the action it ends on (or `"Odoo"`).
pub async fn og_title_from_path(env: &odoo_orm::environments::Environment, path: &str) -> String {
    if path.is_empty() {
        return "Odoo".to_string();
    }
    let odoo_path = urlsplit_path(path);
    let odoo_path = odoo_path.strip_prefix("/odoo").unwrap_or(&odoo_path);
    if odoo_path.is_empty() || odoo_path == "/" {
        return "Odoo".to_string();
    }
    let title: OdooResult<String> = async {
        // Python: `get_action_triples(env(su=True), odoo_path)`
        let su_env = env.derived(None, None, Some(true))?;
        let triples = get_action_triples(&su_env, odoo_path, 0).await?;
        if triples.is_empty() {
            return Ok("Odoo".to_string());
        }
        let (_, action, _) = triples.last().unwrap();
        let name = action.get("name").await?;
        Ok(if name.is_truthy() { name.to_string() } else { "Odoo".to_string() })
    }
    .await;
    match title {
        Ok(title) => title,
        // except ValueError: _logger.debug(...) / except Exception: _logger.warning(...)
        // — the port's error taxonomy has one internal kind for both, so the
        // warning branch stands for the two of them (see the status file).
        Err(e) => {
            logger().warning(format!("og_title_from_path failed for path {path:?}: {e}"));
            "Odoo".to_string()
        }
    }
}

/// `clean_action(action, env)`: keep only the fields of the action the web
/// client may read, plus the custom properties.
///
/// The Python version mutates `action` in place (`setdefault('type', ...)`)
/// and returns the cleaned copy; the port takes `action` mutably so the
/// `type` default is visible to the caller, like in Python.
pub async fn clean_action(
    action: &mut Object,
    env: &odoo_orm::environments::Environment,
) -> OdooResult<Object> {
    let action_type = action
        .entry("type".to_string())
        .or_insert_with(|| Value::from("ir.actions.act_window_close"))
        .clone();
    let action_type_str = action_type.as_str().unwrap_or_default().to_string();
    if action_type_str == "ir.actions.act_window" && !action.get("views").is_some_and(Value::is_truthy) {
        generate_views(action)?;
    }

    // When returning an action, keep only relevant fields/properties
    let readable_fields = ret_value(
        env.model(&action_type_str)
            .call("_get_readable_fields", &[], &Object::new())
            .await?,
    )?;
    let readable_fields: HashSet<String> = readable_fields
        .as_slice()
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let action_type_fields: HashSet<String> = match env.registry().get(&action_type_str) {
        Some(class) => class.fields.keys().cloned().collect(),
        None => HashSet::new(),
    };

    // The dict comprehension and the custom-properties warning of the Python
    // function, factored out of the model calls so that they can be tested
    // without a registry (the snapshot `Records::call` of this unit is not
    // implemented yet).
    let (cleaned_action, custom_properties) = clean_action_fields(action, &readable_fields, &action_type_fields);

    // Warn about custom properties fields, because use is discouraged
    if !custom_properties.is_empty() {
        let action_name = action
            .get("name")
            .filter(|name| name.is_truthy())
            .cloned()
            .unwrap_or_else(|| Value::Object(action.clone()));
        let custom_properties = custom_properties
            .iter()
            .map(|name| Value::from(name.as_str()).py_repr())
            .collect::<Vec<_>>()
            .join(", ");
        logger().warning(format!(
            "Action {} contains custom properties {}. Passing them via the `params` or `context` \
             properties is recommended instead",
            action_name.py_repr(),
            custom_properties,
        ));
    }

    Ok(cleaned_action)
}

/// The `cleaned_action` comprehension of `clean_action` and the names of the
/// custom properties (the keys that are neither readable fields nor fields of
/// the action type), in insertion order.
fn clean_action_fields(
    action: &Object,
    readable_fields: &HashSet<String>,
    action_type_fields: &HashSet<String>,
) -> (Object, Vec<String>) {
    let cleaned_action: Object = action
        .iter()
        // keep allowed fields and custom properties fields
        .filter(|(field, _)| readable_fields.contains(*field) || !action_type_fields.contains(*field))
        .map(|(field, value)| (field.clone(), value.clone()))
        .collect();
    let custom_properties: Vec<String> = action
        .keys()
        .filter(|field| !readable_fields.contains(field.as_str()) && !action_type_fields.contains(field.as_str()))
        .cloned()
        .collect();
    (cleaned_action, custom_properties)
}

/// `ensure_db(redirect='/web/database/selector', db=None)`: make sure an
/// auth='none' route works on a legitimate database, redirecting the client
/// where needed.
///
/// This helper should be used in web client auth="none" routes if those
/// routes need a db to work with. If the heuristics does not find any
/// database, then the users will be redirected to db selector or any url
/// specified by `redirect` argument. If the db is taken out of a query
/// parameter, it will be checked against `http.router.db_filter()` in order
/// to ensure it's legit and thus avoid db forgering that could lead to xss
/// attacks.
///
/// Python aborts the request with the redirect response (`werkzeug.exceptions
/// .abort(request.redirect(...))`); the port's error taxonomy cannot carry a
/// response, so the redirect comes back as `Ok(Some(response))` for the
/// caller to return, and `Ok(None)` means "continue" (see the status file).
pub async fn ensure_db(redirect: Option<&str>, db: Option<String>) -> OdooResult<Option<Response>> {
    let redirect = redirect.unwrap_or("/web/database/selector");
    let request = root::request();

    let mut db = match db {
        Some(db) => Some(db),
        None => {
            // db = request.params.get('db') and request.params.get('db').strip()
            request
                .params()
                .and_then(|params| params.get("db").cloned())
                .filter(Value::is_truthy)
                .map(|value| value.to_string().trim().to_string())
        }
    };

    // Ensure db is legit
    if let Some(name) = db.clone().filter(|name| !name.is_empty()) {
        if !db_filter(&[name.clone()], None).await?.contains(&name) {
            db = None;
        }
    }

    let session_db_truthy = request.session().db().is_truthy();
    if db.clone().filter(|name| !name.is_empty()).is_some() && !session_db_truthy {
        // User asked a specific database on a new session.
        // That mean the nodb router has been used to find the route
        // Depending on installed module in the database, the rendering of the page
        // may depend on data injected by the database route dispatcher.
        // Thus, we redirect the user to the same page but with the session cookie set.
        // This will force using the database route dispatcher...
        let r = request.httprequest();
        let mut url_redirect = base_url(&request);
        if !r.query_string().is_empty() {
            let query_string = iri_to_uri(&r.query_string());
            url_redirect = format!("{url_redirect}?{query_string}");
        }
        let mut session = request.session();
        session.set_db(db.clone().unwrap_or_default());
        request.set_session(session);
        let response = request.redirect(&url_redirect, 302, true).await?;
        return Ok(Some(response));
    }

    // if db not provided, use the session one
    if db.clone().filter(|name| !name.is_empty()).is_none() && session_db_truthy {
        let session_db = request.session().db().to_string();
        if db_filter(&[session_db.clone()], None).await?.contains(&session_db) {
            db = Some(session_db);
        }
    }

    // if no database provided and no database in session, use monodb
    if db.clone().filter(|name| !name.is_empty()).is_none() {
        let all_dbs = db_list(true, None).await?;
        if all_dbs.len() == 1 {
            db = Some(all_dbs.into_iter().next().unwrap());
        }
    }

    // if no db can be found til here, send to the database selector
    // the database selector will redirect to database manager if needed
    let db = match db.filter(|name| !name.is_empty()) {
        Some(db) => db,
        None => {
            let response = request.redirect(redirect, 303, true).await?;
            return Ok(Some(response));
        }
    };

    // always switch the session to the computed db
    if request.session().db().as_str() != Some(db.as_str()) {
        let mut session = odoo_http::session::session_store().new_session();
        session.update(&odoo_http::session::get_default_session());
        session.set("db", db);
        let lang = request.default_lang();
        session.context_mut()?.insert("lang".into(), Value::from(lang));
        request.set_session(session.clone());
        request.set_session_id(session.sid());
        let url = full_url(&request);
        let response = request.redirect(&url, 302, true).await?;
        return Ok(Some(response));
    }
    Ok(None)
}

/// `generate_views(action)`: build the `views` key of an action from its
/// `view_mode` and `view_id`.
///
/// While the server generates a sequence called "views" computing
/// dependencies between a bunch of stuff for views coming directly from the
/// database (the ``ir.actions.act_window model``), it's also possible for
/// e.g. buttons to return custom view dictionaries generated on the fly.
///
/// In that case, there is no ``views`` key available on the action.
///
/// Since the web client relies on ``action['views']``, generate it here from
/// ``view_mode`` and ``view_id``.
///
/// Currently handles two different cases:
///
/// * no view_id, multiple view_mode
/// * single view_id, single view_mode
///
/// :param dict action: action descriptor dictionary to generate a views key for
pub fn generate_views(action: &mut Object) -> OdooResult<()> {
    let mut view_id = action.get("view_id").filter(|value| value.is_truthy()).cloned().unwrap_or(Value::Bool(false));
    if matches!(view_id, Value::Array(_) | Value::Tuple(_)) {
        view_id = view_id.idx(0).cloned().unwrap_or(Value::Bool(false));
    }

    // providing at least one view mode is a requirement, not an option
    // (`action['view_mode']` — a missing key is a `KeyError`)
    let view_mode = action
        .get("view_mode")
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("KeyError: 'view_mode'"))?;
    let view_modes: Vec<&str> = view_mode.split(',').collect();

    if view_modes.len() > 1 {
        if view_id.is_truthy() {
            return Err(OdooError::internal(format!(
                "Non-db action dictionaries should provide either multiple view modes or a single \
                 view mode and an optional view id.\n\n Got view modes {view_modes:?} and view id \
                 {} for action {}",
                view_id.py_repr(),
                Value::Object(action.clone()).py_repr(),
            )));
        }
        let views: Vec<Value> = view_modes
            .iter()
            .map(|mode| Value::from((Value::Bool(false), Value::from(*mode))))
            .collect();
        action.insert("views".into(), Value::from(views));
        return Ok(());
    }
    action.insert(
        "views".into(),
        Value::from(vec![Value::from((view_id, Value::from(view_modes[0])))]),
    );
    Ok(())
}

/// `get_action(env, path_part)`: get an `ir.actions.actions()` record given an
/// action typically found in a "/odoo"-like url.
///
/// The action can take one of the following forms:
///
/// * "action-" followed by a record id
/// * "action-" followed by a xmlid
/// * "m-" followed by a model name (act_window's res_model)
/// * a dotted model name (act_window's res_model)
/// * a path (ir.action's path)
pub async fn get_action(env: &odoo_orm::environments::Environment, path_part: &str) -> OdooResult<Records> {
    let actions = env.model("ir.actions.actions");

    let mut action = if let Some(someid) = path_part.strip_prefix("action-") {
        if is_digit(someid) {
            // record id
            let id: i64 = someid
                .parse()
                .map_err(|e| OdooError::internal(format!("invalid action id {someid:?}: {e}")))?;
            super::records_exists(&actions.sudo(true).browse(vec![Id::Db(id)])).await?
        } else if someid.contains('.') {
            // xml id
            match env.ref_(someid, false).await? {
                Some(action) if action.model_name().starts_with("ir.actions") => action,
                _ => actions.clone(),
            }
        } else {
            actions.clone()
        }
    } else if path_part.starts_with("m-") || path_part.contains('.') {
        let model = path_part.strip_prefix("m-").unwrap_or(path_part);
        // `model in env and not env[model]._abstract`
        let is_concrete_model = env.contains_model(model)
            && !env
                .registry()
                .get(model)
                .map(|class| class.is_abstract())
                .unwrap_or(true);
        if is_concrete_model {
            let act_window = env.model("ir.actions.act_window").sudo(true);
            let found = super::records_search(
                &act_window,
                v!([v!(["res_model", "=", model])]),
                0,
                Some(1),
                None,
            )
            .await?;
            if !found.is_empty() {
                found
            } else {
                // `env['ir.actions.act_window'].new(env[model].get_record_default_action())`
                let defaults = ret_value(
                    env.model(model).call("get_record_default_action", &[], &Object::new()).await?,
                )?;
                let defaults = defaults
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("get_record_default_action did not return a dict"))?;
                act_window.new_record(defaults, None, None).await?
            }
        } else {
            actions.clone()
        }
    } else {
        super::records_search(&actions.sudo(true), v!([v!(["path", "=", path_part])]), 0, None, None).await?
    };

    if !action.is_empty() && action.model_name() == "ir.actions.actions" {
        // `action.read(['type'])[0]['type']`
        let read = ret_value(action.call("read", &[v!([v!(["type"])])], &Object::new()).await?)?;
        let action_type = read
            .idx(0)
            .and_then(|row| row.get("type").cloned())
            .ok_or_else(|| OdooError::internal("KeyError: 'type'"))?;
        action = env
            .model(action_type.as_str().unwrap_or_default())
            .browse(vec![action.id()?]);
    }

    Ok(action)
}

/// `get_action_triples(env, path, start_pos=0)`: extract the triples
/// `(active_id, action, record_id)` from a "/odoo"-like path.
///
/// The Python version is a generator; the port returns the collected triples
/// (the callers iterate it fully, and a `ValueError` — an internal error
/// here — is what makes a path invalid).
///
/// ```text
/// >>> env = ...
/// >>> list(get_action_triples(env, "/all-tasks/5/project.project/1/tasks"))
/// [
///     # active_id, action,                     record_id
///     ( None,      ir.actions.act_window(...), 5         ), # all-tasks
///     ( 5,         ir.actions.act_window(...), 1         ), # project.project
///     ( 1,         ir.actions.act_window(...), None      ), # tasks
/// ]
/// ```
pub async fn get_action_triples(
    env: &odoo_orm::environments::Environment,
    path: &str,
    start_pos: i64,
) -> OdooResult<Vec<(Value, Records, Value)>> {
    let mut parts: VecDeque<&str> = path.trim_matches('/').split('/').collect();
    let mut triples = Vec::new();
    let mut active_id: Value = null;

    while let Some(action_name) = parts.pop_front() {
        // Python: `if not parts: raise ValueError(...)` — unreachable behind
        // the `while parts:` loop, dropped.
        let action = get_action(env, action_name).await?;
        if action.is_empty() {
            let word = path.matches('/').count() as i64 - parts.len() as i64 + start_pos;
            return Err(OdooError::internal(format!(
                "expected action at word {word} but found \u{201c}{action_name}\u{201d}"
            )));
        }

        let mut record_id: Value = null;
        if let Some(head) = parts.front().copied() {
            if head == "new" {
                parts.pop_front();
                // record_id stays None
            } else if is_digit(head) {
                let id: i64 = parts
                    .pop_front()
                    .unwrap()
                    .parse()
                    .map_err(|e| OdooError::internal(format!("invalid record id {head:?}: {e}")))?;
                record_id = Value::from(id);
            }
        }

        triples.push((active_id.clone(), action, record_id.clone()));

        if parts.len() > 1 && parts.front().is_some_and(|head| is_digit(head)) {
            // new active id
            let id: i64 = parts
                .pop_front()
                .unwrap()
                .parse()
                .map_err(|e| OdooError::internal(format!("invalid active id: {e}")))?;
            active_id = Value::from(id);
        } else if record_id.is_truthy() {
            active_id = record_id;
        }
    }

    Ok(triples)
}

/// `_get_login_redirect_url(uid, redirect=None)`: decide if the user requires
/// a specific post-login redirect, e.g. for 2FA, or if they are fully logged
/// and can proceed to the requested URL.
pub async fn _get_login_redirect_url(uid: i64, redirect: Option<&str>) -> OdooResult<String> {
    let request = root::request();
    if request.session().uid().is_truthy() {
        // fully logged
        return Ok(match redirect {
            Some(redirect) => redirect.to_string(),
            None => {
                // `'/odoo' if is_user_internal(request.session.uid) else '/web/login_successful'`
                match request.session().uid_opt() {
                    Some(uid) if is_user_internal(uid).await? => "/odoo".to_string(),
                    _ => "/web/login_successful".to_string(),
                }
            }
        });
    }

    // partial session (MFA)
    let env = request.env()?.derived(Some(uid), None, None)?;
    let url = ret_value(
        env.model("res.users")
            .browse(vec![Id::Db(uid)])
            .call("_mfa_url", &[], &Object::new())
            .await?,
    )?;
    let Some(redirect) = redirect else {
        // Python returns the url as is (possibly `None`); the port stringifies
        // the value (`str(None)` is `"None"`, see the status file).
        return Ok(url.to_string());
    };

    let (base, query) = url_split_query(&url.to_string());
    let mut qs = decode_query(query.as_deref().unwrap_or_default());
    qs.insert("redirect".into(), Value::from(redirect));
    let encoded = url_encode(&qs);
    Ok(if encoded.is_empty() { base } else { format!("{base}?{encoded}") })
}

/// `is_user_internal(uid)`: whether the user is an internal (employee) user.
pub async fn is_user_internal(uid: i64) -> OdooResult<bool> {
    let request = root::request();
    // Python `browse(0)` is the empty recordset; the port's `browse` refuses a
    // `Db(0)` id, and `_is_internal()` of the empty recordset is falsy.
    if uid == 0 {
        return Ok(false);
    }
    let internal = ret_value(
        request
            .env()?
            .model("res.users")
            .browse(vec![Id::Db(uid)])
            .call("_is_internal", &[], &Object::new())
            .await?,
    )?;
    Ok(internal.is_truthy())
}

/// `_local_web_translations(trans_file)`: the JS translations of a `.po`
/// file, as `{'id', 'string'}` dicts (`None` when the file cannot be read).
pub fn _local_web_translations(trans_file: &str) -> OdooResult<Option<Vec<Object>>> {
    let mut messages: Vec<Object> = Vec::new();
    // try: file_open(trans_file, filter_ext=('.po')) ... except Exception: return None
    let mut t_file = match odoo_tools::misc::file_open(trans_file, "r", &[".po"], &[]) {
        Ok(t_file) => t_file,
        Err(_) => return Ok(None),
    };
    // po = babel.messages.pofile.read_po(t_file); every read or parse error
    // makes the Python return None
    let mut content = String::new();
    if t_file.read_to_string(&mut content).is_err() {
        return Ok(None);
    }
    let Ok(po) = odoo_tools::pofile::PoFile::parse(&content) else {
        return Ok(None);
    };
    for entry in &po.entries {
        // x.id: the msgid, or the (msgid, msgid_plural) tuple of a plural
        // entry; x.string: the msgstr, or the tuple of the plural forms. A
        // tuple is always truthy in Python, a string only when non-empty.
        let plural = !entry.msgid_plural.is_empty();
        let id = if plural {
            Value::from((entry.msgid.as_str(), entry.msgid_plural.as_str()))
        } else {
            Value::from(entry.msgid.as_str())
        };
        let string = if plural {
            let mut indexes: Vec<i64> = entry.msgstr_plural.keys().copied().collect();
            indexes.sort();
            let strings: Vec<Value> = indexes
                .into_iter()
                .map(|index| Value::from(entry.msgstr_plural[&index].as_str()))
                .collect();
            Value::from_vec(strings)
        } else {
            Value::from(entry.msgstr.as_str())
        };
        let id_truthy = if plural { true } else { !entry.msgid.is_empty() };
        let string_truthy =
            if plural { !entry.msgstr_plural.is_empty() } else { !entry.msgstr.is_empty() };
        // x.auto_comments: the `#.` comment lines (babel strips the prefix;
        // here `entry.comment` holds them '\n'-joined)
        let has_js_comment =
            entry.comment.split('\n').any(|comment| comment == JAVASCRIPT_TRANSLATION_COMMENT);
        if id_truthy && string_truthy && has_js_comment {
            let mut message = Object::new();
            message.insert("id".to_string(), id);
            message.insert("string".to_string(), string);
            messages.push(message);
        }
    }
    Ok(Some(messages))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// Python `[(False, mode), ...]` — a list of tuples.
    fn views_pairs(pairs: &[(Value, Value)]) -> Value {
        Value::from(pairs.iter().map(|(view_id, mode)| Value::from((view_id.clone(), mode.clone()))).collect::<Vec<_>>())
    }

    /// `generate_views`: multiple view modes without a view id.
    #[test]
    fn test_generate_views_multi_mode() {
        let mut action = vals! {"view_mode": "kanban,list,form"};
        generate_views(&mut action).unwrap();
        let views = action.get("views").unwrap().clone();
        let expected = views_pairs(&[
            (Value::Bool(false), Value::from("kanban")),
            (Value::Bool(false), Value::from("list")),
            (Value::Bool(false), Value::from("form")),
        ]);
        assert_eq!(views, expected);
    }

    /// `generate_views`: a single view mode with an optional view id.
    #[test]
    fn test_generate_views_single_mode() {
        let mut action = vals! {"view_mode": "list", "view_id": 42};
        generate_views(&mut action).unwrap();
        assert_eq!(action.get("views").unwrap(), &views_pairs(&[(Value::from(42), Value::from("list"))]));
    }

    /// `generate_views`: a list view id takes its first element.
    #[test]
    fn test_generate_views_list_view_id() {
        let mut action = vals! {"view_mode": "form", "view_id": v!([7, 9])};
        generate_views(&mut action).unwrap();
        assert_eq!(action.get("views").unwrap(), &views_pairs(&[(Value::from(7), Value::from("form"))]));
    }

    /// `generate_views`: several view modes with a view id is a `ValueError`.
    #[test]
    fn test_generate_views_conflict() {
        let mut action = vals! {"view_mode": "kanban,list", "view_id": 3};
        assert!(generate_views(&mut action).is_err());
    }

    /// `generate_views` without a `view_mode` key: `KeyError`.
    #[test]
    fn test_generate_views_missing_view_mode() {
        let mut action = Object::new();
        assert!(generate_views(&mut action).is_err());
    }

    /// The `clean_action_fields` comprehension: keeps the readable fields and
    /// the custom properties, drops the fields of the action type that are
    /// not readable, and reports the custom properties.
    #[test]
    fn test_clean_action_fields() {
        let action = vals! {
            "type": "ir.actions.act_window",
            "name": "My action",
            "custom_prop": 1,
            "hidden": 2,
        };
        let readable_fields: HashSet<String> = ["name", "type", "views"].iter().map(|s| s.to_string()).collect();
        let action_type_fields: HashSet<String> =
            ["id", "name", "type", "views", "view_mode", "hidden"].iter().map(|s| s.to_string()).collect();
        let (cleaned, custom_properties) = clean_action_fields(&action, &readable_fields, &action_type_fields);
        // `type`, `name` (readable) and `custom_prop` (custom) survive;
        // `hidden` is a field of the model but not readable.
        assert_eq!(cleaned.get("type").and_then(Value::as_str), Some("ir.actions.act_window"));
        assert_eq!(cleaned.get("name").and_then(Value::as_str), Some("My action"));
        assert!(cleaned.contains_key("custom_prop"));
        assert!(!cleaned.contains_key("hidden"));
        assert_eq!(custom_properties, vec!["custom_prop".to_string()]);
    }

    /// The comprehension keeps a key that belongs to neither set (a custom
    /// property) and reports it once.
    #[test]
    fn test_clean_action_fields_all_readable() {
        let action = vals! {"type": "ir.actions.act_window", "name": "x"};
        let readable_fields: HashSet<String> = ["name", "type"].iter().map(|s| s.to_string()).collect();
        let action_type_fields: HashSet<String> = HashSet::new();
        let (cleaned, custom_properties) = clean_action_fields(&action, &readable_fields, &action_type_fields);
        assert_eq!(cleaned.len(), 2);
        // `type` is readable, `name` too: no custom property
        assert!(custom_properties.is_empty());
    }

    /// `urlsplit_path`: the path component of relative and absolute URLs.
    #[test]
    fn test_urlsplit_path() {
        assert_eq!(urlsplit_path("/odoo/action-5"), "/odoo/action-5");
        assert_eq!(urlsplit_path("/odoo/x?mode=list#frag"), "/odoo/x");
        assert_eq!(urlsplit_path("https://example.com:8069/odoo/action-1?a=b"), "/odoo/action-1");
        assert_eq!(urlsplit_path("https://example.com"), "");
        assert_eq!(urlsplit_path(""), "");
    }

    /// `urlsplit_hostname`: the host without port, userinfo, or IPv6 braces.
    #[test]
    fn test_urlsplit_hostname() {
        assert_eq!(urlsplit_hostname("http://example.com:8069/web"), Some("example.com".to_string()));
        assert_eq!(urlsplit_hostname("https://user@host.example/x"), Some("host.example".to_string()));
        assert_eq!(urlsplit_hostname("http://[::1]:8069/web"), Some("::1".to_string()));
        assert_eq!(urlsplit_hostname("http://Example.COM/x"), Some("example.com".to_string()));
        assert_eq!(urlsplit_hostname("/relative"), None);
    }

    /// `iri_to_uri`: ASCII query strings pass through, non-ASCII bytes are
    /// percent-encoded.
    #[test]
    fn test_iri_to_uri() {
        assert_eq!(iri_to_uri("mode=list&page=2"), "mode=list&page=2");
        assert_eq!(iri_to_uri("already%20encoded"), "already%20encoded");
        assert_eq!(iri_to_uri("caf\u{e9}=uni"), "caf%C3%A9=uni");
        assert_eq!(iri_to_uri("a b"), "a%20b");
    }

    /// `unquote` / `unquote_plus`: percent escapes and the `+` of queries.
    #[test]
    fn test_unquote() {
        assert_eq!(unquote("%2Fodoo%2Fx"), "/odoo/x");
        assert_eq!(unquote("caf%C3%A9"), "caf\u{e9}");
        assert_eq!(unquote("bad%2"), "bad%2");
        assert_eq!(unquote_plus("two+words%21"), "two words!");
        assert_eq!(unquote("keep+plus"), "keep+plus");
    }

    /// `decode_query`: the query string as an ordered map.
    #[test]
    fn test_decode_query() {
        let qs = decode_query("a=1&b=two+words&c&d=%2Fx&e=1&e=2");
        assert_eq!(qs.get("a").and_then(Value::as_str), Some("1"));
        assert_eq!(qs.get("b").and_then(Value::as_str), Some("two words"));
        assert_eq!(qs.get("c").and_then(Value::as_str), Some(""));
        assert_eq!(qs.get("d").and_then(Value::as_str), Some("/x"));
        // repeated key: the first value wins
        assert_eq!(qs.get("e").and_then(Value::as_str), Some("1"));
    }

    /// `url_split_query`: the base and the query of a URL.
    #[test]
    fn test_url_split_query() {
        assert_eq!(url_split_query("/web/login?a=1"), ("/web/login".to_string(), Some("a=1".to_string())));
        assert_eq!(url_split_query("/web/login"), ("/web/login".to_string(), None));
    }

    /// `is_digit`: the ASCII `str.isdigit` used by the path parser.
    #[test]
    fn test_is_digit() {
        assert!(is_digit("5"));
        assert!(is_digit("123"));
        assert!(!is_digit(""));
        assert!(!is_digit("5a"));
        assert!(!is_digit("-5"));
    }

    /// `_local_web_translations`: the `odoo-javascript` entries of a `.po`
    /// file become `{'id', 'string'}` dicts (untranslated entries and entries
    /// without the comment are dropped); a missing file is `None`, like the
    /// Python `except` branch.
    #[test]
    fn test_local_web_translations() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let po_path = dir.path().join("web_translations_test.po");
        std::fs::write(
            &po_path,
            "#. module: web\n#. odoo-javascript\n#: code:addons/web/static/src/x.js:0\nmsgid \"Hello\"\nmsgstr \"Bonjour\"\n\n#. module: web\nmsgid \"Model term\"\nmsgstr \"Non JS\"\n\n#. module: web\n#. odoo-javascript\nmsgid \"Untranslated\"\nmsgstr \"\"\n",
        )
        .unwrap();
        let messages =
            _local_web_translations(&po_path.to_string_lossy()).unwrap().expect("messages");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].get("id").and_then(Value::as_str), Some("Hello"));
        assert_eq!(messages[0].get("string").and_then(Value::as_str), Some("Bonjour"));
        // a missing (or unreadable) file: `None`
        assert!(_local_web_translations("no/such/file.po").unwrap().is_none());
    }
}
