//! Port of `odoo/modules/db.py` (unit: modules-db): initialize the database
//! for module management and Odoo installation, and the database management
//! entry points (`create`, `duplicate`, `drop`, `dump`, `restore`, `rename`,
//! `list_dbs`, `exist`).
//!
//! The PostgreSQL work goes through `odoo::sql_db` (`db_connect` + `Cursor`),
//! the `pg_dump` / `psql` subprocesses through `std::process::Command` with
//! the environment built by `odoo_tools::misc::exec_pg_environ`.

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use rand::RngCore as _;
use regex::Regex;
use serde::Serialize as _;
use serde_json::json;

use odoo::config;
use odoo::prelude::*;
use odoo::release;
use odoo::sql_db;
use odoo_orm::environments::Environment;
use odoo_orm::utils::SUPERUSER_ID;

// NOTE(integration): this unit's scratch crate exposes the finished odoo-tools
// modules as crate-root modules with an `odoo_tools` alias, so the paths below
// are written `odoo_tools::...`. In the real odoo-modules crate
// `odoo-tools` is a normal dependency and the alias does not exist: either add
// `pub use odoo_tools;` to odoo-modules/src/lib.rs (then these imports resolve
// unchanged) or replace `crate::odoo_tools` with `odoo_tools` here.
use odoo_tools::{date_utils, misc};
use odoo_tools::sql::{SQL, quoted_identifier, table_exists};

/// `DB_NAME_RE = re.compile(r'^[a-zA-Z0-9][a-zA-Z0-9_.-]+$')`
static DB_NAME_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9_.-]+$").unwrap());

/// `RANDOM_SERIAL = any(map(os.getenv, ('ODOO_RUNBOT', 'ODOO_TEST')))`:
/// initialize the tables with random ids (test runs). An unset or empty
/// variable is falsy, like `os.getenv` in the Python source.
fn random_serial() -> bool {
    ["ODOO_RUNBOT", "ODOO_TEST"].iter().any(|name| std::env::var(name).map_or(false, |value| !value.is_empty()))
}

/// Check if a database has been initialized for the ORM.
///
/// The database can be initialized with the [`initialize`] function below.
pub async fn is_initialized(cr: &sql_db::Cursor) -> OdooResult<bool> {
    table_exists(cr, "ir_module_module").await
}

/// Initialize a database with for the ORM.
///
/// This executes base/data/base_data.sql, creates the ir_module_categories
/// (taken from each module descriptor file), and creates the ir_module_module
/// and ir_model_data entries.
pub async fn initialize(cr: &sql_db::Cursor) -> OdooResult<()> {
    let base_sql = match misc::file_open("base/data/base_data.sql", "r", &[], &[]) {
        Ok(mut base_sql_file) => {
            let mut base_sql = String::new();
            base_sql_file.read_to_string(&mut base_sql)?;
            base_sql
        }
        // except FileNotFoundError
        Err(_err) => {
            let m = "File not found: 'base.sql' (provided by module 'base').";
            log::error!("{m}");
            return Err(OdooError::internal(m));
        }
    };
    // psycopg2 sends the query as is when no parameter is given.
    cr.execute_raw(&base_sql).await?;

    if random_serial() {
        log::info!("Initializing tables with random ids");
        let mut base_sql_file = misc::file_open("base/data/base_data_test.sql", "r", &[], &[])?;
        let mut base_sql_test = String::new();
        base_sql_file.read_to_string(&mut base_sql_test)?;
        cr.execute_raw(&base_sql_test).await?;
    }

    let mut categories_memo: HashMap<String, i64> = HashMap::new();
    for info in crate::module::all_addon_manifests()? {
        let module_name = info.name().to_string();
        // info['category']: the normalized default is "Uncategorized"
        let category = info.manifest.category.as_deref().unwrap_or("Uncategorized");
        let categories: Vec<&str> = category.split('/').collect();
        let category_id = create_categories(cr, &categories, Some(&mut categories_memo)).await?;

        let state = if info.manifest.installable { "uninstalled" } else { "uninstallable" };

        // `info['auto_install'] is not False` — the manifest value is `False`
        // (the default), `True` or a dependency list; the port keeps the
        // boolean and the list, so `True` / non-empty list mean True here
        // (an explicit empty list also meant True in Python — see the
        // status file)
        let auto_install = info.manifest.auto_install || !info.manifest.auto_install_requires.is_empty();
        let author = info.raw_value("author").unwrap_or_else(|| Value::from(""));
        let website = info.raw_value("website").unwrap_or_else(|| Value::from(""));
        // Json({'en_US': info['name']}) — the manifest's own name key (the
        // display name; kept on `AddonManifest`, see the module comment)
        let display_name = info.display_name.clone().unwrap_or_else(|| Value::from(""));
        let description = Value::from(crate::module::manifest_description(&info)?);
        let web = info.raw_value("web").unwrap_or_else(|| Value::from(false));
        let license = Value::from(info.manifest.license.clone().unwrap_or_default());
        let sequence = info.raw_value("sequence").unwrap_or_else(|| Value::from(100i64));
        let summary = info.raw_value("summary").unwrap_or_else(|| Value::from(""));

        cr.execute(
            "INSERT INTO ir_module_module \
                    (author, website, name, shortdesc, description, \
                        category_id, auto_install, state, web, license, application, icon, sequence, summary) \
                    VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s) RETURNING id",
            &[
                author,
                website,
                Value::from(module_name.clone()),
                v!({"en_US": display_name}),
                v!({"en_US": description}),
                Value::from(category_id),
                Value::from(auto_install),
                Value::from(state),
                web,
                license,
                Value::from(info.manifest.application),
                Value::from(crate::module::manifest_icon(&info)?),
                sequence,
                v!({"en_US": summary}),
            ],
        )
        .await?;
        // assert row is not None  # for typing
        let module_id = cr
            .fetchone()
            .await?
            .and_then(|mut row| row.drain(..).next())
            .and_then(|value| value.as_i64())
            .ok_or_else(|| OdooError::internal("no id returned for ir_module_module"))?;
        cr.execute(
            "INSERT INTO ir_model_data\
                (name,model,module, res_id, noupdate) VALUES (%s,%s,%s,%s,%s)",
            &[
                Value::from(format!("module_{module_name}")),
                Value::from("ir.module.module"),
                Value::from("base"),
                Value::from(module_id),
                Value::from(true),
            ],
        )
        .await?;
        // dependencies = info['depends']
        for d in &info.manifest.depends {
            // d in (info['auto_install'] or ()) — the dependency list of the
            // auto_install value (an empty one for the boolean shapes)
            let auto_install_required = info.manifest.auto_install_requires.iter().any(|dep| dep == d);
            cr.execute(
                "INSERT INTO ir_module_module_dependency (module_id, name, auto_install_required)\
                    VALUES (%s, %s, %s)",
                &[Value::from(module_id), Value::from(d.clone()), Value::from(auto_install_required)],
            )
            .await?;
        }
    }

    if config::config().skip_auto_install {
        // even if skip_auto_install is enabled we still want to have base
        cr.execute("UPDATE ir_module_module SET state='to install' WHERE name = 'base'", &[]).await?;
        return Ok(());
    }

    // Install recursively all auto-installing modules
    loop {
        // this selects all the auto_install modules whose auto_install_required
        // deps are marked as to install
        cr.execute(
            r#"
        SELECT m.name FROM ir_module_module m
        WHERE m.auto_install
        AND state not in ('to install', 'uninstallable')
        AND NOT EXISTS (
            SELECT 1 FROM ir_module_module_dependency d
            LEFT JOIN ir_module_module mdep ON (d.name = mdep.name)
            WHERE d.module_id = m.id
              AND (
                  mdep.id IS NULL
                  OR (d.auto_install_required AND mdep.state != 'to install')
              )
        )"#,
            &[],
        )
        .await?;
        let mut to_auto_install = fetch_first_column(cr).await?;
        // however if the module has non-required deps we need to install
        // those, so merge-in the modules which have a dependen*t* which is
        // *either* to_install or in to_auto_install and merge it in?
        let array = Value::from(to_auto_install.clone());
        cr.execute(
            r#"
        SELECT d.name FROM ir_module_module_dependency d
        JOIN ir_module_module m ON (d.module_id = m.id)
        JOIN ir_module_module mdep ON (d.name = mdep.name)
        WHERE (m.state = 'to install' OR m.name = any(%s))
            -- don't re-mark marked modules
        AND NOT (mdep.state = 'to install' OR mdep.name = any(%s))
        "#,
            &[array.clone(), array],
        )
        .await?;
        to_auto_install.extend(fetch_first_column(cr).await?);

        if to_auto_install.is_empty() {
            break;
        }
        cr.execute(
            "UPDATE ir_module_module SET state='to install' WHERE name in %s",
            &[Value::Tuple(to_auto_install.iter().map(|name| Value::from(name.clone())).collect())],
        )
        .await?;
    }
    Ok(())
}

