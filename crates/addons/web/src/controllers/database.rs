//! Port of `odoo/addons/web/controllers/database.py` (unit web-ctl-database).
//!
//! The `Database` controller of the database manager: the selector and
//! manager pages and the create/duplicate/drop/rename/backup/restore/
//! change_password/list endpoints, plus the module-level helpers
//! (`list_db_incompatible`, `list_countries`, `scan_languages`,
//! `_render_template`, `_render_exception`, `verify_access`).
//!
//! The Python file leans on `odoo.modules.db` (the database operations and
//! the two `verify_*` guards) and on `odoo.http.router.db_list` /
//! `db_filter`. Those live in other porting units (modules-db, http-routing)
//! and are not dependencies of this unit crate, so they are ported below as
//! well; the integrator replaces the local versions with the canonical ones
//! (see "For the integrator" in the status file). The template rendering of
//! the database manager pages is a `todo!()`: the qweb engine (`ir_qweb
//! .render`, base addon) does not exist yet, while the whole rendering
//! context is built exactly like the Python does.
//!
//! `web/controllers/json.py` is ported in the [`json`] submodule.

// The submodule of `database.py`: the unit scratch crate includes this file
// through a `#[path]` attribute, under which the child-module lookup does not
// use the `database/` subdirectory -- name the file explicitly (this is also
// where the real crate resolves it).
#[path = "database/json.rs"]
pub mod json;

use std::io::Read as _;
use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db;
use odoo_http::requestlib::Request;
use regex::Regex;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, BoxedHandler, Readonly, Route, RouteArgs, RouteType};
use odoo_tools::misc::{file_open, str2bool};
use odoo_tools::xml_utils::{XmlTree, XmlNode};

/// `odoo.modules.db.DB_NAME_RE`: `re.compile(r'^[a-zA-Z0-9][a-zA-Z0-9_.-]+$')`.
pub const DB_NAME_RE: &str = r"^[a-zA-Z0-9][a-zA-Z0-9_.-]+$";

