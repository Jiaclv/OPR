//! Port of `odoo/cli/server.py` (unit: cli-base).
//!
//! OpenERP - Server
//! OpenERP is an ERP+CRM program for small and medium businesses.
//!
//! The whole source code is distributed under the terms of the
//! GNU Public Licence.
//!
//! (c) 2003-TODAY, Fabien Pinckaers - OpenERP SA

use std::path::Path;

// Nothing of the prelude is used by this command; the glob import is the
// file header convention of the port.
#[allow(unused_imports)]
use odoo::prelude::*;

use crate::cli_command::parse_config;

// Also use the `odoo` logger for the main script.
// _logger = logging.getLogger('odoo')

/// Whether the process runs as 'root' (`os.getuid() == 0` on POSIX systems).
///
/// (The uid is read from `/proc/self`, which only exists on Linux; on the
/// other platforms no warning is emitted.)
#[cfg(unix)]
fn is_root_user() -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").map(|meta| meta.uid()).unwrap_or(u32::MAX) == 0
}

/// `check_root_user()`: warn if the process's user is 'root' (on POSIX
/// system).
pub fn check_root_user() {
    #[cfg(unix)]
    if is_root_user() {
        eprintln!("Running as user 'root' is a security risk.");
    }
}

/// `check_postgres_user()`: exit if the configured database user is
/// 'postgres'. The returned value is the `sys.exit(1)` code when the user is
/// 'postgres', `0` otherwise.
///
/// This function assumes the configuration has been initialized.
pub fn check_postgres_user() -> i32 {
    // (config['db_user'] or os.environ.get('PGUSER')) == 'postgres'
    let config = odoo::config::config();
    let db_user = config.db_user.as_deref().filter(|user| !user.is_empty());
    let env_user = std::env::var("PGUSER").ok().filter(|user| !user.is_empty());
    if db_user.or(env_user.as_deref()) == Some("postgres") {
        eprintln!("Using the database user 'postgres' is a security risk, aborting.");
        return 1;
    }
    0
}

/// `report_configuration()`'s `database: %s@%s:%s` values: the configured
/// user/host/port, each falling back to the `PGUSER`/`PGHOST`/`PGPORT`
/// environment variable, then to `'default'`.
fn database_location(config: &odoo::config::Config, getenv: &dyn Fn(&str) -> Option<String>) -> (String, String, String) {
    let config_or_env = |value: Option<&str>, env_name: &str| -> String {
        value
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| getenv(env_name))
            .unwrap_or_else(|| "default".to_string())
    };
    let host = config_or_env(config.db_host.as_deref(), "PGHOST");
    let port = config_or_env(config.db_port.map(|p| p.to_string()).as_deref(), "PGPORT");
    let user = config_or_env(config.db_user.as_deref(), "PGUSER");
    (user, host, port)
}

/// `report_configuration()`: log the server version and some configuration
/// values.
///
/// This function assumes the configuration has been initialized.
pub fn report_configuration() {
    let config = odoo::config::config();
    // import odoo.release; _logger.info("Odoo version %s", odoo.release.version)
    log::info!("Odoo version {}", odoo::release::VERSION);
    if let Some(config_file) = config.config_file.as_deref().filter(|f| Path::new(f).is_file()) {
        log::info!("Using configuration file at {config_file}");
    }
    // Python logs odoo.addons.__path__, the sys.path the modules unit's
    // initialize_sys_path() builds; the configured addons paths are the
    // closest value available in this crate.
    log::info!("addons paths: {:?}", config.addons_path);
    if !config.upgrade_path.is_empty() {
        log::info!("upgrade path: {:?}", config.upgrade_path);
    }
    if !config.pre_upgrade_scripts.is_empty() {
        log::info!("extra upgrade scripts: {:?}", config.pre_upgrade_scripts);
    }
    let (user, host, port) = database_location(&config, &|name| std::env::var(name).ok());
    log::info!("database: {user}@{host}:{port}");
    if config.has_db_replica() {
        let replica_host = config.db_replica_host.as_deref().filter(|h| !h.is_empty()).unwrap_or("default");
        let replica_port = config
            .db_replica_port
            .map(|p| p.to_string())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "default".to_string());
        log::info!("replica database: {user}@{replica_host}:{replica_port}");
    }
    // Python warns when sys.version_info[:2] > odoo.release.MAX_PY_VERSION:
    // there is no Python runtime to check in the Rust port.
}

/// `rm_pid_file(main_pid)`: remove the pidfile of the main process, ignore
/// errors.
pub fn rm_pid_file(main_pid: u32) {
    let config = odoo::config::config();
    if let Some(pidfile) = config.pidfile.as_deref().filter(|p| !p.is_empty()) {
        if main_pid == std::process::id() {
            // except OSError: pass
            let _ = std::fs::remove_file(pidfile);
        }
    }
}