/// `x[0] for x in cr.fetchall()` for a single-column result set.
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

/// Create the ir_module_category entries for some categories.
///
/// categories is a list of strings forming a single category with its
/// parent categories, like ['Grand Parent', 'Parent', 'Child'].
///
/// Return the database id of the (last) category.
pub async fn create_categories(
    cr: &sql_db::Cursor,
    categories: &[&str],
    memo: Option<&mut HashMap<String, i64>>,
) -> OdooResult<Option<i64>> {
    let mut p_id: Option<i64> = None;
    let mut xml_id = "module_category".to_string();
    let mut local_memo = HashMap::new();
    let memo: &mut HashMap<String, i64> = match memo {
        Some(memo) => memo,
        None => &mut local_memo,
    };
    for category in categories {
        xml_id.push_str(&format!("_{}", category.to_lowercase().replace('&', "and").replace(' ', "_")));
        // Python: `if category_id := memo.get(xml_id):` — an id of 0 is falsy
        // and looked up again, like in the Python source.
        if let Some(&category_id) = memo.get(&xml_id) {
            if category_id != 0 {
                p_id = Some(category_id);
                continue;
            }
        }

        // search via xml_id (because some categories are renamed)
        cr.execute(
            "SELECT res_id FROM ir_model_data WHERE name=%s AND module=%s AND model=%s",
            &[Value::from(xml_id.clone()), Value::from("base"), Value::from("ir.module.category")],
        )
        .await?;
        let mut row = cr.fetchone().await?;
        let mut inserted = false;
        if row.is_none() {
            inserted = true;
            cr.execute(
                "INSERT INTO ir_module_category \
                    (name, parent_id) \
                    VALUES (%s, %s) RETURNING id",
                &[v!({"en_US": *category}), Value::from(p_id)],
            )
            .await?;
            row = cr.fetchone().await?;
        }
        // assert row is not None  # for typing
        let p_id_int = row
            .and_then(|mut row| row.drain(..).next())
            .and_then(|value| value.as_i64())
            .ok_or_else(|| OdooError::internal("no id returned for ir_module_category"))?;
        p_id = Some(p_id_int);
        if inserted {
            cr.execute(
                "INSERT INTO ir_model_data (module, name, res_id, model, noupdate) \
                   VALUES (%s, %s, %s, %s, %s)",
                &[
                    Value::from("base"),
                    Value::from(xml_id.clone()),
                    Value::from(p_id_int),
                    Value::from("ir.module.category"),
                    Value::from(true),
                ],
            )
            .await?;
        }
        // assert isinstance(p_id, int)
        memo.insert(xml_id.clone(), p_id_int);
    }
    Ok(p_id)
}

/// `FunctionStatus(IntEnum)`: whether a PostgreSQL function is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum FunctionStatus {
    /// function is not present (falsy)
    Missing = 0,
    /// function is present but not indexable (not immutable)
    Present = 1,
    /// function is present and indexable (immutable)
    Indexable = 2,
}

/// Test whether the database has function 'unaccent' and return its status.
///
/// The unaccent is supposed to be provided by the PostgreSQL unaccent contrib
/// module but any similar function will be picked by OpenERP.
pub async fn has_unaccent(cr: &sql_db::Cursor) -> OdooResult<FunctionStatus> {
    cr.execute(
        r#"
        SELECT p.provolatile
        FROM pg_proc p
        WHERE p.proname = 'unaccent'
              AND p.pronamespace = current_schema::regnamespace
              AND p.pronargs = 1
    "#,
        &[],
    )
    .await?;
    let result = cr.fetchone().await?;
    let Some(result) = result else {
        return Ok(FunctionStatus::Missing);
    };
    // The `provolatile` of unaccent allows to know whether the unaccent function
    // can be used to create index (it should be 'i' - means immutable), see
    // https://www.postgresql.org/docs/current/catalog-pg-proc.html.
    let provolatile = result.into_iter().next().map(|value| value.to_string()).unwrap_or_default();
    if provolatile == "i" {
        Ok(FunctionStatus::Indexable)
    } else {
        Ok(FunctionStatus::Present)
    }
}

/// Test if the default collation of the database compares strings
/// character by character, like the "C" collation does.
///
/// Collations like glibc's en_US.UTF-8 ignore punctuation at first and sort
/// '12/14/' after '120', so a range on ``parent_path`` misses descendants.
pub async fn has_bytewise_collation(cr: &sql_db::Cursor) -> OdooResult<bool> {
    cr.execute("SELECT '12/14/'::varchar < '120'::varchar", &[]).await?;
    cr.fetchone()
        .await?
        .and_then(|mut row| row.drain(..).next())
        .and_then(|value| value.as_bool())
        .ok_or_else(|| OdooError::internal("no result for the collation test"))
}

/// Test if the database has the a word_similarity function.
///
/// The word_similarity is supposed to be provided by the PostgreSQL built-in
/// pg_trgm module but any similar function will be picked by Odoo.
pub async fn has_trigram(cr: &sql_db::Cursor) -> OdooResult<bool> {
    cr.execute("SELECT proname FROM pg_proc WHERE proname='word_similarity'", &[]).await?;
    Ok(!cr.fetchall().await?.is_empty())
}

// ----------------------------------------------------------
// Database management
// ----------------------------------------------------------

/// Verify that the database manager is enabled in the configuration. It
/// verifies that ``--no-database-list`` is absent from the CLI and that
/// ``list_db=0`` is absent from the odoorc configuration file.
pub fn verify_db_management_enabled() -> OdooResult<()> {
    if !config::config().list_db {
        let e = "Database management functions blocked, admin disabled database listing.";
        return Err(OdooError::AccessDenied(e.to_string()));
    }
    Ok(())
}