/// `odoo.modules.db.DB_NAME_RE.fullmatch(name)`, for the pattern
/// [`DB_NAME_RE`] (the `regex` crate is not a dependency of this unit, so the
/// pattern is matched by hand -- first char alphanumeric, then at least one
/// of the class `[a-zA-Z0-9_.-]`).
pub fn db_name_re_fullmatch(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    let rest = chars.as_str();
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// `re.escape(string)` (Python 3.7+): escape the special characters with a
/// backslash (the exact `_special_chars_map` of `Lib/re/__init__.py`).
pub(crate) fn re_escape(string: &str) -> String {
    let mut out = String::with_capacity(string.len());
    for c in string.chars() {
        if matches!(
            c,
            '(' | ')' | '[' | ']' | '{' | '}' | '?' | '*' | '+' | '-' | '|' | '^' | '$' | '\\' | '.' | '&'
                | '~' | '#' | ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The message of the naming-issue `UnprocessableEntity` (database.py:162).
const DB_NAMING_ISSUE: &str = "Houston, we have a database naming issue! Make sure you only use \
     letters, numbers, underscores, hyphens, or dots in the database name, and you'll be golden.";

/// `_logger = logging.getLogger(__name__)`.
fn logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.web.controllers.database")
}

/// `request.httprequest.environ.get('HTTP_HOST', '')`: the Host header of the
/// current request (the Python global `request`), empty outside a request.
pub(crate) fn current_host() -> Option<String> {
    odoo_http::root::request_opt().and_then(|req| req.header("host"))
}

//
// Helpers ported from `odoo/modules/db.py` (the canonical Rust port is
// `crates/core/odoo-modules/src/db.rs`, not a dependency of this unit).
//

/// `psycopg2.errors.OperationalError` for the operations that can only fail
/// on the connection phase: in the Rust connector every `OdooError::Sql`
/// raised by a connect attempt is a connection failure.
fn is_operational_error(e: &OdooError) -> bool {
    matches!(e, OdooError::Sql(_))
}

/// `with closing(cr) as cr:` -- run `body`, then close the cursor in all
/// cases (`contextlib.closing` closes without committing).
async fn closing_cr<F, Fut, T>(cr: &sql_db::Cursor, body: F) -> OdooResult<T>
where
    F: FnOnce(sql_db::Cursor) -> Fut,
    Fut: std::future::Future<Output = OdooResult<T>>,
{
    let result = body(cr.clone()).await;
    cr.close().await?;
    result
}

/// The first column of the last query, as strings.
async fn fetch_first_column(cr: &sql_db::Cursor) -> OdooResult<Vec<String>> {
    cr.fetchall()
        .await?
        .into_iter()
        .map(|mut row| match row.drain(..).next() {
            Some(Value::Str(s)) => Ok(s),
            Some(value) => Err(OdooError::internal(format!("expected a string column value, got {value}"))),
            None => Err(OdooError::internal("empty row")),
        })
        .collect()
}

/// `verify_db_management_enabled()` (modules/db.py:253): verify that the
/// database manager is enabled in the configuration (`--no-database-list` /
/// `list_db=0` disable it).
fn verify_db_management_enabled() -> OdooResult<()> {
    if !odoo::config::config().list_db {
        let e = "Database management functions blocked, admin disabled database listing.";
        return Err(OdooError::AccessDenied(e.to_string()));
    }
    Ok(())
}

/// `verify_admin_password(passwd)` (modules/db.py:264): verify that the admin
/// password matches the one saved in the odoorc configuration file. Raises an
/// `AccessDenied` when the verification fails.
fn verify_admin_password(passwd: &str) -> OdooResult<()> {
    let mut cfg = (*odoo::config::config()).clone();
    let stored_hash_before = cfg.admin_passwd.clone();
    if passwd.is_empty() || !cfg.verify_admin_password(passwd) {
        let e = "Database management function blocked, bad admin password.";
        return Err(OdooError::AccessDenied(e.to_string()));
    }
    if cfg.admin_passwd != stored_hash_before {
        // config.verify_admin_password() may update the stored hash (the
        // deprecated plaintext scheme is re-hashed); keep that update.
        odoo::config::set_config(cfg);
    }
    Ok(())
}

/// `list_dbs(force=False)` (modules/db.py:714): the names of the databases
/// the current user owns, sorted, without the templates.
pub async fn list_dbs(force: bool) -> OdooResult<Vec<String>> {
    if !force {
        verify_db_management_enabled()?;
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
    let db = sql_db::db_connect(&db_system, false, false)?;
    let cr = db.cursor(None).await?;
    let listed = closing_cr(&cr, |cr| async move {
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
        fetch_first_column(&cr).await
    })
    .await;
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

//
// Helpers ported from `odoo/http/router.py` (unit http-routing).
//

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
        let dbfilter_re = Regex::new(&pattern)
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

//
// The module-level functions of database.py.
//

/// `list_db_incompatible(databases)` (database.py:32): check a list of
/// databases if they are compatible with this version of Odoo.
///
/// :param databases: A list of existing Postgresql databases.
/// :returns: A sub-list of incompatible databases.
pub async fn list_db_incompatible(databases: &[String]) -> OdooResult<Vec<String>> {
    let mut incompatible_databases = Vec::new();
    for database_name in databases {
        // db_connect(database_name, readonly=True).cursor()
        let db = sql_db::db_connect(database_name, false, true)?;
        let cr = db.cursor(None).await?;
        let incompatible = if odoo_tools::sql::table_exists(&cr, "ir_module_module").await? {
            cr.execute("SELECT latest_version FROM ir_module_module WHERE name=%s", &[Value::from("base")])
                .await?;
            let base_version = cr.fetchone().await?;
            match base_version {
                None => true,
                Some(row) if !row.first().map(Value::is_truthy).unwrap_or(false) => true,
                Some(row) => {
                    // e.g. 19.1.1.3 -> 19.1
                    let version = row[0].as_str().unwrap_or_default();
                    let local_version = version.split('.').take(2).collect::<Vec<_>>().join(".");
                    local_version != odoo::release::SERIES
                }
            }
        } else {
            true
        };
        cr.close().await?;
        // don't put the connection back in the pool as we may check many
        // different databases
        if incompatible {
            incompatible_databases.push(database_name.clone());
        }
    }
    Ok(incompatible_databases)
}

/// `list_countries()` (database.py:64): the `(code, name)` pairs of
/// `base/data/res_country_data.xml`, sorted by name.
pub fn list_countries() -> OdooResult<Vec<(String, String)>> {
    let path = odoo::config::config().root_path().join("addons/base/data/res_country_data.xml");
    let content = std::fs::read_to_string(&path)
        .map_err(|e| OdooError::internal(format!("cannot read {}: {e}", path.display())))?;
    parse_countries(&content)
}

/// The parse loop of `list_countries`: the `(code, name)` pairs of the
/// `res.country` records of the data file, sorted by name (a separate
/// function so it can be tested without the source tree).
fn parse_countries(content: &str) -> OdooResult<Vec<(String, String)>> {
    let tree = XmlTree::parse_str(content)?;
    let root = tree.root_element().ok_or_else(|| OdooError::internal("empty XML document"))?;
    // root.find('data')
    let data = root
        .element_children()
        .into_iter()
        .find(|child| child.tag().as_deref() == Some("data"))
        .ok_or_else(|| OdooError::internal("no <data> element found"))?;
    let mut list_countries = Vec::new();
    // findall('record[@model="res.country"]')
    for country in data.element_children() {
        if country.tag().as_deref() != Some("record") || country.get("model") != Some("res.country") {
            continue;
        }
        let name = record_field_text(&country, "name")?;
        let code = record_field_text(&country, "code")?;
        list_countries.push((code, name));
    }
    list_countries.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(list_countries)
}

/// `country.find('field[@name="..."]').text` for a `res.country` record: the
/// text of the first direct `<field>` child with the given `name` attribute
/// (`AttributeError` of the Python when missing).
fn record_field_text(record: &XmlNode, name: &str) -> OdooResult<String> {
    let field = record
        .element_children()
        .into_iter()
        .find(|child| child.tag().as_deref() == Some("field") && child.get("name") == Some(name))
        .ok_or_else(|| OdooError::internal(format!("'NoneType' object has no attribute 'text' (field {name:?})")))?;
    field
        .text()
        .ok_or_else(|| OdooError::internal(format!("field[@name={name:?}] has no text")))
}

/// `scan_languages()` (database.py:74): all languages supported for
/// translation, read from `base/data/res.lang.csv`.
///
/// :returns: a list of (lang_code, lang_name) pairs
pub fn scan_languages() -> OdooResult<Vec<(String, String)>> {
    // read (code, name) from languages in base/data/res.lang.csv
    let mut csvfile = file_open("base/data/res.lang.csv", "r", &[], &[])?;
    let mut content = String::new();
    csvfile.read_to_string(&mut content)?;
    let mut rows = csv_rows(&content).into_iter();
    // fields = next(reader); code_index = fields.index("code") (ValueError if missing)
    let fields = rows
        .next()
        .ok_or_else(|| OdooError::internal("StopIteration: res.lang.csv is empty"))?;
    let code_index = fields
        .iter()
        .position(|field| field == "code")
        .ok_or_else(|| OdooError::internal("ValueError: 'code' is not in list"))?;
    let name_index = fields
        .iter()
        .position(|field| field == "name")
        .ok_or_else(|| OdooError::internal("ValueError: 'name' is not in list"))?;
    let mut result: Vec<(String, String)> = rows
        .map(|row| {
            (
                row.get(code_index).cloned().unwrap_or_default(),
                row.get(name_index).cloned().unwrap_or_default(),
            )
        })
        .collect();
    if result.is_empty() {
        result = vec![("en_US".to_string(), "English".to_string())];
    }
    result.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(result)
}

/// The rows of a CSV document, ported from
/// `csv.reader(csvfile, delimiter=',', quotechar='"')` (the shapes
/// `res.lang.csv` uses: quoted fields, `""` escapes, `\r\n`/`\n` separators,
/// blank lines yield empty records).
fn csv_rows(content: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false; // the current record had a quoted field
    let mut in_quotes = false;
    let mut chars = content.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else {
            match c {
                '"' => {
                    in_quotes = true;
                    quoted = true;
                }
                ',' => {
                    row.push(std::mem::take(&mut field));
                    quoted = false;
                }
                '\n' | '\r' => {
                    if c == '\r' {
                        // \r\n outside quotes is a record separator; a lone \r
                        // is data, like Python's universal-newline reader
                        if chars.peek() != Some(&'\n') {
                            field.push('\r');
                            continue;
                        }
                        chars.next();
                    }
                    let taken = std::mem::take(&mut field);
                    if row.is_empty() && taken.is_empty() && !quoted {
                        // blank line: an empty record
                        rows.push(Vec::new());
                    } else {
                        row.push(taken);
                        rows.push(std::mem::take(&mut row));
                    }
                    quoted = false;
                }
                _ => field.push(c),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() || quoted {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// `_render_template(**d)` (database.py:93): build the whole context of the
/// database-manager templates and render them with the qweb engine.
///
/// The context is built exactly like the Python; the rendering itself needs
/// `ir_qweb.render` (base addon) and is a `todo!()`.
pub async fn render_template(req: &Request, mut d: Object) -> OdooResult<String> {
    d.entry("manage".to_string()).or_insert(Value::Bool(true));
    // odoo.tools.config.verify_admin_password('admin'): whether the stored
    // password is the default 'admin' (may update the stored hash)
    let mut insecure = false;
    odoo::config::update_config(|cfg| insecure = cfg.verify_admin_password("admin"));
    d.insert("insecure".into(), Value::Bool(insecure));
    d.insert("list_db".into(), Value::Bool(odoo::config::config().list_db));
    d.insert(
        "langs".into(),
        match scan_languages() {
            Ok(langs) => Value::from_vec(langs),
            // except Exception
            Err(e) => {
                logger().error(format!("Could not read res.lang.csv\n{e:?}"));
                Value::from_vec(Vec::<Value>::new())
            }
        },
    );
    d.insert("countries".into(), Value::from_vec(list_countries()?));
    d.insert("pattern".into(), Value::from(DB_NAME_RE));
    // databases list
    match db_list(false, None).await {
        Ok(databases) => {
            let incompatible_databases = list_db_incompatible(&databases).await?;
            d.insert("databases".into(), Value::from_vec(databases.clone()));
            d.insert("incompatible_databases".into(), Value::from_vec(incompatible_databases));
        }
        // except odoo.exceptions.AccessDenied
        Err(OdooError::AccessDenied(_)) => {
            let databases = match req.db() {
                Some(db) if !db.is_empty() => Value::from_vec(vec![db]),
                _ => Value::from_vec(Vec::<Value>::new()),
            };
            d.insert("databases".into(), databases);
        }
        Err(e) => return Err(e),
    }

    // The three templates of the database manager are read from the static
    // files of the `web` addon (Python: templates['database_manager'] = ...,
    // then `load(template_name)` picks the parser for each).
    for name in [
        "database_manager.qweb.html",
        "database_manager.master_input.qweb.html",
        "database_manager.create_form.qweb.html",
    ] {
        let mut fd = file_open(&format!("web/static/src/public/{name}"), "r", &[], &[])?;
        let mut source = String::new();
        fd.read_to_string(&mut source)?;
        let _ = source;
    }
    todo!("TODO(port): web/controllers/database.py:124 renders a qweb template (ir.qweb engine not ported)")
}

/// `_render_exception(exception, **d)` (database.py:127): the error page of
/// the database manager for the given exception.
pub async fn render_exception(req: &Request, exception: &OdooError, mut d: Object) -> OdooResult<Response> {
    // http_status = getattr(exception, 'http_status', 422): every OdooError
    // has an http_status; non-HTTP Python exceptions default to 422 while the
    // port's `Internal` maps to 500 (deviation, see the status file).
    let http_status = exception.http_status();
    let path = req.path();
    // verb = request.httprequest.path.rpartition('/')[2]
    let verb = match path.rsplit_once('/') {
        Some((_before, after)) => after,
        None => path.as_str(),
    };
    let error = format!("Could not {verb} database. {}", exception.args()[0]);
    d.insert("error".into(), Value::from(error));
    let http_body = render_template(req, d).await?;
    Ok(Response::with(http_body, http_status, Default::default()))
}

/// `verify_access(master_pwd)` (database.py:135): verify the master password,
/// promoting the provided one when the stored password is still the default.
pub fn verify_access(master_pwd: &str) -> OdooResult<()> {
    verify_db_management_enabled()?;
    // odoo.tools.config.verify_admin_password('admin'): whether the stored
    // password is the default 'admin' (may update the stored hash)
    let mut insecure = false;
    odoo::config::update_config(|cfg| insecure = cfg.verify_admin_password("admin"));
    if insecure && !master_pwd.is_empty() {
        // if the .odoorc admin password is "admin", use the provided
        // master_pwd as new password.
        odoo::config::update_config(|cfg| cfg.set_admin_password(master_pwd));
        odoo::config::config().save(Some(&["admin_passwd".to_string()]))?;
    }
    verify_admin_password(master_pwd)
}

//
// The Database controller (database.py:146).
//

/// A required form parameter (Python: a missing one is a `TypeError`).
fn required<'a>(post: &'a Object, name: &str) -> OdooResult<&'a str> {
    post.str(name)
        .map_err(|_| OdooError::internal(format!("missing 1 required positional argument: {name:?}")))
}

/// `post[key]` (Python `KeyError` when missing).
fn kwarg(post: &Object, key: &str) -> OdooResult<Value> {
    post.get(key)
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// `post.get(key, False)`.
fn kwarg_or_false(post: &Object, key: &str) -> Value {
    post.get(key).cloned().unwrap_or(Value::Bool(false))
}

/// `Database.selector(**kw)` -- `/web/database/selector`.
async fn selector(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    if req.db().is_some_and(|db| !db.is_empty()) {
        req.env()?.cr().close().await?;
    }
    let body = render_template(req, vals! {"manage": false}).await?;
    Ok(Response::new(body))
}

/// `Database.manager(**kw)` -- `/web/database/manager`.
async fn manager(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    if req.db().is_some_and(|db| !db.is_empty()) {
        req.env()?.cr().close().await?;
    }
    let body = render_template(req, Object::new()).await?;
    Ok(Response::new(body))
}

/// `Database.create(self, master_pwd, name, lang, password, **post)` --
/// `/web/database/create`.
async fn create(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let post = &args.kwargs;
    let master_pwd = required(post, "master_pwd")?;
    let name = required(post, "name")?;
    let lang = required(post, "lang")?;
    let password = required(post, "password")?;
    if !db_name_re_fullmatch(name) {
        // Python: res = Response(_render_template(error=e), UnprocessableEntity.code);
        // raise UnprocessableEntity(response=res). `UnprocessableEntity` is
        // HTTP 422, the status of the port's `UserError`; the error taxonomy
        // cannot carry a rendered response (the dispatcher renders errors).
        return Err(OdooError::user(DB_NAMING_ISSUE));
    }
    let result: OdooResult<Response> = async {
        verify_access(master_pwd)?;
        // Python: odoo.modules.db.create(
        //     name, demo=str2bool(post.get('demo', False)), user_login=post['login'],
        //     user_password=password, lang=lang,
        //     country_code=post.get('country_code', '') or False, phone=post['phone'])
        let demo = str2bool(&kwarg_or_false(post, "demo"), None)?;
        let user_login = required(post, "login")?;
        let country_code = post.opt_str("country_code")?.unwrap_or("");
        let country_code = if country_code.is_empty() { Value::Bool(false) } else { Value::from(country_code) };
        let phone = required(post, "phone")?;
        let _ = (demo, user_login, country_code, phone, lang, password, req);
        // ... then the current user is logged in in the new database
        // (`Registry(name).cursor()`, `authenticate`, `save_session`,
        // `request.session.db = name` -- unit http-session) and the request is
        // redirected to `/odoo`.
        todo!("TODO(port): web/controllers/database.py:167 uses odoo.modules.db.create (unit modules-db)")
    }
    .await;
    match result {
        Ok(response) => Ok(response),
        // except Exception as e: e.error_response = _render_exception(e); raise --
        // the OdooError cannot carry a rendered response; the dispatcher
        // renders the error (deviation, see the status file).
        Err(e) => Err(e),
    }
}

/// `Database.duplicate(self, master_pwd, name, new_name, neutralize_database=False)`
/// -- `/web/database/duplicate`.
async fn duplicate(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let post = &args.kwargs;
    let master_pwd = required(post, "master_pwd")?;
    let name = required(post, "name")?;
    let new_name = required(post, "new_name")?;
    if !db_name_re_fullmatch(name) {
        return Err(OdooError::user(DB_NAMING_ISSUE));
    }
    let result: OdooResult<Response> = async {
        verify_access(master_pwd)?;
        // Python: odoo.modules.db.duplicate(name, new_name,
        //     neutralize_database=str2bool(neutralize_database))
        let neutralize_database = str2bool(&kwarg_or_false(post, "neutralize_database"), None)?;
        let _ = (new_name, neutralize_database, req);
        // ... then, when the request runs on the duplicated database, the
        // cursor is closed (it becomes unusable) and the request redirects to
        // `/web/database/manager`.
        todo!("TODO(port): web/controllers/database.py:196 uses odoo.modules.db.duplicate (unit modules-db)")
    }
    .await;
    match result {
        Ok(response) => Ok(response),
        Err(e) => Err(e),
    }
}

/// `Database.drop(self, master_pwd, name)` -- `/web/database/drop`.
async fn drop(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let post = &args.kwargs;
    let master_pwd = required(post, "master_pwd")?;
    let name = required(post, "name")?;
    let result: OdooResult<Response> = async {
        verify_access(master_pwd)?;
        // Python: odoo.modules.db.drop(name); then the session is logged out
        // when it was on the dropped database (`logout` -- unit http-session)
        // and the request redirects to `/web/database/manager`.
        let _ = (name, req);
        todo!("TODO(port): web/controllers/database.py:212 uses odoo.modules.db.drop (unit modules-db)")
    }
    .await;
    match result {
        Ok(response) => Ok(response),
        Err(e) => Err(e),
    }
}

/// `Database.rename(self, master_pwd, name, new_name)` -- `/web/database/rename`.
async fn rename(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let post = &args.kwargs;
    let master_pwd = required(post, "master_pwd")?;
    let name = required(post, "name")?;
    let new_name = required(post, "new_name")?;
    if !db_name_re_fullmatch(name) {
        return Err(OdooError::user(DB_NAMING_ISSUE));
    }
    let result: OdooResult<Response> = async {
        verify_access(master_pwd)?;
        // Python: odoo.modules.db.rename(name, new_name); then the cursor is
        // closed when the request ran on the renamed database and the request
        // redirects to `/web/database/manager`.
        let _ = (new_name, req);
        todo!("TODO(port): web/controllers/database.py:228 uses odoo.modules.db.rename (unit modules-db)")
    }
    .await;
    match result {
        Ok(response) => Ok(response),
        Err(e) => Err(e),
    }
}

/// `Database.backup(self, master_pwd, name, backup_format='zip', filestore=True)`
/// -- `/web/database/backup`.
async fn backup(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let post = &args.kwargs;
    let master_pwd = required(post, "master_pwd")?;
    let name = required(post, "name")?;
    let backup_format = post.opt_str("backup_format")?.unwrap_or("zip").to_string();
    let result: OdooResult<Response> = async {
        verify_access(master_pwd)?;
        // Python: dump_file = tempfile.TemporaryFile(); odoo.modules.db.dump(
        //     name, dump_file, backup_format=backup_format,
        //     with_filestore=str2bool(filestore)); then the dump is served with
        // `werkzeug.utils.send_file` (odoo_tools::send_file) as an attachment
        // named `{name}_{ts}.{backup_format}`.
        let with_filestore = str2bool(&kwarg_or_false(post, "filestore"), None)?;
        let _ = (name, backup_format, with_filestore, req);
        todo!("TODO(port): web/controllers/database.py:246 uses odoo.modules.db.dump (unit modules-db)")
    }
    .await;
    match result {
        Ok(response) => Ok(response),
        Err(e) => Err(e),
    }
}

/// `Database.restore(self, master_pwd, backup_file, name, copy=False,
/// neutralize_database=False)` -- `/web/database/restore`
/// (`max_content_length=None`: no body limit).
async fn restore(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let post = &args.kwargs;
    let master_pwd = required(post, "master_pwd")?;
    // backup_file is the uploaded dump (`httprequest.files`); the port
    // represents uploaded files as objects with the keys filename /
    // content_type / data.
    let backup_file = kwarg(post, "backup_file")?;
    let name = required(post, "name")?;
    let result: OdooResult<Response> = async {
        verify_access(master_pwd)?;
        // Python: with tempfile.NamedTemporaryFile(delete=False) as data_file:
        //     backup_file.save(data_file)
        // odoo.modules.db.restore(name, data_file.name, copy=str2bool(copy),
        //     neutralize_database=str2bool(neutralize_database))
        // ... then redirect to `/web/database/manager`; the temporary file is
        // unlinked in a finally block.
        let copy = str2bool(&kwarg_or_false(post, "copy"), None)?;
        let neutralize_database = str2bool(&kwarg_or_false(post, "neutralize_database"), None)?;
        let _ = (backup_file, name, copy, neutralize_database, req);
        todo!("TODO(port): web/controllers/database.py:275 uses odoo.modules.db.restore (unit modules-db)")
    }
    .await;
    match result {
        Ok(response) => Ok(response),
        Err(e) => Err(e),
    }
}

/// `Database.change_password(self, master_pwd, master_pwd_new)` --
/// `/web/database/change_password`.
async fn change_password(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let post = &args.kwargs;
    let master_pwd = required(post, "master_pwd")?;
    let master_pwd_new = required(post, "master_pwd_new")?;
    let result: OdooResult<Response> = async {
        // odoo.modules.db.verify_admin_password(master_pwd)
        verify_admin_password(master_pwd)?;
        // odoo.tools.config.set_admin_password(master_pwd_new);
        // odoo.tools.config.save(['admin_passwd'])
        odoo::config::update_config(|cfg| cfg.set_admin_password(master_pwd_new));
        odoo::config::config().save(Some(&["admin_passwd".to_string()]))?;
        req.redirect("/web/database/manager", 303, true).await
    }
    .await;
    match result {
        Ok(response) => Ok(response),
        Err(e) => Err(e),
    }
}

/// `Database.list(self)` -- `/web/database/list` (`type='jsonrpc'`).
///
/// Used by Mobile application for listing database
///
/// :return: List of databases
/// :rtype: list
///
/// The raw result is returned as a JSON body: the JSON-RPC envelope
/// (`{"jsonrpc": "2.0", "id": ..., "result": ...}`) is the
/// `JsonRPCDispatcher`'s job (unit http-dispatch).
async fn list(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    let databases = db_list(false, None).await?;
    req.make_json_response(&Value::from_vec(databases), Default::default(), None, 200).await
}

/// The routes of the addon unit: database.py first, then json.py (the order
/// of the Python files and of their methods).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // -- class Database (database.py) --
    routes.push(Route {
        // @route('/web/database/selector', type='http', auth="none")
        path: "/web/database/selector",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: None,
        // the default of the decorator for auth='none' (`readonly` defaults
        // to `auth == 'none'` in _check_and_complete_route_definition)
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { selector(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/manager', type='http', auth="none")
        path: "/web/database/manager",
        methods: &[],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: None,
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { manager(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/create', type='http', auth="none", methods=['POST'], csrf=False)
        path: "/web/database/create",
        methods: &["POST"],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: Some(false),
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { create(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/duplicate', type='http', auth="none", methods=['POST'], csrf=False)
        path: "/web/database/duplicate",
        methods: &["POST"],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: Some(false),
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { duplicate(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/drop', type='http', auth="none", methods=['POST'], csrf=False)
        path: "/web/database/drop",
        methods: &["POST"],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: Some(false),
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { drop(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/rename', type='http', auth="none", methods=['POST'], csrf=False)
        path: "/web/database/rename",
        methods: &["POST"],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: Some(false),
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { rename(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/backup', type='http', auth="none", methods=['POST'], csrf=False)
        path: "/web/database/backup",
        methods: &["POST"],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: Some(false),
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { backup(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/restore', type='http', auth="none", methods=['POST'], csrf=False,
        //        max_content_length=None)
        path: "/web/database/restore",
        methods: &["POST"],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: Some(false),
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: [("max_content_length".to_string(), Value::Null)].into_iter().collect(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { restore(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/change_password', type='http', auth="none", methods=['POST'], csrf=False)
        path: "/web/database/change_password",
        methods: &["POST"],
        type_: RouteType::Http,
        auth: Auth::None,
        csrf: Some(false),
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { change_password(req, args).await })
        }),
    });
    routes.push(Route {
        // @route('/web/database/list', type='jsonrpc', auth='none')
        path: "/web/database/list",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::None,
        // the decorator's default: enforced for 'http', disabled for 'jsonrpc'
        csrf: None,
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { list(req, args).await })
        }),
    });
    // -- class WebJsonController (json.py) --
    routes.extend(json::defs());
    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serialized access to the global configuration for the tests that
    /// change it.
    static CONFIG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Restores the default configuration when dropped.
    struct RestoreConfig;
    impl Drop for RestoreConfig {
        fn drop(&mut self) {
            odoo::config::set_config(odoo::config::Config::default());
        }
    }

    /// Run a future that never actually suspends (the tested paths of
    /// `list_dbs` / `db_filter` return before their first await; tokio is not
    /// a dependency of the unit crate).
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        fn noop_raw_waker() -> std::task::RawWaker {
            static VTABLE: std::task::RawWakerVTable = std::task::RawWakerVTable::new(
                |_| noop_raw_waker(),
                |_| {},
                |_| {},
                |_| {},
            );
            std::task::RawWaker::new(std::ptr::null::<()>(), &VTABLE)
        }
        let mut fut = Box::pin(fut);
        let waker = unsafe { std::task::Waker::from_raw(noop_raw_waker()) };
        let mut cx = std::task::Context::from_waker(&waker);
        loop {
            match fut.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(value) => return value,
                std::task::Poll::Pending => panic!("the future suspended in a test that cannot await"),
            }
        }
    }

    /// `DB_NAME_RE.fullmatch` (modules/db.py:45).
    #[test]
    fn db_name_validation() {
        for valid in ["mydb", "My_Db-2.0", "test-1.2"] {
            assert!(db_name_re_fullmatch(valid), "{valid}");
        }
        for invalid in ["", "a", "_lead", ".lead", "-lead", "my db", "my/db", "mydb!", "mydb\n"] {
            assert!(!db_name_re_fullmatch(invalid), "{invalid}");
        }
    }

    /// `list_countries`: the res.country records of the data file, sorted by
    /// name.
    #[test]
    fn parse_countries_of_the_data_file() {
        let content = r#"<?xml version="1.0" encoding="utf-8"?>
<odoo>
    <data noupdate="1">
        <record id="ad" model="res.country">
            <field name="name">Andorra</field>
            <field name="code">ad</field>
        </record>
        <record id="ae" model="res.country">
            <field name="name">United Arab Emirates</field>
            <field name='state_required'>1</field>
            <field name="code">ae</field>
        </record>
        <!-- comments are skipped -->
        <record id="zz" model="res.partner">
            <field name="name">Not a country</field>
        </record>
        <record id="af" model="res.country">
            <field name="name">Afghanistan</field>
            <field name="code">af</field>
        </record>
    </data>
</odoo>
"#;
        let countries = parse_countries(content).unwrap();
        // sorted by name, code first in the tuples
        assert_eq!(
            countries,
            vec![
                ("af".to_string(), "Afghanistan".to_string()),
                ("ad".to_string(), "Andorra".to_string()),
                ("ae".to_string(), "United Arab Emirates".to_string()),
            ]
        );
    }

    /// `scan_languages`: the (code, name) pairs of res.lang.csv sorted by
    /// name, with the ('en_US', 'English') fallback for an empty file.
    #[test]
    fn scan_languages_reads_the_csv() {
        let _config = CONFIG_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _restore = RestoreConfig;

        let dir = std::env::temp_dir().join(format!("odoo_unit_web_db_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("base/data")).unwrap();
        std::fs::write(
            dir.join("base/data/res.lang.csv"),
            "\"id\",\"name\",\"code\",\"iso_code\"\n\
             \"base.lang_fr\",\"French / Fran\u{e7}ais\",\"fr_FR\",\"fr\"\n\
             \"base.lang_en\",\"English (US)\",\"en_US\",\"en\"\n\
             \"base.lang_ar\",\"Arabic / \u{627}\u{644}\u{639}\u{631}\u{628}\u{64a}\u{629}\",\"ar_001\",\"ar\"\n",
        )
        .unwrap();
        odoo::config::update_config(|cfg| cfg.addons_path = vec![dir.to_string_lossy().to_string()]);

        let langs = scan_languages().unwrap();
        // sorted by name (itemgetter(1))
        assert_eq!(
            langs,
            vec![
                ("ar_001".to_string(), "Arabic / \u{627}\u{644}\u{639}\u{631}\u{628}\u{64a}\u{629}".to_string()),
                ("en_US".to_string(), "English (US)".to_string()),
                ("fr_FR".to_string(), "French / Fran\u{e7}ais".to_string()),
            ]
        );

        // an empty table (header only) falls back on [('en_US', 'English')]
        std::fs::write(dir.join("base/data/res.lang.csv"), "\"id\",\"name\",\"code\"\n").unwrap();
        let langs = scan_languages().unwrap();
        assert_eq!(langs, vec![("en_US".to_string(), "English".to_string())]);

        // a missing 'code' column is a ValueError (fields.index("code"))
        std::fs::write(dir.join("base/data/res.lang.csv"), "\"id\",\"name\"\n").unwrap();
        assert!(scan_languages().is_err());

        std::fs::remove_dir_all(&dir).ok();
        // res.lang.csv out of the addons path: the error of file_open
        odoo::config::update_config(|cfg| cfg.addons_path = Vec::new());
        assert!(scan_languages().is_err());
    }

    /// `verify_access` / `verify_admin_password`: empty and bad passwords are
    /// AccessDenied; the good one passes and is promoted when the stored
    /// password is still the default 'admin'.
    #[test]
    fn verify_access_checks_the_master_password() {
        let _config = CONFIG_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _restore = RestoreConfig;

        odoo::config::update_config(|cfg| {
            cfg.list_db = true;
            cfg.admin_passwd = odoo::config::hash_password("admin-secret");
        });
        // bad / empty password: AccessDenied (modules/db.py:264)
        assert!(matches!(verify_admin_password(""), Err(OdooError::AccessDenied(_))));
        assert!(matches!(verify_admin_password("wrong"), Err(OdooError::AccessDenied(_))));
        assert!(matches!(verify_access("wrong"), Err(OdooError::AccessDenied(_))));
        assert!(verify_access("admin-secret").is_ok());

        // the stored password is the default 'admin': verify_access promotes
        // the provided master_pwd (database.py:137-142)
        odoo::config::update_config(|cfg| cfg.admin_passwd = odoo::config::hash_password("admin"));
        verify_access("new-master").unwrap();
        // the config file was updated (save(['admin_passwd'])) -- the save has
        // no configured file here, but the in-process password changed
        assert!(verify_admin_password("new-master").is_ok());

        // --no-database-list blocks everything before the password check
        odoo::config::update_config(|cfg| cfg.list_db = false);
        assert!(matches!(verify_access("new-master"), Err(OdooError::AccessDenied(_))));
    }

    /// `list_dbs` / `db_filter` / `db_list`: the `--database` shortcut does
    /// not contact the server; `--db-filter` needs the regex crate.
    #[test]
    fn db_list_shortcut_and_filter() {
        let _config = CONFIG_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _restore = RestoreConfig;

        odoo::config::update_config(|cfg| {
            cfg.list_db = true;
            cfg.db_filter = None;
            cfg.db_name = Some(vec!["b".to_string(), "a".to_string(), "a".to_string(), "c".to_string()]);
        });
        // no --db-filter and --database passed: the sorted --database values
        // (Python does not deduplicate here: `sorted(config['db_name'])`)
        assert_eq!(block_on(list_dbs(false)).unwrap(), vec!["a", "a", "b", "c"]);
        // db_list filters through db_filter (no server contacted)
        assert_eq!(block_on(db_list(false, None)).unwrap(), vec!["a", "b", "c"]);
        // db_filter with an explicit list: the intersection with --database
        assert_eq!(
            block_on(db_filter(&["a".into(), "x".into(), "c".into()], None)).unwrap(),
            vec!["a", "c"]
        );

        // --no-database-list blocks list_dbs
        odoo::config::update_config(|cfg| cfg.list_db = false);
        assert!(matches!(block_on(list_dbs(false)), Err(OdooError::AccessDenied(_))));
        // the AccessDenied is not an OperationalError: db_list propagates it
        assert!(matches!(block_on(db_list(false, None)), Err(OdooError::AccessDenied(_))));
        odoo::config::update_config(|cfg| cfg.list_db = true);
    }

    /// `db_filter` with `--db-filter` (router.py:104): the pattern is
    /// anchored at the beginning of the database names (`re.match`), and
    /// `%h` / `%d` are replaced with the escaped host / domain parts.
    #[test]
    fn db_filter_matches_the_dbfilter() {
        let _config = CONFIG_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _restore = RestoreConfig;
        odoo::config::update_config(|cfg| {
            cfg.list_db = true;
            cfg.db_name = None;
        });
        let dbs = [
            "odoo".to_string(),
            "odoo2".to_string(),
            "mydb".to_string(),
            "example_db".to_string(),
            "example.com".to_string(),
        ];

        // a literal pattern: re.match anchors at the start, not at the end
        odoo::config::update_config(|cfg| cfg.db_filter = Some("odoo".to_string()));
        assert_eq!(block_on(db_filter(&dbs, None)).unwrap(), vec!["odoo", "odoo2"]);
        // an anchored pattern
        odoo::config::update_config(|cfg| cfg.db_filter = Some("^odoo$".to_string()));
        assert_eq!(block_on(db_filter(&dbs, None)).unwrap(), vec!["odoo"]);

        // %d: the host without the port and www., up to the first dot
        // (www.example.com:8069 -> host "example.com" -> domain "example");
        // re.match anchors at the start only, so "example.com" matches too
        odoo::config::update_config(|cfg| cfg.db_filter = Some("%d.*".to_string()));
        assert_eq!(
            block_on(db_filter(&dbs, Some("www.example.com:8069"))).unwrap(),
            vec!["example_db", "example.com"]
        );
        // %h: the host without the port and without www.
        odoo::config::update_config(|cfg| cfg.db_filter = Some("%h".to_string()));
        assert_eq!(block_on(db_filter(&dbs, Some("www.example.com:8069"))).unwrap(), vec!["example.com"]);

        // the host defaults to the request's Host header (no request bound
        // here: an empty host, no %h/%d in the pattern)
        odoo::config::update_config(|cfg| cfg.db_filter = Some("^mydb$".to_string()));
        assert_eq!(block_on(db_filter(&dbs, None)).unwrap(), vec!["mydb"]);
        // an invalid pattern: re.compile raises re.error
        odoo::config::update_config(|cfg| cfg.db_filter = Some("(".to_string()));
        assert!(block_on(db_filter(&dbs, None)).is_err());
    }

    /// The routes of `defs()`, one per Python `@route`, in file order.
    #[test]
    fn routes_match_the_python_decorators() {
        let routes = defs();
        let expected: &[(&str, &[&str], RouteType, Auth, Option<bool>)] = &[
            ("/web/database/selector", &[], RouteType::Http, Auth::None, None),
            ("/web/database/manager", &[], RouteType::Http, Auth::None, None),
            ("/web/database/create", &["POST"], RouteType::Http, Auth::None, Some(false)),
            ("/web/database/duplicate", &["POST"], RouteType::Http, Auth::None, Some(false)),
            ("/web/database/drop", &["POST"], RouteType::Http, Auth::None, Some(false)),
            ("/web/database/rename", &["POST"], RouteType::Http, Auth::None, Some(false)),
            ("/web/database/backup", &["POST"], RouteType::Http, Auth::None, Some(false)),
            ("/web/database/restore", &["POST"], RouteType::Http, Auth::None, Some(false)),
            ("/web/database/change_password", &["POST"], RouteType::Http, Auth::None, Some(false)),
            ("/web/database/list", &[], RouteType::JsonRpc, Auth::None, None),
            // json.py, class WebJsonController
            ("/json/<path:subpath>", &[], RouteType::Http, Auth::User, None),
            ("/json/1/<path:subpath>", &[], RouteType::Http, Auth::Bearer, None),
        ];
        assert_eq!(routes.len(), expected.len(), "{:?}", routes.iter().map(|r| r.path).collect::<Vec<_>>());
        for (route, (path, methods, type_, auth, csrf)) in routes.iter().zip(expected) {
            assert_eq!(route.path, *path);
            assert_eq!(route.methods, *methods, "{path}");
            assert_eq!(route.type_, *type_, "{path}");
            assert_eq!(route.auth, *auth, "{path}");
            assert_eq!(route.csrf, *csrf, "{path}");
            // every Database route runs with auth='none': readonly defaults to
            // True (`_check_and_complete_route_definition`); the /json routes
            // are readonly=True explicitly
            assert!(matches!(route.readonly, Readonly::Fixed(true)), "{path}");
        }
        // restore carries max_content_length=None as written in the decorator
        let restore = routes.iter().find(|r| r.path == "/web/database/restore").unwrap();
        assert_eq!(restore.routing.get("max_content_length"), Some(&Value::Null));
        // web_json_1 carries bearer_scope='rpc'
        let bearer = routes.iter().find(|r| r.path == "/json/1/<path:subpath>").unwrap();
        assert_eq!(bearer.routing.get("bearer_scope"), Some(&Value::from("rpc")));
    }

    /// The required-argument errors of the handlers (Python: `TypeError` for
    /// the method parameters, `KeyError` for `post[...]`).
    #[test]
    fn argument_binding_errors() {
        let post = vals! {"master_pwd": "admin-secret", "name": "mydb"};
        // create(self, master_pwd, name, lang, password, **post)
        assert_eq!(required(&post, "master_pwd").unwrap(), "admin-secret");
        let error = required(&post, "lang").unwrap_err();
        assert!(error.to_string().contains("missing 1 required positional argument"), "{error}");
        // post['login']
        let error = kwarg(&post, "login").unwrap_err();
        assert!(error.to_string().contains("KeyError"), "{error}");
        // post.get('demo', False)
        assert_eq!(kwarg_or_false(&post, "demo"), Value::Bool(false));
        assert_eq!(kwarg_or_false(&vals! {"demo": "1"}, "demo"), Value::from("1"));
    }

    /// `csv_rows`, the port of `csv.reader(delimiter=',', quotechar='"')`.
    #[test]
    fn csv_reader_shapes() {
        assert_eq!(csv_rows("a,b,c\n1,2,3\n"), vec![vec!["a", "b", "c"], vec!["1", "2", "3"]]);
        assert_eq!(csv_rows("\"a,b\",\"c\"\"d\"\"\"\n"), vec![vec!["a,b", "c\"d\""]]);
        // blank lines are empty records
        assert_eq!(csv_rows("a\n\nb"), vec![vec!["a"], vec![], vec!["b"]]);
        // \r\n separators, lone \r kept
        assert_eq!(csv_rows("a\r\nb"), vec![vec!["a"], vec!["b"]]);
        assert_eq!(csv_rows("a\rb"), vec![vec!["a\rb"]]);
        // no trailing newline
        assert_eq!(csv_rows("a,b"), vec![vec!["a", "b"]]);
        assert_eq!(csv_rows("\"\""), vec![vec![""]]);
    }

    /// `re.escape`.
    #[test]
    fn re_escape_shapes() {
        assert_eq!(re_escape("www.example.com"), r"www\.example\.com");
        assert_eq!(re_escape("a[b]c(d)"), r"a\[b\]c\(d\)");
        assert_eq!(re_escape("odoo_my-db1"), r"odoo_my\-db1");
    }
}