/// `setup_pid_file()`: create a file with the process id written in it.
///
/// Python registers [`rm_pid_file`] with `atexit`; Rust has no atexit hook,
/// so the pidfile is only written here (deviation).
///
/// This function assumes the configuration has been initialized.
pub fn setup_pid_file() {
    // `odoo.evented` is only true under the gevent server, which is not
    // ported: like the threaded server of the Python source, the Rust server
    // always writes the pidfile.
    let config = odoo::config::config();
    if let Some(pidfile) = config.pidfile.as_deref().filter(|p| !p.is_empty()) {
        let pid = std::process::id();
        if let Ok(mut fd) = std::fs::File::create(pidfile) {
            use std::io::Write;
            let _ = write!(fd, "{pid}");
        }
    }
}

/// `server.main`'s database auto-creation:
///
/// ```python
/// for db_name in config['db_name']:
///     try:
///         db._create_empty_database(db_name)
///         config['init']['base'] = True
///     except InsufficientPrivilege as err:
///         _logger.info("Could not determine if database %s exists, "
///                      "skipping auto-creation: %s", db_name, err)
///     except db.DatabaseExists:
///         pass
/// ```
///
/// `db.DatabaseExists` is the `UserError` of
/// [`odoo_modules::db::database_exists_error`]; `psycopg2.errors.
/// InsufficientPrivilege` is the SQLSTATE 42501 (the port's SQL errors carry
/// their code).
async fn create_empty_database_and_enable_base(db_name: &str) {
    match odoo_modules::db::_create_empty_database(db_name).await {
        Ok(()) => {
            // config['init']['base'] = True
            odoo::config::update_config(|config| config.init.push("base".to_string()));
        }
        // except db.DatabaseExists: pass
        Err(OdooError::UserError(_)) => {}
        // except InsufficientPrivilege as err: info log
        Err(OdooError::Sql(sql)) if sql.code == "42501" => {
            log::info!(
                "Could not determine if database {} exists, skipping auto-creation: {}",
                Value::from(db_name).py_repr(),
                sql,
            );
        }
        // any other exception propagates (the Python source has no other arm)
        Err(err) => panic!("{err}"),
    }
}

/// `rc = server.start(preload=config['db_name'], stop=stop)`; an exception of
/// `start()` ends the Python source in a traceback — exit code 1 here.
async fn start_server(preload: Option<Vec<String>>, stop: bool) -> i32 {
    match crate::server::start(preload, stop).await {
        Ok(rc) => rc,
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

/// `server.main(args)`: the default command.
pub async fn main(args: Vec<String>) -> i32 {
    check_root_user();
    // config.parse_config(args, setup_logging=True)
    if let Err(err) = parse_config(&args) {
        // Python's parse_config ends in parser.error(): the message on
        // stderr and exit code 2.
        eprintln!("{err}");
        return 2;
    }
    let code = check_postgres_user();
    if code != 0 {
        return code;
    }
    report_configuration();

    let config = odoo::config::config();
    // for db_name in config['db_name']:
    let db_names: Vec<String> = config.db_name.iter().flatten().cloned().collect();
    for db_name in db_names {
        create_empty_database_and_enable_base(&db_name).await;
    }

    let stop = config.stop_after_init;
    let preload = config.db_name.clone();

    // setup_pid_file()
    setup_pid_file();
    // rc = server.start(preload=config['db_name'], stop=stop); sys.exit(rc)
    start_server(preload, stop).await
}

/// `class Server(Command)`: "Start the odoo server (default command)".
///
/// `Server.run(args)`.
pub async fn run(args: Vec<String>) -> i32 {
    // config.parser.prog = self.prog — the prog is built from argv in the
    // Rust port, there is no parser object to rename.
    main(args).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_user_check_exits_for_postgres() {
        // config['db_user'] == 'postgres'
        odoo::config::set_config(odoo::config::Config {
            db_user: Some("postgres".to_string()),
            ..Default::default()
        });
        assert_eq!(check_postgres_user(), 1);

        // any other user is fine; put the configuration back to the defaults
        odoo::config::set_config(odoo::config::Config {
            db_user: Some("odoo".to_string()),
            ..Default::default()
        });
        assert_eq!(check_postgres_user(), 0);
        odoo::config::set_config(odoo::config::Config::default());
        assert_eq!(check_postgres_user(), 0);
    }

    #[test]
    fn database_location_falls_back_to_the_environment() {
        let config = odoo::config::Config::default();
        let getenv = |name: &str| match name {
            "PGHOST" => Some("pg.internal".to_string()),
            _ => None,
        };
        let (user, host, port) = database_location(&config, &getenv);
        assert_eq!(user, "default");
        assert_eq!(host, "pg.internal");
        assert_eq!(port, "default");

        let config = odoo::config::Config {
            db_user: Some(String::new()), // empty is falsy, like Python's or
            db_host: Some("db.example.com".to_string()),
            db_port: Some(5433),
            ..Default::default()
        };
        let (user, host, port) = database_location(&config, &|_| None);
        assert_eq!(user, "default");
        assert_eq!(host, "db.example.com");
        assert_eq!(port, "5433");
    }
}