/// Verify that the admin password matches the one saved in the odoorc
/// configuration file. It raises an AccessDenied when the verification
/// fails.
///
/// The password can instead be ``odoo.modules.db.SKIP_ADMIN_PASSWORD``
/// which is a special flag to bypass the verification.
pub fn verify_admin_password(passwd: &str) -> OdooResult<()> {
    let mut cfg = (*config::config()).clone();
    let stored_hash_before = cfg.admin_passwd.clone();
    if passwd.is_empty() || !cfg.verify_admin_password(passwd) {
        let e = "Database management function blocked, bad admin password.";
        return Err(OdooError::AccessDenied(e.to_string()));
    }
    if cfg.admin_passwd != stored_hash_before {
        // config.verify_admin_password() may update the stored hash (the
        // deprecated plaintext scheme is re-hashed); keep that update.
        config::set_config(cfg);
    }
    Ok(())
}

/// Ported from pytz on top of zoneinfo: the mapping of country code is
/// available in tzdb's zone.tab (and in a more complex / complete form in
/// zone1970.tab but we ignore that), following the example of zoneinfo we first
/// check for it in tzdata and fall back on the OS's zoneinfo db.
///
/// Cached like the Python `functools.cache`; the keys are unordered (the
/// values keep the file order).
pub fn country_timezones() -> &'static IndexMap<String, Vec<String>> {
    static CACHE: OnceLock<IndexMap<String, Vec<String>>> = OnceLock::new();
    CACHE.get_or_init(|| {
        for path in zoneinfo_paths() {
            let Ok(content) = std::fs::read_to_string(path.join("zone.tab")) else {
                continue;
            };
            return parse_zone_tab(&content, date_utils::all_timezones());
        }
        IndexMap::new()
    })
}

/// The `tzpath` of the Python zoneinfo module: `PYTHONTZPATH` when set, the
/// default search paths on POSIX, nothing on Windows (the tzdata package
/// lookup of the Python source has no Rust counterpart; chrono-tz embeds the
/// zone data without zone.tab).
fn zoneinfo_paths() -> Vec<PathBuf> {
    if let Ok(tzpath) = std::env::var("PYTHONTZPATH") {
        return std::env::split_paths(&tzpath).collect();
    }
    if cfg!(windows) {
        return Vec::new();
    }
    ["/usr/share/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo", "/etc/zoneinfo"]
        .iter()
        .map(PathBuf::from)
        .collect()
}

/// Parse a `zone.tab` file: whitespace-separated `code coordinates zone ...`
/// lines, comments start with `#`. Only zones present in `all_timezones` are
/// kept (`line.split(None, 4)[:3]`, `if zone not in all_timezones: continue`).
fn parse_zone_tab(content: &str, all_timezones: &[String]) -> IndexMap<String, Vec<String>> {
    let mut zonemap: IndexMap<String, Vec<String>> = IndexMap::new();
    for line in content.lines() {
        if line.starts_with('#') {
            continue;
        }
        // Python: `code, _coordinates, zone = line.split(None, 4)[:3]` —
        // fewer than three fields is a ValueError.
        let mut fields = line.split_whitespace();
        let (code, zone) = match (fields.next(), fields.next(), fields.next()) {
            (Some(code), Some(_coordinates), Some(zone)) => (code, zone),
            _ => panic!("not enough values to unpack in zone.tab line: {line}"),
        };
        if !all_timezones.iter().any(|tz| tz == zone) {
            continue;
        }
        zonemap.entry(code.to_string()).or_default().push(zone.to_string());
    }
    zonemap
}

async fn _check_faketime_mode(db_name: &str) -> OdooResult<()> {
    // Python: `if not os.getenv('ODOO_FAKETIME_TEST_MODE'): return` — unset or
    // empty skips the faketime setup.
    if std::env::var("ODOO_FAKETIME_TEST_MODE").map_or(true, |value| value.is_empty()) {
        return Ok(());
    }
    let cfg = config::config();
    let known_db = cfg.db_name.as_ref().is_some_and(|names| names.iter().any(|name| name == db_name));
    if !known_db {
        return Ok(());
    }
    let result: OdooResult<()> = async {
        let cr = db_cursor(db_name).await?;
        // `with db.cursor() as cursor:` — commit on success, close either way
        cr.autoclose(|cr| async move {
            cr.execute("SELECT (pg_catalog.now() AT TIME ZONE 'UTC');", &[]).await?;
            let server_now = cr
                .fetchone()
                .await?
                .and_then(|mut row| row.drain(..).next())
                .and_then(|value| value.as_datetime())
                .ok_or_else(|| OdooError::internal("no server time for the faketime mode"))?;
            // Python: int((datetime.now() - server_now).total_seconds())
            let time_offset = (chrono::Local::now().naive_local() - server_now).num_seconds();
            // The placeholder sits inside a `$$` dollar-quoted body, which
            // `odoo::sql_db` does not interpolate (psycopg2's plain % formatting
            // does); the offset is a plain integer and is inlined here.
            cr.execute_raw(format!(
                r#"
                CREATE OR REPLACE FUNCTION public.now()
                    RETURNS timestamp with time zone AS $$
                        SELECT pg_catalog.now() +  {time_offset} * interval '1 second';
                    $$ LANGUAGE sql;
            "#
            ))
            .await?;
            cr.execute("SELECT (now() AT TIME ZONE 'UTC');", &[]).await?;
            let new_now = cr.fetchone().await?.and_then(|mut row| row.drain(..).next());
            log::info!(
                "Faketime mode, new cursor now is {}",
                new_now.as_ref().map(Value::to_string).unwrap_or_else(|| "None".to_string())
            );
            cr.commit().await?;
            Ok(())
        })
        .await
    }
    .await;
    match result {
        Ok(()) => Ok(()),
        // except psycopg2.Error
        Err(OdooError::Sql(e)) => {
            log::warn!("Unable to set fakedtimed NOW(): {e}");
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// `DatabaseExists` (Python: `class DatabaseExists(UserError, ValueError)`):
/// raised when the database to create already exists. `OdooError` has one
/// variant per Python exception family, so it is expressed as a plain user
/// error; this constructor keeps the correspondence visible.
pub fn database_exists_error(message: impl Into<String>) -> OdooError {
    OdooError::user(message)
}

/// `odoo.sql_db.db_connect(db_name).cursor()`.
async fn db_cursor(db_name: &str) -> OdooResult<sql_db::Cursor> {
    let db = sql_db::db_connect(db_name, false, false)?;
    db.cursor(None).await
}

/// `psycopg2.errors.OperationalError` for the operations that can only fail
/// on the connection phase (connecting to the server): in the Rust connector
/// every `OdooError::Sql` raised by a connect attempt is a connection failure.
fn is_operational_error(e: &OdooError) -> bool {
    matches!(e, OdooError::Sql(_))
}

/// Run a database-altering statement outside any transaction. The Python
/// source sets `cr._cnx.autocommit = True` because `CREATE DATABASE`,
/// `DROP DATABASE` and `ALTER DATABASE ... RENAME` cannot run inside a
/// transaction block; `odoo::sql_db::Cursor` has no autocommit mode (base
/// crate), so the current transaction is ended by an explicit `COMMIT`
/// batched before the statement, which then runs in autocommit. The cursor
/// must not be used for regular queries afterwards (its transaction state is
/// stale) — the callers close it right away, like the Python `with` blocks.
async fn execute_autocommit(cr: &sql_db::Cursor, sql: &str) -> OdooResult<()> {
    cr.execute_raw(format!("COMMIT; {sql}")).await
}

/// `with closing(cr) as cr:` — run `body`, then close the cursor in all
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

/// `e.add_note(note)`: `OdooError` has no exception notes; the note is
/// appended to the message of the SQL error.
fn add_note(e: OdooError, note: &str) -> OdooError {
    match e {
        OdooError::Sql(mut sql) => {
            sql.message.push('\n');
            sql.message.push_str(note);
            OdooError::Sql(sql)
        }
        other => other,
    }
}

pub async fn _create_empty_database(db_name: &str) -> OdooResult<()> {
    let db_system_name = config::config().db_system.clone().unwrap_or_else(|| "postgres".to_string());
    let sys_cr = match db_cursor(&db_system_name).await {
        Ok(cr) => cr,
        // If we use the `db_name` as the system database and we are trying to
        // create it, try to use postgres as the system database.
        Err(e) if is_operational_error(&e) => {
            if db_system_name == "postgres" || db_system_name != db_name {
                return Err(e);
            }
            log::info!("Defaulting to 'postgres' system database for database creation");
            db_cursor("postgres").await?
        }
        Err(e) => return Err(e),
    };
    let created: OdooResult<()> = closing_cr(&sys_cr, |sys_cr| async move {
        sys_cr.execute("SELECT datname FROM pg_database WHERE datname = %s", &[Value::from(db_name)]).await?;
        if !sys_cr.fetchall().await?.is_empty() {
            _check_faketime_mode(db_name).await?;
            let e = format!("Database {} already exists!", Value::from(db_name).py_repr());
            return Err(database_exists_error(e));
        }
        // database-altering operations cannot be executed inside a transaction
        sys_cr.rollback().await?;

        // 'C' collate is only safe with template0, but provides more useful indexes
        let chosen_template = config::config().db_template.clone();
        let sql = SQL::format(
            "CREATE DATABASE %s ENCODING 'unicode' %s TEMPLATE %s",
            [
                quoted_identifier(&sys_cr, db_name).into(),
                (if chosen_template == "template0" {
                    SQL::new("LC_COLLATE 'C'")?
                } else {
                    SQL::new("")?
                })
                .into(),
                quoted_identifier(&sys_cr, &chosen_template).into(),
            ],
        )?;
        execute_autocommit(&sys_cr, &sql.sql_tuple().0).await?;
        Ok(())
    })
    .await;

    // TODO: add --extension=trigram,unaccent
    let extensions: OdooResult<()> = async {
        let cr = db_cursor(db_name).await?;
        // `with db.cursor() as cr:` — commit on success, close either way
        cr.autoclose(|cr| async move {
            cr.execute("CREATE EXTENSION IF NOT EXISTS pg_trgm", &[]).await?;
            if config::config().unaccent && has_unaccent(&cr).await? != FunctionStatus::Indexable {
                cr.execute("CREATE EXTENSION IF NOT EXISTS unaccent", &[]).await?;
                // From PostgreSQL's point of view, making 'unaccent' immutable is incorrect
                // because it depends on external data - see
                // https://www.postgresql.org/message-id/flat/201012021544.oB2FiTn1041521@wwwmaster.postgresql.org#201012021544.oB2FiTn1041521@wwwmaster.postgresql.org
                // But in the case of Odoo, we consider that those data don't
                // change in the lifetime of a database. If they do change, all
                // indexes created with this function become corrupted!
                cr.execute("ALTER FUNCTION unaccent(text) IMMUTABLE", &[]).await?;
            }
            Ok(())
        })
        .await
    }
    .await;
    if let Err(OdooError::Sql(e)) = &extensions {
        log::warn!("Unable to create PostgreSQL extensions : {e}");
    } else {
        extensions?;
    }
    _check_faketime_mode(db_name).await?;

    // restore legacy behaviour on pg15+
    let grant: OdooResult<()> = async {
        let cr = db_cursor(db_name).await?;
        // `with db.cursor() as cr:` — commit on success, close either way
        cr.autoclose(|cr| async move {
            cr.execute("GRANT CREATE ON SCHEMA PUBLIC TO PUBLIC", &[]).await?;
            Ok(())
        })
        .await
    }
    .await;
    if let Err(OdooError::Sql(e)) = &grant {
        log::warn!("Unable to make public schema public-accessible: {e}");
    } else {
        grant?;
    }
    created
}

/// Initialize a new registry for ``db_name``, installing the necessary
/// base modules and the records for the provided arguments.
///
/// Python keyword-only arguments with defaults: ``user_login='admin'`` —
/// Rust callers pass every argument explicitly.
pub async fn _initialize_db(
    db_name: &str,
    demo: bool,
    user_login: &str,
    user_password: &str,
    lang: &str,
    country_code: Option<&str>,
    phone: Option<&str>,
) -> OdooResult<()> {
    // odoo.tools.config['load_language'] = lang
    let lang = lang.to_string();
    config::update_config(move |cfg| cfg.language = Some(lang));

    // Python:
    //     registry = odoo.modules.registry.Registry.new(db_name, update_module=True, new_db_demo=demo)
    //     with closing(registry.cursor()) as cr:
    //         env = odoo.api.Environment(cr, odoo.api.SUPERUSER_ID, {})
    //         if lang:
    //             modules = env['ir.module.module'].search([('state', '=', 'installed')])
    //             modules._update_translations(lang)
    //             ... main company values from country_code / phone / user_login ...
    //             if main_company_values:
    //                 env.ref('base.main_company').write(main_company_values)
    //         # update admin's password and lang and login
    //         values = {'password': user_password, 'lang': lang}
    //         if user_login:
    //             values['login'] = user_login
    //             emails = odoo.tools.email_split(user_login)
    //             if emails:
    //                 values['email'] = emails[0]
    //         env.ref('base.user_admin').write(values)
    //         cr.commit()
    let _ = (db_name, demo, user_login, user_password, country_code, phone);
    todo!(
        "TODO(port): db.py:415 uses Registry.new(db_name, update_module=True); \
         registry_init::Registry::new_registry derives update_module from the \
         install/upgrade/reinit lists and has no explicit flag (unit odoo-orm)"
    )
}

/// Create a new database (it must not exists) and install the necessary
/// base modules.
///
/// Python keyword-only arguments with defaults: ``user_login='admin'`` —
/// Rust callers pass every argument explicitly.
pub async fn create(
    db_name: &str,
    demo: bool,
    user_login: &str,
    user_password: &str,
    lang: &str,
    country_code: Option<&str>,
    phone: Option<&str>,
) -> OdooResult<()> {
    if !DB_NAME_RE.is_match(db_name) {
        return Err(OdooError::internal(format!("Invalid db_name={}", Value::from(db_name).py_repr())));
    }
    log::info!("Create database `{db_name}`.");
    _create_empty_database(db_name).await?;
    _initialize_db(db_name, demo, user_login, user_password, lang, country_code, phone).await
}

/// Create a new database and filestore ``db_name`` (it must not exists)
/// using ``db_original_name`` as template. If ``neutralize_database``
/// is True then the new database is neutralized.
pub async fn duplicate(db_original_name: &str, db_name: &str, neutralize_database: bool) -> OdooResult<()> {
    if !DB_NAME_RE.is_match(db_name) {
        return Err(OdooError::internal(format!("Invalid db_name={}", Value::from(db_name).py_repr())));
    }
    log::info!("Duplicate database `{db_original_name}` to `{db_name}`.");
    sql_db::close_db(db_original_name).await;
    let db_system = config::config().db_system.clone().unwrap_or_else(|| "postgres".to_string());
    let db = sql_db::db_connect(&db_system, false, false)?;
    let cr = db.cursor(None).await?;
    let created: OdooResult<()> = closing_cr(&cr, |cr| async move {
        // database-altering operations cannot be executed inside a transaction
        // (Python: cr._cnx.autocommit = True)
        _drop_conn(&cr, db_original_name).await?;
        let sql = SQL::format(
            "CREATE DATABASE %s ENCODING 'unicode' TEMPLATE %s",
            [quoted_identifier(&cr, db_name).into(), quoted_identifier(&cr, db_original_name).into()],
        )?;
        execute_autocommit(&cr, &sql.sql_tuple().0).await?;
        Ok(())
    })
    .await;
    created?;

    if neutralize_database {
        // Neutralize the database before it becomes visible to the cron workers
        // Python: with odoo.sql_db.db_connect(db_name).cursor() as cr:
        //             odoo.modules.neutralize.neutralize_database(cr)
        let db = sql_db::db_connect(db_name, false, false)?;
        let cr = db.cursor(None).await?;
        closing_cr(&cr, |cr| async move { crate::neutralize::neutralize_database(&cr).await }).await?;
    }

    // registry = odoo.modules.registry.Registry.new(db_name)
    let registry = odoo_orm::registry::Registry::new_registry(
        db_name.to_string(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
        15,
    )
    .await?;
    let cr = registry.cursor(false).await?;
    closing_cr(&cr, |cr| async move {
        // force generation of a new dbuuid
        // env = odoo.api.Environment(cr, odoo.api.SUPERUSER_ID, {})
        // env['ir.config_parameter'].init(force=True)
        let env = Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), true, Arc::clone(&registry))?;
        let mut kwargs = Object::new();
        kwargs.insert("force".into(), Value::from(true));
        env.model("ir.config_parameter").call("init", &[], &kwargs).await?;
        Ok(())
    })
    .await?;

    let from_fs = config::config().filestore(db_original_name);
    let to_fs = config::config().filestore(db_name);
    if from_fs.exists() && !to_fs.exists() {
        copy_dir(&from_fs, &to_fs)?;
    }
    Ok(())
}

/// Try to terminate all other connections that might prevent dropping
/// the database.
pub async fn _drop_conn(cr: &sql_db::Cursor, db_name: &str) -> OdooResult<()> {
    // Python asserts cr.dbname == config['db_system'] and cr._cnx.autocommit;
    // the Rust cursor has no autocommit flag (see execute_autocommit).
    debug_assert_eq!(cr.dbname(), config::config().db_system.as_deref().unwrap_or("postgres"));
    let result = cr
        .execute(
            r#"
            SELECT pg_terminate_backend(pid)
              FROM pg_stat_activity
             WHERE datname = %s
               AND pid != pg_backend_pid()
        "#,
            &[Value::from(db_name)],
        )
        .await;
    // with suppress(psycopg2.Error)
    match result {
        Err(OdooError::Sql(_)) => Ok(()),
        other => other,
    }
}

/// Drop the database ``db_name`` and remove its filestore.
pub async fn drop(db_name: &str) -> OdooResult<()> {
    // odoo.modules.registry.Registry.delete(db_name)
    odoo_orm::registry::Registry::delete(db_name);

    sql_db::close_db(db_name).await;

    let db_system = config::config().db_system.clone().unwrap_or_else(|| "postgres".to_string());
    let db = sql_db::db_connect(&db_system, false, false)?;
    let cr = db.cursor(None).await?;
    closing_cr(&cr, |cr| async move {
        // database-altering operations cannot be executed inside a transaction
        // (Python: cr._cnx.autocommit = True)
        _drop_conn(&cr, db_name).await?;
        let sql = SQL::format("DROP DATABASE %s", [quoted_identifier(&cr, db_name).into()])?;
        if let Err(e) = execute_autocommit(&cr, &sql.sql_tuple().0).await {
            return Err(add_note(e, &format!("When trying to drop {db_name}")));
        }
        log::info!("DROP DB: {db_name}");
        Ok(())
    })
    .await?;

    let fs = config::config().filestore(db_name);
    if fs.exists() {
        std::fs::remove_dir_all(&fs)?;
    }
    Ok(())
}

/// `"%d.%d" % divmod(cr._obj.connection.server_version / 100, 100)`: the
/// psycopg2 `server_version` integer is `major * 10000 + minor * 100 + patch`.
fn pg_version_string(server_version: f64) -> String {
    let divided = server_version / 100.0;
    let major = (divided / 100.0).floor();
    let minor = divided - major * 100.0;
    format!("{}.{}", major as i64, minor as i64)
}

/// Build the manifest of a dump; `dump()` writes it as JSON with an indent of
/// four spaces.
pub async fn _dump_db_manifest(cr: &sql_db::Cursor) -> OdooResult<serde_json::Value> {
    // Python reads `cr._obj.connection.server_version`; the Rust cursor does
    // not expose the server version, so it is asked to the server instead.
    cr.execute("SELECT current_setting('server_version_num')::int", &[]).await?;
    let server_version = cr
        .fetchone()
        .await?
        .and_then(|mut row| row.drain(..).next())
        .and_then(|value| value.to_i64())
        .ok_or_else(|| OdooError::internal("no server_version_num returned"))?;
    let pg_version = pg_version_string(server_version as f64);
    cr.execute("SELECT name, latest_version FROM ir_module_module WHERE state = 'installed'", &[]).await?;
    let mut modules = serde_json::Map::new();
    for row in cr.fetchall().await? {
        let mut row = row.into_iter();
        let name = row
            .next()
            .and_then(|value| value.as_str().map(str::to_string))
            .ok_or_else(|| OdooError::internal("missing module name in the dump manifest"))?;
        let latest_version = row.next().unwrap_or(Value::Null).to_json();
        modules.insert(name, latest_version);
    }
    Ok(json!({
        "odoo_dump": "1",
        "db_name": cr.dbname(),
        "version": release::VERSION,
        "version_info": [
            release::VERSION_MAJOR,
            release::VERSION_MINOR,
            release::VERSION_MICRO,
            release::RELEASE_LEVEL,
            release::RELEASE_SERIAL,
        ],
        "major_version": release::major_version(),
        "pg_version": pg_version,
        "modules": modules,
    }))
}

/// `json.dump(manifest, manifest_file, indent=4)`.
fn write_json_indent_4<W: std::io::Write>(writer: &mut W, value: &serde_json::Value) -> OdooResult<()> {
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut serializer = serde_json::Serializer::with_formatter(writer, formatter);
    value.serialize(&mut serializer)?;
    Ok(())
}

/// `secrets.token_hex()`: 32 random bytes as 64 lowercase hex characters.
fn token_hex() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Dump database `db` into file-like object `stream` if stream is None
/// return a file object with the dump
///
/// (The Rust port always writes into `dump_file`. Python keyword-only
/// arguments with defaults: ``backup_format='zip'``, ``with_filestore=True``.)
pub async fn dump(
    db_name: &str,
    dump_file: &mut dyn std::io::Write,
    backup_format: &str,
    with_filestore: bool,
) -> OdooResult<()> {
    if backup_format != "zip" && backup_format != "dump" {
        return Err(OdooError::internal(format!(
            "unknown backup_format: {}",
            Value::from(backup_format).py_repr()
        )));
    }
    if !exist(db_name).await? {
        return Err(OdooError::internal(format!("Database {} doesn't exist", Value::from(db_name).py_repr())));
    }

    log::info!(
        "DUMP DB: {db_name} format {backup_format} {} filestore",
        if with_filestore { "with" } else { "without" }
    );

    let pg_dump = misc::find_pg_tool("pg_dump")?;
    let env = misc::exec_pg_environ();

    if backup_format == "zip" {
        let dump_dir = tempfile::tempdir()?;
        if with_filestore {
            let filestore = config::config().filestore(db_name);
            if filestore.exists() {
                copy_dir(&filestore, &dump_dir.path().join("filestore"))?;
            }
        }
        let manifest_path = dump_dir.path().join("manifest.json");
        let mut manifest_file = std::fs::File::create(&manifest_path)?;
        {
            // `with odoo.sql_db.db_connect(db_name).cursor() as cr:`
            let manifest =
                db_cursor(db_name).await?.autoclose(|cr| async move { _dump_db_manifest(&cr).await }).await?;
            write_json_indent_4(&mut manifest_file, &manifest)?;
        }
        // cmd.insert(-1, '--file=' + os.path.join(dump_dir, 'dump.sql'))
        let mut command = Command::new(&pg_dump);
        command
            .arg("--no-owner")
            .arg(format!("--file={}", dump_dir.path().join("dump.sql").display()))
            .arg(db_name)
            .envs(env.iter().map(|(name, value)| (name.as_str(), value.as_str())))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let status = command.status()?;
        if !status.success() {
            return Err(OdooError::internal(format!("pg_dump failed: {status}")));
        }
        zip_dump_dir(dump_dir.path(), dump_file)?;
    } else {
        // cmd.insert(-1, '--format=c')
        // proc = subprocess.Popen(cmd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
        // shutil.copyfileobj(proc.stdout, dump_file)
        let mut command = Command::new(&pg_dump);
        command
            .arg("--no-owner")
            .arg("--format=c")
            .arg(db_name)
            .envs(env.iter().map(|(name, value)| (name.as_str(), value.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let mut child = command.spawn()?;
        let mut stdout = child.stdout.take().expect("pg_dump stdout is piped");
        std::io::copy(&mut stdout, dump_file)?;
        // Python does not check the exit status; wait to reap the process.
        child.wait()?;
    }
    Ok(())
}

/// Port of `osutil.zip_dir(dump_dir, dump_file, include_dir=False,
/// fnct_sort=lambda file_name: file_name != 'dump.sql')` as used by [`dump`]:
/// walk the tree top-down, skip the `.pyc`, `.pyo`, `.swp` and `.DS_Store`
/// files, write the files of each directory sorted with the sort key (so that
/// `dump.sql`, whose key is `False`, comes first), with deflate compression
/// and zip64 enabled (`allowZip64=True`). The entries are relative to `path`
/// (`include_dir=False`) and use `/` separators. `odoo_tools::osutil::zip_dir`
/// is not available in this unit, hence the local port.
fn zip_dump_dir(path: &Path, stream: &mut dyn std::io::Write) -> OdooResult<()> {
    // The zip crate back-patches the central directory and needs a `Seek`
    // writer, while the Python ZipFile streams into unseekable file objects
    // with data descriptors; the archive is built in memory and written at
    // once (deviation: the dump archive is held in memory).
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    zip_walk(&mut writer, &options, path, path)?;
    let buffer = writer.finish().map_err(zip_error)?.into_inner();
    stream.write_all(&buffer)?;
    stream.flush()?;
    Ok(())
}

/// One `os.walk(path)` step: write the regular files of `dir` (sorted with the
/// `fnct_sort` key), then recurse into the subdirectories.
fn zip_walk(
    writer: &mut zip::ZipWriter<std::io::Cursor<Vec<u8>>>,
    options: &zip::write::SimpleFileOptions,
    root: &Path,
    dir: &Path,
) -> OdooResult<()> {
    let mut names: Vec<String> = Vec::new();
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            subdirs.push(entry.path());
        } else if file_type.is_file() {
            // Symlinks are skipped: os.walk does not descend into directory
            // symlinks either, and a file symlink's target is not followed.
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    // filenames = sorted(filenames, key=fnct_sort): `dump.sql` (False) first
    names.sort_by_key(|name| name != "dump.sql");
    for name in names {
        // bname, ext = os.path.splitext(fname); ext = ext or bname
        let (bname, ext) = splitext(&name);
        let ext = if ext.is_empty() { bname } else { ext };
        if ext == ".pyc" || ext == ".pyo" || ext == ".swp" || ext == ".DS_Store" {
            continue;
        }
        let fpath = dir.join(&name);
        // fpath[len_prefix:]: the entry name relative to the zipped root
        let entry_name = match fpath.strip_prefix(root) {
            Ok(relative) => relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            Err(_) => name.clone(),
        };
        writer.start_file(entry_name, options.clone()).map_err(zip_error)?;
        writer.write_all(&std::fs::read(&fpath)?)?;
    }
    for subdir in subdirs {
        zip_walk(writer, options, root, &subdir)?;
    }
    Ok(())
}

/// `os.path.splitext` for a bare filename: the extension is everything from
/// the last dot to the end, ignoring leading dots.
fn splitext(fname: &str) -> (&str, &str) {
    // Python's genericpath._splitext with no separator (the callers pass
    // basenames): the last dot starts an extension only when a non-dot
    // character precedes it in the name.
    let Some(dot_index) = fname.rfind('.') else {
        return (fname, "");
    };
    let mut filename_index = 0usize;
    while filename_index < dot_index {
        if !fname[filename_index..].starts_with('.') {
            return (&fname[..dot_index], &fname[dot_index..]);
        }
        filename_index += 1;
    }
    (fname, "")
}

fn zip_error(e: zip::result::ZipError) -> OdooError {
    OdooError::internal(format!("zip error: {e}"))
}

// `copy` and `filestore_path` are consumed by the registry part below (unit
// orm-registry), which is currently unreachable.
#[allow(unreachable_code, unused_variables, unused_assignments)]
pub async fn restore(db_name: &str, dump_path: &Path, copy: bool, neutralize_database: bool) -> OdooResult<()> {
    if exist(db_name).await? {
        return Err(OdooError::internal(format!("Database {} already exists", Value::from(db_name).py_repr())));
    }

    log::info!("RESTORING DB: {db_name}");
    _create_empty_database(db_name).await?;

    let mut filestore_path: Option<PathBuf> = None;
    {
        let dump_dir = tempfile::tempdir()?;
        let file = std::fs::File::open(dump_path)?;
        let mut archive = zip::ZipArchive::new(file).map_err(zip_error)?;
        // only extract known members!
        let filestore: Vec<String> =
            archive.file_names().filter(|name| name.starts_with("filestore/")).map(str::to_string).collect();
        let mut members = filestore.clone();
        members.push("dump.sql".to_string());
        if !archive.file_names().any(|name| name == "dump.sql") {
            // Python: z.extractall(dump_dir, ['dump.sql'] + filestore) raises KeyError
            return Err(OdooError::internal("there is no item named 'dump.sql' in the archive"));
        }
        for name in &members {
            // like zipfile.extractall: drop drive letters and the empty, '.'
            // and '..' path components before writing
            let safe: PathBuf = name
                .split(['/', '\\'])
                .filter(|part| !part.is_empty() && *part != "." && *part != "..")
                .collect();
            let out_path = dump_dir.path().join(safe);
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut entry = archive.by_name(name).map_err(zip_error)?;
            let mut out = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out)?;
        }
        if !filestore.is_empty() {
            filestore_path = Some(dump_dir.path().join("filestore"));
        }

        // subprocess.run([find_pg_tool('psql'), '--dbname', db_name, '--command',
        //                 f'\\restrict {secrets.token_hex()}', '--file', dump.sql,
        //                 '--quiet'], env=exec_pg_environ(), stdout=DEVNULL,
        //                stderr=STDOUT, check=True)
        let psql = misc::find_pg_tool("psql")?;
        let env = misc::exec_pg_environ();
        let mut command = Command::new(psql);
        command
            .args([
                "--dbname",
                db_name,
                "--command",
                &format!("\\restrict {}", token_hex()),
                "--file",
                &dump_dir.path().join("dump.sql").to_string_lossy(),
                "--quiet",
            ])
            .envs(env.iter().map(|(name, value)| (name.as_str(), value.as_str())))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let status = command.status()?;
        if !status.success() {
            return Err(OdooError::internal(format!("psql failed: {status}")));
        }

        if neutralize_database {
            // Neutralize the database before it becomes visible to the cron workers
            // Python: with odoo.sql_db.db_connect(db_name).cursor() as cr:
            //             odoo.modules.neutralize.neutralize_database(cr)
            let db = sql_db::db_connect(db_name, false, false)?;
            let neutralize_cr = db.cursor(None).await?;
            closing_cr(&neutralize_cr, |cr| async move {
                crate::neutralize::neutralize_database(&cr).await
            })
            .await?;
        }

        // registry = odoo.modules.registry.Registry.new(db_name)
        let registry = odoo_orm::registry::Registry::new_registry(
            db_name.to_string(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
            15,
        )
        .await?;
        let cr = registry.cursor(false).await?;
        closing_cr(&cr, |cr| async move {
            let env = Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), true, Arc::clone(&registry))?;
            if copy {
                // if it's a copy of a database, force generation of a new dbuuid
                let mut kwargs = Object::new();
                kwargs.insert("force".into(), Value::from(true));
                env.model("ir.config_parameter").call("init", &[], &kwargs).await?;
            }

            if let Some(filestore_path) = filestore_path {
                // filestore_dest = env['ir.attachment']._filestore()
                let filestore_dest = env
                    .model("ir.attachment")
                    .call("_filestore", &[], &Object::new())
                    .await?;
                let filestore_dest = match filestore_dest {
                    odoo_orm::method::Ret::Value(value) => value
                        .as_str()
                        .map(str::to_string)
                        .ok_or_else(|| OdooError::internal("_filestore did not return a path"))?,
                    _ => return Err(OdooError::internal("_filestore did not return a path")),
                };
                // shutil.move(filestore_path, filestore_dest)
                move_dir(&filestore_path, Path::new(&filestore_dest))?;
            }
            Ok(())
        })
        .await?;
    }

    log::info!("RESTORE DB: {db_name}");
    Ok(())
}

pub async fn rename(old_name: &str, new_name: &str) -> OdooResult<()> {
    // odoo.modules.registry.Registry.delete(old_name)
    odoo_orm::registry::Registry::delete(old_name);

    sql_db::close_db(old_name).await;

    let db_system = config::config().db_system.clone().unwrap_or_else(|| "postgres".to_string());
    let db = sql_db::db_connect(&db_system, false, false)?;
    let cr = db.cursor(None).await?;
    closing_cr(&cr, |cr| async move {
        // database-altering operations cannot be executed inside a transaction
        // (Python: cr._cnx.autocommit = True)
        _drop_conn(&cr, old_name).await?;
        let sql = SQL::format(
            "ALTER DATABASE %s RENAME TO %s",
            [quoted_identifier(&cr, old_name).into(), quoted_identifier(&cr, new_name).into()],
        )?;
        if let Err(e) = execute_autocommit(&cr, &sql.sql_tuple().0).await {
            return Err(add_note(e, &format!("Renaming {old_name} to {new_name}")));
        }
        log::info!("RENAME DB: {old_name} -> {new_name}");
        Ok(())
    })
    .await?;

    let old_fs = config::config().filestore(old_name);
    let new_fs = config::config().filestore(new_name);
    if old_fs.exists() && !new_fs.exists() {
        move_dir(&old_fs, &new_fs)?;
    }
    Ok(())
}

pub async fn list_dbs(force: bool) -> OdooResult<Vec<String>> {
    if !force {
        verify_db_management_enabled()?;
    }

    let config = config::config();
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
    // tuple({'postgres', chosen_template}) — a set, rendered as a tuple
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
            log::error!("Listing databases failed:\n{e}");
            Ok(Vec::new())
        }
        Err(e) => Err(e),
    }
}

pub async fn exist(db_name: &str) -> OdooResult<bool> {
    // try: db_connect(db_name).cursor().close() except OperationalError: False
    let attempt: OdooResult<()> = async {
        let cr = db_cursor(db_name).await?;
        cr.close().await?;
        Ok(())
    }
    .await;
    match attempt {
        Ok(()) => Ok(true),
        Err(e) if is_operational_error(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// `shutil.copytree(from, to)`: recursive copy, symlinks are followed.
fn copy_dir(from: &Path, to: &Path) -> OdooResult<()> {
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let destination = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &destination)?;
        } else {
            std::fs::copy(entry.path(), &destination)?;
        }
    }
    Ok(())
}

/// `shutil.move(src, dst)`: rename when possible, copy and delete otherwise.
fn move_dir(from: &Path, to: &Path) -> OdooResult<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_dir(from, to)?;
    std::fs::remove_dir_all(from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_name_validation() {
        for valid in ["mydb", "My_Db-2.0", "test-1.2"] {
            assert!(DB_NAME_RE.is_match(valid), "{valid}");
        }
        for invalid in ["", "a", "_lead", ".lead", "-lead", "my db", "my/db", "mydb!", "тест", "mydb\n"] {
            assert!(!DB_NAME_RE.is_match(invalid), "{invalid}");
        }
    }

    #[test]
    fn function_status_values() {
        // FunctionStatus(IntEnum)
        assert_eq!(FunctionStatus::Missing as i32, 0);
        assert_eq!(FunctionStatus::Present as i32, 1);
        assert_eq!(FunctionStatus::Indexable as i32, 2);
        assert_ne!(FunctionStatus::Missing, FunctionStatus::Indexable);
    }

    #[test]
    fn parse_zone_tab_data() {
        let all = vec![
            "Europe/Vienna".to_string(),
            "America/New_York".to_string(),
            "America/Los_Angeles".to_string(),
        ];
        let content = "#comments are skipped\n\
                       AT\t+4720+01320\tEurope/Vienna\tcomment\n\
                       US\t+404251-0740023\tAmerica/New_York\n\
                       US\t+340458-1181436\tAmerica/Los_Angeles\n\
                       XX\t+0000+0000\tNot/AZone\n";
        let zonemap = parse_zone_tab(content, &all);
        assert_eq!(zonemap.get("AT").unwrap(), &["Europe/Vienna"]);
        // zones are appended in file order
        assert_eq!(zonemap.get("US").unwrap(), &["America/New_York", "America/Los_Angeles"]);
        // zones missing from all_timezones are skipped
        assert!(!zonemap.contains_key("XX"));
    }

    #[test]
    #[should_panic(expected = "not enough values")]
    fn zone_tab_needs_three_fields() {
        // Python: code, _coordinates, zone = line.split(None, 4)[:3] raises ValueError
        parse_zone_tab("one two\n", &[]);
    }

    #[test]
    fn country_timezones_is_cached_and_valid() {
        // On this machine there is no zone.tab: the mapping is empty, like
        // Python's without tzdata and without PYTHONTZPATH on Windows.
        let zonemap = country_timezones();
        for (code, zones) in zonemap {
            assert!(!code.is_empty());
            assert!(!zones.is_empty());
        }
        // functools.cache: the same map is returned every time
        assert!(std::ptr::eq(country_timezones(), zonemap));
    }

    #[test]
    fn pg_version_strings() {
        assert_eq!(pg_version_string(160002.0), "16.0");
        assert_eq!(pg_version_string(150402.0), "15.4");
        assert_eq!(pg_version_string(170000.0), "17.0");
        assert_eq!(pg_version_string(90204.0), "9.2");
    }

    #[test]
    fn manifest_json_is_indented_with_four_spaces() {
        let manifest = json!({"odoo_dump": "1", "modules": {}});
        let mut out: Vec<u8> = Vec::new();
        write_json_indent_4(&mut out, &manifest).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "{\n    \"odoo_dump\": \"1\",\n    \"modules\": {}\n}");
    }

    #[test]
    fn error_messages_use_python_repr() {
        let e = database_exists_error(format!("Database {} already exists!", Value::from("mydb").py_repr()));
        assert_eq!(e.to_string(), "Database 'mydb' already exists!");
        let e = OdooError::internal(format!("Invalid db_name={}", Value::from("bad db").py_repr()));
        assert_eq!(e.to_string(), "Invalid db_name='bad db'");
    }

    #[test]
    fn token_hex_has_64_lowercase_hex_chars() {
        let value = token_hex();
        assert_eq!(value.len(), 64);
        assert!(value.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn splitext_like_python() {
        assert_eq!(splitext("dump.sql"), ("dump", ".sql"));
        assert_eq!(splitext("module.pyc"), ("module", ".pyc"));
        assert_eq!(splitext("noext"), ("noext", ""));
        // leading dots are ignored
        assert_eq!(splitext(".DS_Store"), (".DS_Store", ""));
        assert_eq!(splitext(".hidden"), (".hidden", ""));
        assert_eq!(splitext("..x"), ("..x", ""));
        assert_eq!(splitext(".."), ("..", ""));
        // the last dot wins
        assert_eq!(splitext("a.tar.gz"), ("a.tar", ".gz"));
        assert_eq!(splitext("a..b"), ("a.", ".b"));
        assert_eq!(splitext(".x.y"), (".x", ".y"));
        // a trailing dot is an empty extension
        assert_eq!(splitext("a."), ("a", "."));
        assert_eq!(splitext("ab."), ("ab", "."));
    }

    #[test]
    fn zip_dump_dir_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("filestore").join("a")).unwrap();
        std::fs::write(dir.path().join("dump.sql"), b"SELECT 1;").unwrap();
        std::fs::write(dir.path().join("manifest.json"), b"{\"odoo_dump\": \"1\"}").unwrap();
        std::fs::write(dir.path().join("filestore").join("a").join("b.txt"), b"hello").unwrap();
        std::fs::write(dir.path().join("module.pyc"), b"junk").unwrap();
        std::fs::write(dir.path().join(".DS_Store"), b"junk").unwrap();

        let mut buffer: Vec<u8> = Vec::new();
        zip_dump_dir(dir.path(), &mut buffer).unwrap();

        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(buffer)).unwrap();
        let names: Vec<String> = archive.file_names().map(str::to_string).collect();
        // dump.sql comes first: fnct_sort=lambda file_name: file_name != 'dump.sql'
        assert_eq!(names[0], "dump.sql");
        assert!(names.contains(&"manifest.json".to_string()));
        assert!(names.contains(&"filestore/a/b.txt".to_string()));
        assert!(!names.iter().any(|name| name.ends_with(".pyc") || name.ends_with(".DS_Store")));
        let content = {
            let mut dump = archive.by_name("dump.sql").unwrap();
            let mut content = Vec::new();
            dump.read_to_end(&mut content).unwrap();
            content
        };
        assert_eq!(content, b"SELECT 1;");
        let content = {
            let mut manifest = archive.by_name("manifest.json").unwrap();
            let mut content = Vec::new();
            manifest.read_to_end(&mut content).unwrap();
            content
        };
        assert_eq!(content, b"{\"odoo_dump\": \"1\"}");
    }

    #[tokio::test]
    async fn config_dependant_behaviour() {
        // Restore the default configuration afterwards (the other tests do not
        // depend on it, but be polite).
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                odoo::config::set_config(odoo::config::Config::default());
            }
        }
        let _restore = Restore;

        // verify_admin_password: empty password, bad password, good password
        odoo::config::update_config(|cfg| cfg.admin_passwd = odoo::config::hash_password("admin-secret"));
        assert!(matches!(verify_admin_password(""), Err(OdooError::AccessDenied(_))));
        assert!(matches!(verify_admin_password("wrong"), Err(OdooError::AccessDenied(_))));
        assert!(verify_admin_password("admin-secret").is_ok());

        // verify_db_management_enabled / list_dbs shortcut on --database
        odoo::config::update_config(|cfg| {
            cfg.list_db = true;
            cfg.db_filter = None;
            cfg.db_name = Some(vec!["b".to_string(), "a".to_string(), "c".to_string()]);
        });
        assert!(verify_db_management_enabled().is_ok());
        // no --db-filter and --database passed: the sorted value of --database,
        // no PostgreSQL server is contacted
        assert_eq!(list_dbs(false).await.unwrap(), vec!["a", "b", "c"]);
        odoo::config::update_config(|cfg| cfg.list_db = false);
        assert!(matches!(verify_db_management_enabled(), Err(OdooError::AccessDenied(_))));
        assert!(matches!(list_dbs(false).await, Err(OdooError::AccessDenied(_))));
        // force=True skips the verification and still uses --database
        assert_eq!(list_dbs(true).await.unwrap(), vec!["a", "b", "c"]);
    }
}
