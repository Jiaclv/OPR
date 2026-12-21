//! Port of `odoo/tools/config.py`: the option table built by
//! `configmanager._build_cli`, the option type checkers
//! (`_OdooOption.TYPE_CHECKER`) and formatters (`_OdooOption.TYPE_FORMATTER`),
//! and the filesystem helpers they need (`_normalize`, `appdirs`, the default
//! `data_dir` / rcfile computed by `_load_default_options`).

use std::path::PathBuf;

use crate::exceptions::{OdooError, OdooResult};
use crate::loglevels;
use crate::value::Value;

/// `ALL_DEV_MODE`: the features `--dev=all` expands to.
pub const ALL_DEV_MODE: [&str; 4] = ["access", "qweb", "reload", "xml"];

/// `DEFAULT_SERVER_WIDE_MODULES` / `REQUIRED_SERVER_WIDE_MODULES`.
pub const DEFAULT_SERVER_WIDE_MODULES: [&str; 3] = ["base", "rpc", "web"];
pub const REQUIRED_SERVER_WIDE_MODULES: [&str; 2] = ["base", "web"];

/// File options of future Odoo versions, to mute the unknown warning.
pub const FUTURE_OPTIONS: [&str; 1] = ["with_test_data"];

/// `configmanager.aliases`: map old option name -> new name.
pub const ALIASES: [(&str, &str); 3] = [
    ("import_image_maxbytes", "import_file_maxbytes"),
    ("import_image_regex", "import_url_regex"),
    ("import_image_timeout", "import_file_timeout"),
];

/// `DEFAULT_COLOR_SPEC`: optional `[colors]` options.
pub const DEFAULT_COLOR_SPEC: [(&str, &str); 8] = [
    ("pid", "never"),
    ("loglevel", "auto"),
    ("session_id", "never"),
    ("http_request_line", "auto"),
    ("http_response_body", "auto"),
    ("perf", "auto"),
    ("cursor_mode", "auto"),
    ("sql", "auto"),
];

/// `configmanager.colors`: no color until `load_color_options()` ran.
#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    pub pid: bool,
    pub loglevel: bool,
    pub session_id: bool,
    pub http_request_line: bool,
    pub http_response_body: bool,
    pub perf: bool,
    pub cursor_mode: bool,
    pub sql: bool,
}

impl Default for Colors {
    fn default() -> Self {
        Colors::all(false)
    }
}

impl Colors {
    /// All spec entries set to the same value (`NO_COLOR`/`FORCE_COLOR`).
    pub fn all(value: bool) -> Self {
        Colors {
            pid: value,
            loglevel: value,
            session_id: value,
            http_request_line: value,
            http_response_body: value,
            perf: value,
            cursor_mode: value,
            sql: value,
        }
    }

    pub fn get(&self, name: &str) -> bool {
        match name {
            "pid" => self.pid,
            "loglevel" => self.loglevel,
            "session_id" => self.session_id,
            "http_request_line" => self.http_request_line,
            "http_response_body" => self.http_response_body,
            "perf" => self.perf,
            "cursor_mode" => self.cursor_mode,
            "sql" => self.sql,
            _ => false,
        }
    }

    pub fn set(&mut self, name: &str, value: bool) {
        match name {
            "pid" => self.pid = value,
            "loglevel" => self.loglevel = value,
            "session_id" => self.session_id = value,
            "http_request_line" => self.http_request_line = value,
            "http_response_body" => self.http_response_body = value,
            "perf" => self.perf = value,
            "cursor_mode" => self.cursor_mode = value,
            "sql" => self.sql = value,
            _ => {}
        }
    }
}

/// The option types of `_OdooOption.TYPES` that this port models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Int,
    Float,
    Str,
    Choice(&'static [&'static str]),
    Bool,
    Path,
    Comma,
    AddonsPath,
    UpgradePath,
    PreUpgradeScripts,
    WithoutDemo,
}

/// The optparse actions used by the option table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// `action="store"` (the optparse default).
    Store,
    StoreTrue,
    StoreFalse,
    Append,
    /// `action="append_const"`, with the appended constant.
    AppendConst(&'static str),
}

/// The `my_default` of an option (`Default_::None_` is no `my_default`, which
/// optparse turns into `None` in the parsed values).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Default_ {
    Str(&'static str),
    Int(i64),
    Float(f64),
    Bool(bool),
    List(&'static [&'static str]),
    /// `my_default=None`, or an option without `my_default`.
    None_,
    /// Set in `_load_default_options` (the appdirs data dir).
    DataDir,
    /// Set in `_load_default_options` (the rcfile path).
    ConfigFile,
    /// `my_default=temp_tests_dir`, computed when the options are built.
    TempScreenshots,
}

/// One entry of the option table: a port of one `add_option` call of
/// `_build_cli`. The `help` strings are the ones of the Python source, kept so
/// the `odoo.cli` unit can print the same `--help` output.
#[derive(Debug, Clone, Copy)]
pub struct OptionDef {
    /// The option key (`dest`): the name in `options_index` and the config-file key.
    pub dest: &'static str,
    pub short: &'static [&'static str],
    pub long: &'static [&'static str],
    pub ty: Ty,
    pub action: Action,
    pub my_default: Default_,
    /// Explicit `env_name`; `""` means "generated `ODOO_<DEST>` when the
    /// option is file_loadable, none otherwise".
    pub env_name: &'static str,
    pub cli_loadable: bool,
    pub file_loadable: bool,
    pub file_exportable: bool,
    /// `nargs='?'` const (`--without-demo` only), already formatted.
    pub optional_const: Option<&'static str>,
    /// `PosixOnlyOption`: not loadable/exportable at all on Windows.
    pub posix_only: bool,
    pub help: &'static str,
}

impl OptionDef {
    /// Whether the option consumes a value on the command line (all our
    /// options are `nargs=1` once the `nargs='?'` values are preprocessed).
    pub fn takes_value(&self) -> bool {
        matches!(self.action, Action::Store | Action::Append)
    }

    /// The flags with the `PosixOnlyOption` adjustment (`os.name != 'posix'`).
    pub fn cli_loadable(&self) -> bool {
        self.cli_loadable && !(self.posix_only && cfg!(windows))
    }

    pub fn file_loadable(&self) -> bool {
        self.file_loadable && !(self.posix_only && cfg!(windows))
    }

    pub fn file_exportable(&self) -> bool {
        self.file_exportable && !(self.posix_only && cfg!(windows))
    }

    /// The resolved `env_name`: the explicit one, or the generated
    /// `ODOO_<DEST>` for file-loadable options (`_OdooOption.__init__`).
    pub fn env_name(&self) -> Option<String> {
        if self.posix_only && cfg!(windows) {
            return None;
        }
        if !self.env_name.is_empty() {
            return Some(self.env_name.to_string());
        }
        if self.file_loadable {
            return Some(format!("ODOO_{}", self.dest.to_uppercase()));
        }
        None
    }
}

macro_rules! opt {
    (
        $dest:literal, short: [$($short:literal),*], long: [$($long:literal),*],
        ty: $ty:expr, action: $action:expr, default: $default:expr
        $(, env: $env:literal)? $(, cli: $cli:expr)? $(, file: $file:expr)? $(, export: $export:expr)?
        $(, optional_const: $const:literal)? $(, posix_only: $posix:expr)?
        $(, help: $help:literal)? $(,)?
    ) => {
        OptionDef {
            dest: $dest,
            short: &[$($short),*],
            long: &[$($long),*],
            ty: $ty,
            action: $action,
            my_default: $default,
            env_name: opt!(@env $($env)?),
            cli_loadable: opt!(@or true $($cli)?),
            file_loadable: opt!(@or true $($file)?),
            file_exportable: opt!(@or true $($export)?),
            optional_const: opt!(@opt $($const)?),
            posix_only: opt!(@or false $($posix)?),
            help: opt!(@or "" $($help)?),
        }
    };
    (@env) => { "" };
    (@env $e:literal) => { $e };
    (@or $d:tt) => { $d };
    (@or $d:tt $e:tt) => { $e };
    (@opt) => { None };
    (@opt $e:literal) => { Some($e) };
}

/// The choices of `--log-level` (backward-compatible old log level names).
const LOG_LEVEL_CHOICES: &[&str] = &[
    "info",
    "debug_rpc",
    "warn",
    "test",
    "critical",
    "runbot",
    "debug_sql",
    "error",
    "debug",
    "debug_rpc_answer",
    "notset",
];

const SSLMODE_CHOICES: &[&str] =
    &["disable", "allow", "prefer", "require", "verify-ca", "verify-full"];

const UNSAFE_POLICY_CHOICES: &[&str] = &["disable", "log", "raise", "terminate"];

/// The option table of `configmanager._build_cli`, in the order options are
/// added there (file-only options first, then the option groups).
pub static OPTIONS: &[OptionDef] = &[
    // FileOnlyOption(dest=..., ...): no CLI string, help suppressed.
    opt!("admin_passwd", short: [], long: [], ty: Ty::Str, action: Action::Store, default: Default_::Str("admin"),
         help: "the admin password used for database operations"),
    opt!("bin_path", short: [], long: [], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         file: true, export: false, help: "path to the external programs (pg_dump, pg_restore, psql, ...)"),
    opt!("csv_internal_sep", short: [], long: [], ty: Ty::Str, action: Action::Store, default: Default_::Str(","),
         help: "separator used for CSV import/export"),
    opt!("default_productivity_apps", short: [], long: [], ty: Ty::Bool, action: Action::Store, default: Default_::Bool(false),
         file: true, export: false, help: "install default productivity apps in new databases"),
    opt!("import_file_maxbytes", short: [], long: [], ty: Ty::Int, action: Action::Store, default: Default_::Int(10 * 1024 * 1024),
         file: true, export: false, help: "maximum size of imported files"),
    opt!("import_file_timeout", short: [], long: [], ty: Ty::Int, action: Action::Store, default: Default_::Int(3),
         file: true, export: false, help: "timeout for imported file downloads"),
    opt!("import_url_regex", short: [], long: [], ty: Ty::Str, action: Action::Store, default: Default_::Str("^(?:http|https)://"),
         file: true, export: false, help: "regular expression deciding whether an import URL is remote"),
    opt!("proxy_access_token", short: [], long: [], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         file: true, export: false, help: "token for the proxy mode"),
    opt!("publisher_warranty_url", short: [], long: [], ty: Ty::Str, action: Action::Store, default: Default_::Str("http://services.odoo.com/publisher-warranty/"),
         file: true, export: false, help: "publisher warranty URL"),
    opt!("reportgz", short: [], long: [], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         help: "compress gzipped reports"),
    opt!("websocket_keep_alive_timeout", short: [], long: [], ty: Ty::Int, action: Action::Store, default: Default_::Int(3600),
         help: "websocket keep-alive timeout"),
    opt!("websocket_rate_limit_burst", short: [], long: [], ty: Ty::Int, action: Action::Store, default: Default_::Int(10),
         help: "websocket rate limit burst"),
    opt!("websocket_rate_limit_delay", short: [], long: [], ty: Ty::Float, action: Action::Store, default: Default_::Float(0.2),
         help: "websocket rate limit delay"),

    // Common options
    opt!("config", short: ["-c"], long: ["--config"], ty: Ty::Path, action: Action::Store, default: Default_::ConfigFile,
         env: "ODOO_RC", file: false, help: "specify alternate config file"),
    opt!("save", short: [], long: ["--save"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         file: false, help: "save configuration to ~/.odoorc (or to ~/.openerp_serverrc if it exists)"),
    opt!("init", short: ["-i"], long: ["--init"], ty: Ty::Comma, action: Action::Store, default: Default_::List(&[]),
         file: false, help: "install one or more modules (comma-separated list, use \"all\" for all modules), requires -d"),
    opt!("update", short: ["-u"], long: ["--update"], ty: Ty::Comma, action: Action::Store, default: Default_::List(&[]),
         file: false, help: "update one or more modules (comma-separated list, use \"all\" for all modules). Requires -d."),
    opt!("reinit", short: [], long: ["--reinit"], ty: Ty::Comma, action: Action::Store, default: Default_::List(&[]),
         file: false, help: "reinitialize one or more modules (comma-separated list), requires -d"),
    opt!("with_demo", short: [], long: ["--with-demo"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         help: "install demo data in new databases"),
    opt!("with_demo", short: [], long: ["--without-demo"], ty: Ty::WithoutDemo, action: Action::Store, default: Default_::Bool(false),
         optional_const: "True", help: "don't install demo data in new databases (default)"),
    opt!("skip_auto_install", short: [], long: ["--skip-auto-install"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         help: "skip the automatic installation of modules marked as auto_install"),
    opt!("import_partial", short: ["-P"], long: ["--import-partial"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         file: false, help: "Use this for big data importation, if it crashes you will be able to continue at the current state. Provide a filename to store intermediate importation states."),
    opt!("pidfile", short: [], long: ["--pidfile"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         help: "file where the server pid will be stored"),
    opt!("addons_path", short: [], long: ["--addons-path"], ty: Ty::AddonsPath, action: Action::Store, default: Default_::List(&[]),
         help: "specify additional addons paths (separated by commas)."),
    opt!("upgrade_path", short: [], long: ["--upgrade-path"], ty: Ty::UpgradePath, action: Action::Store, default: Default_::List(&[]),
         help: "specify an additional upgrade path."),
    opt!("pre_upgrade_scripts", short: [], long: ["--pre-upgrade-scripts"], ty: Ty::PreUpgradeScripts, action: Action::Store, default: Default_::List(&[]),
         help: "Run specific upgrade scripts before loading any module when -u is provided."),
    opt!("server_wide_modules", short: [], long: ["--load"], ty: Ty::Comma, action: Action::Store, default: Default_::List(&DEFAULT_SERVER_WIDE_MODULES),
         help: "Comma-separated list of server-wide modules."),
    opt!("data_dir", short: ["-D"], long: ["--data-dir"], ty: Ty::Path, action: Action::Store, default: Default_::DataDir,
         help: "Directory where to store Odoo data"),
    opt!("unsafe_policy", short: [], long: ["--unsafe-policy"], ty: Ty::Choice(UNSAFE_POLICY_CHOICES), action: Action::Store, default: Default_::Str("log"),
         help: "Policy if an unsafe object is detected during arbitrary code execution"),

    // HTTP Service Configuration
    opt!("http_interface", short: [], long: ["--http-interface"], ty: Ty::Str, action: Action::Store, default: Default_::Str("127.0.0.1"),
         help: "Listen interface address for HTTP services."),
    opt!("http_port", short: ["-p"], long: ["--http-port"], ty: Ty::Int, action: Action::Store, default: Default_::Int(8069),
         help: "Listen port for the main HTTP service"),
    opt!("gevent_port", short: [], long: ["--gevent-port"], ty: Ty::Int, action: Action::Store, default: Default_::Int(8072),
         help: "Listen port for the gevent worker"),
    opt!("http_enable", short: [], long: ["--no-http"], ty: Ty::Bool, action: Action::StoreFalse, default: Default_::Bool(true),
         help: "Disable the HTTP and Longpolling services entirely"),
    opt!("proxy_mode", short: [], long: ["--proxy-mode"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         help: "Activate reverse proxy WSGI wrappers (headers rewriting)"),
    opt!("x_sendfile", short: [], long: ["--x-sendfile"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         help: "Activate X-Sendfile (apache) and X-Accel-Redirect (nginx) HTTP response header"),

    // Web interface Configuration
    opt!("dbfilter", short: [], long: ["--db-filter"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         help: "Regular expressions for filtering available databases for Web UI."),

    // Testing Configuration
    opt!("test_file", short: [], long: ["--test-file"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         file: false, help: "Launch a python test file."),
    opt!("test_enable", short: [], long: ["--test-enable"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::None_,
         file: false, help: "Enable unit tests. Implies --stop-after-init"),
    opt!("test_tags", short: ["-t"], long: ["--test-tags"], ty: Ty::Str, action: Action::Store, default: Default_::None_,
         file: false, help: "Comma-separated list of specs to filter which tests to execute. Enable unit tests if set. Implies --stop-after-init"),
    opt!("screencasts", short: [], long: ["--screencasts"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         help: "Screencasts will go in DIR/{db_name}/screencasts."),
    opt!("screenshots", short: [], long: ["--screenshots"], ty: Ty::Path, action: Action::Store, default: Default_::TempScreenshots,
         help: "Screenshots will go in DIR/{db_name}/screenshots. Defaults to the system temp dir / odoo_tests."),

    // Logging Configuration
    opt!("logfile", short: [], long: ["--logfile"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         help: "file where the server log will be stored"),
    opt!("syslog", short: [], long: ["--syslog"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         help: "Send the log to the syslog server (deprecated)"),
    opt!("log_handler", short: [], long: ["--log-handler"], ty: Ty::Comma, action: Action::Append, default: Default_::List(&[":INFO"]),
         help: "setup a handler at LEVEL for a given MODULE. This option can be repeated."),
    opt!("log_handler", short: [], long: ["--log-web"], ty: Ty::Comma, action: Action::AppendConst("odoo.http:DEBUG"), default: Default_::List(&[]),
         help: "shortcut for --log-handler=odoo.http:DEBUG"),
    opt!("log_handler", short: [], long: ["--log-sql"], ty: Ty::Comma, action: Action::AppendConst("odoo.sql_db:DEBUG"), default: Default_::List(&[]),
         help: "shortcut for --log-handler=odoo.sql_db:DEBUG"),
    opt!("log_db", short: [], long: ["--log-db"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         help: "Logging database"),
    opt!("log_db_level", short: [], long: ["--log-db-level"], ty: Ty::Str, action: Action::Store, default: Default_::Str("warning"),
         help: "Logging database level"),
    opt!("log_config", short: [], long: ["--log-config"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         help: "JSON logging configuration file, in dictconfig format"),
    opt!("log_level", short: [], long: ["--log-level"], ty: Ty::Choice(LOG_LEVEL_CHOICES), action: Action::Store, default: Default_::Str("info"),
         help: "specify the level of the logging."),

    // SMTP Configuration
    opt!("email_from", short: [], long: ["--email-from"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         help: "specify the SMTP email address for sending email"),
    opt!("from_filter", short: [], long: ["--from-filter"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         help: "specify for which email address the SMTP configuration can be used"),
    opt!("smtp_server", short: [], long: ["--smtp"], ty: Ty::Str, action: Action::Store, default: Default_::Str("localhost"),
         help: "specify the SMTP server for sending email"),
    opt!("smtp_port", short: [], long: ["--smtp-port"], ty: Ty::Int, action: Action::Store, default: Default_::Int(25),
         help: "specify the SMTP port"),
    opt!("smtp_ssl", short: [], long: ["--smtp-ssl"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         help: "if passed, SMTP connections will be encrypted with SSL (STARTTLS)"),
    opt!("smtp_user", short: [], long: ["--smtp-user"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         help: "specify the SMTP username for sending email"),
    opt!("smtp_password", short: [], long: ["--smtp-password"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         help: "specify the SMTP password for sending email"),
    opt!("smtp_ssl_certificate_filename", short: [], long: ["--smtp-ssl-certificate-filename"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         help: "specify the SSL certificate used for authentication"),
    opt!("smtp_ssl_private_key_filename", short: [], long: ["--smtp-ssl-private-key-filename"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         help: "specify the SSL private key used for authentication"),

    // Database related options
    opt!("db_name", short: ["-d"], long: ["--database"], ty: Ty::Comma, action: Action::Store, default: Default_::List(&[]),
         env: "PGDATABASE", help: "database(s) used when installing or updating modules."),
    opt!("db_user", short: ["-r"], long: ["--db_user"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         env: "PGUSER", help: "specify the database user name"),
    opt!("db_password", short: ["-w"], long: ["--db_password"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         env: "PGPASSWORD", help: "specify the database password"),
    opt!("pg_path", short: [], long: ["--pg_path"], ty: Ty::Path, action: Action::Store, default: Default_::Str(""),
         env: "PGPATH", help: "specify the pg executable path"),
    opt!("db_host", short: [], long: ["--db_host"], ty: Ty::Str, action: Action::Store, default: Default_::Str(""),
         env: "PGHOST", help: "specify the database host"),
    opt!("db_replica_host", short: [], long: ["--db_replica_host"], ty: Ty::Str, action: Action::Store, default: Default_::None_,
         env: "PGHOST_REPLICA", help: "specify the replica host"),
    opt!("db_port", short: [], long: ["--db_port"], ty: Ty::Int, action: Action::Store, default: Default_::None_,
         env: "PGPORT", help: "specify the database port"),
    opt!("db_replica_port", short: [], long: ["--db_replica_port"], ty: Ty::Int, action: Action::Store, default: Default_::None_,
         env: "PGPORT_REPLICA", help: "specify the replica port"),
    opt!("db_sslmode", short: [], long: ["--db_sslmode"], ty: Ty::Choice(SSLMODE_CHOICES), action: Action::Store, default: Default_::Str("prefer"),
         env: "PGSSLMODE", help: "specify the database ssl connection mode (see PostgreSQL documentation)"),
    opt!("db_app_name", short: [], long: ["--db_app_name"], ty: Ty::Str, action: Action::Store, default: Default_::Str("odoo-{pid}"),
         env: "PGAPPNAME", help: "specify the application name in the database, {pid} is substituted by the process pid"),
    opt!("db_maxconn", short: [], long: ["--db_maxconn"], ty: Ty::Int, action: Action::Store, default: Default_::Int(64),
         help: "specify the maximum number of physical connections to PostgreSQL"),
    opt!("db_maxconn_gevent", short: [], long: ["--db_maxconn_gevent"], ty: Ty::Int, action: Action::Store, default: Default_::None_,
         help: "specify the maximum number of physical connections to PostgreSQL specifically for the gevent worker"),
    opt!("db_template", short: [], long: ["--db-template"], ty: Ty::Str, action: Action::Store, default: Default_::Str("template0"),
         env: "PGDATABASE_TEMPLATE", help: "specify a custom database template to create a new database"),
    opt!("db_system", short: [], long: ["--db-system"], ty: Ty::Str, action: Action::Store, default: Default_::Str("postgres"),
         env: "PGDATABASE_SYSTEM", help: "specify the database for shared system operations like bus and maintenance"),

    // Internationalisation options
    opt!("load_language", short: [], long: ["--load-language"], ty: Ty::Str, action: Action::Store, default: Default_::None_,
         export: false, help: "specifies the languages for the translations you want to be loaded"),
    opt!("overwrite_existing_translations", short: [], long: ["--i18n-overwrite"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         export: false, help: "overwrites existing translation terms on updating a module."),

    // Security-related options
    opt!("list_db", short: [], long: ["--no-database-list"], ty: Ty::Bool, action: Action::StoreFalse, default: Default_::Bool(true),
         help: "Disable the ability to obtain or view the list of databases."),

    // Advanced options
    opt!("dev_mode", short: [], long: ["--dev"], ty: Ty::Comma, action: Action::Store, default: Default_::List(&[]),
         env: "ODOO_DEV", export: false, help: "Enable developer features (comma-separated list, use \"all\" for access,reload,qweb,xml)"),
    opt!("stop_after_init", short: [], long: ["--stop", "--stop-after-init"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         file: false, export: false, help: "stop the server after its initialization"),
    opt!("osv_memory_count_limit", short: [], long: ["--osv-memory-count-limit"], ty: Ty::Int, action: Action::Store, default: Default_::Int(0),
         help: "Force a limit on the maximum number of records kept in the virtual osv_memory tables."),
    opt!("transient_age_limit", short: [], long: ["--transient-age-limit"], ty: Ty::Float, action: Action::Store, default: Default_::Float(1.0),
         help: "Time limit (decimal value in hours) records created with a TransientModel are kept in the database."),
    opt!("max_cron_threads", short: [], long: ["--max-cron-threads"], ty: Ty::Int, action: Action::Store, default: Default_::Int(2),
         help: "Maximum number of threads processing concurrently cron jobs (default 2)."),
    opt!("limit_time_worker_cron", short: [], long: ["--limit-time-worker-cron"], ty: Ty::Int, action: Action::Store, default: Default_::Int(0),
         help: "Maximum time a cron thread/worker stays alive before it is restarted. Set to 0 to disable."),
    opt!("unaccent", short: [], long: ["--unaccent"], ty: Ty::Bool, action: Action::StoreTrue, default: Default_::Bool(false),
         help: "Try to enable the unaccent extension when creating new databases."),
    opt!("geoip_city_db", short: [], long: ["--geoip-city-db", "--geoip-db"], ty: Ty::Path, action: Action::Store, default: Default_::Str("/usr/share/GeoIP/GeoLite2-City.mmdb"),
         help: "Absolute path to the GeoIP City database file."),
    opt!("geoip_country_db", short: [], long: ["--geoip-country-db"], ty: Ty::Path, action: Action::Store, default: Default_::Str("/usr/share/GeoIP/GeoLite2-Country.mmdb"),
         help: "Absolute path to the GeoIP Country database file."),

    // Multiprocessing options
    opt!("workers", short: [], long: ["--workers"], ty: Ty::Int, action: Action::Store, default: Default_::Int(0),
         posix_only: true, help: "Specify the number of workers, 0 disable prefork mode."),
    opt!("gevent_workers", short: [], long: ["--gevent-workers"], ty: Ty::Int, action: Action::Store, default: Default_::Int(1),
         posix_only: true, help: "Specify the number of gevent workers in prefork mode. (requires SO_REUSEPORT)"),
    opt!("limit_memory_soft", short: [], long: ["--limit-memory-soft"], ty: Ty::Int, action: Action::Store, default: Default_::Int(2048 * 1024 * 1024),
         help: "Maximum allowed virtual memory per worker (in bytes) (default 2048MiB)."),
    opt!("limit_memory_soft_gevent", short: [], long: ["--limit-memory-soft-gevent"], ty: Ty::Int, action: Action::Store, default: Default_::None_,
         posix_only: true, help: "Maximum allowed virtual memory per gevent worker (in bytes)."),
    opt!("limit_memory_hard", short: [], long: ["--limit-memory-hard"], ty: Ty::Int, action: Action::Store, default: Default_::Int(2560 * 1024 * 1024),
         posix_only: true, help: "Maximum allowed virtual memory per worker (in bytes) (default 2560MiB)."),
    opt!("limit_memory_hard_gevent", short: [], long: ["--limit-memory-hard-gevent"], ty: Ty::Int, action: Action::Store, default: Default_::None_,
         posix_only: true, help: "Maximum allowed virtual memory per gevent worker (in bytes)."),
    opt!("limit_time_cpu", short: [], long: ["--limit-time-cpu"], ty: Ty::Int, action: Action::Store, default: Default_::Int(60),
         posix_only: true, help: "Maximum allowed CPU time per request (default 60)."),
    opt!("limit_time_real", short: [], long: ["--limit-time-real"], ty: Ty::Int, action: Action::Store, default: Default_::Int(120),
         help: "Maximum allowed Real time per request (default 120)."),
    opt!("limit_time_real_cron", short: [], long: ["--limit-time-real-cron"], ty: Ty::Int, action: Action::Store, default: Default_::Int(-1),
         help: "Maximum allowed Real time per cron job. Set to 0 for no limit."),
    opt!("limit_request", short: [], long: ["--limit-request"], ty: Ty::Int, action: Action::Store, default: Default_::Int(2u32.pow(16) as i64),
         posix_only: true, help: "Maximum number of request to be processed per worker (default 65536)."),
];

/// `options_index[dest]` — the option table entry for a destination. Two
/// table entries share the `with_demo` dest (`--with-demo` / `--without-demo`);
/// the first one is returned.
pub fn find(dest: &str) -> Option<&'static OptionDef> {
    OPTIONS.iter().find(|o| o.dest == dest)
}

/// The option registered for a long option string, after abbreviation
/// matching (`OdooOptionParser._match_long_opt` + `_match_abbrev`). Returns
/// the matched full option string and its table entry, or the error message
/// optparse would print.
pub fn match_long_opt<'a>(opt: &'a str) -> Result<(&'a str, &'static OptionDef), String> {
    // OdooOptionParser._match_long_opt: when every candidate is the same
    // option (e.g. --stop / --stop-after-init), return that one option.
    let candidates: Vec<&OptionDef> =
        OPTIONS.iter().filter(|o| o.long.iter().any(|l| l.starts_with(opt))).collect();
    if let Some(first) = candidates.first() {
        if candidates.iter().all(|o| std::ptr::eq(*o, *first)) {
            return Ok((first.long.iter().find(|l| l.starts_with(opt)).unwrap(), first));
        }
    }
    // optparse._match_abbrev
    if let Some(o) = OPTIONS.iter().find(|o| o.long.contains(&opt)) {
        return Ok((opt, o));
    }
    if candidates.len() == 1 {
        let o = candidates[0];
        return Ok((o.long.iter().find(|l| l.starts_with(opt)).unwrap(), o));
    }
    if candidates.is_empty() {
        return Err(format!("no such option: {opt}"));
    }
    let mut possibilities: Vec<&str> =
        OPTIONS.iter().flat_map(|o| o.long.iter().copied()).filter(|l| l.starts_with(opt)).collect();
    possibilities.sort_unstable();
    Err(format!(
        "ambiguous option: {opt} ({})?",
        possibilities.join(", ")
    ))
}

/// The option registered for a short option string (`-c`, `-p`, ...).
pub fn match_short_opt(opt: &str) -> Option<&'static OptionDef> {
    OPTIONS.iter().find(|o| o.short.contains(&opt))
}

/// Options usable with a bare value (`nargs='?'`), indexed by short/long
/// option string: `configmanager.optional_options`.
pub fn optional_options() -> impl Iterator<Item = (&'static str, &'static OptionDef)> {
    OPTIONS.iter().filter(|o| o.optional_const.is_some()).flat_map(|o| {
        o.short.iter().chain(o.long.iter()).map(move |s| (*s, o))
    })
}

// ---------------------------------------------------------------------------
// Type checkers (`_OdooOption.TYPE_CHECKER`) — `opt` is the option string as
// given on the command line, used in the error messages like optparse does.
// ---------------------------------------------------------------------------

/// `_check_bool`.
pub fn _check_bool(_option: Option<&OptionDef>, opt: &str, value: &str) -> OdooResult<bool> {
    match value.to_lowercase().as_str() {
        "1" | "yes" | "true" | "on" => Ok(true),
        "0" | "no" | "false" | "off" => Ok(false),
        _ => Err(OdooError::internal(format!(
            "option {opt}: invalid boolean value: {value:?}"
        ))),
    }
}

/// `_check_comma`.
pub fn _check_comma(_option: Option<&OptionDef>, _opt: &str, value: &str) -> Vec<String> {
    value.split(',').map(|s| s.trim().to_string()).filter(|v| !v.is_empty()).collect()
}

/// `_check_path`.
pub fn _check_path(_option: Option<&OptionDef>, _opt: &str, value: &str) -> String {
    _normalize(value)
}

/// `_check_without_demo` (inverts the boolean: the value says "without demo").
pub fn _check_without_demo(_option: Option<&OptionDef>, opt: &str, value: &str) -> bool {
    match _check_bool(None, opt, value) {
        Ok(b) => !b,
        Err(_) => {
            cfg_log(
                loglevels::WARNING,
                format!(
                    "option {opt}: since 19.0, invalid boolean value: {value:?}, assume {}",
                    value != "None"
                ),
            );
            value == "None"
        }
    }
}

fn py_bool_repr(value: &Value) -> String {
    match value.as_bool() {
        Some(b) => if b { "True".to_string() } else { "False".to_string() },
        None => value.to_string(),
    }
}

fn py_repr_list(items: &[String]) -> String {
    items.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(", ")
}

/// `parse(option_name, value)`: cast a string to the option's type, as a
/// `Value` (`Value::Null` for the string `'None'`).
pub fn parse(option_name: &str, value: &str) -> OdooResult<Value> {
    if value == "None" {
        return Ok(Value::Null);
    }
    let def = find(option_name).ok_or_else(|| OdooError::internal(format!("no such option: {option_name}")))?;
    parse_with(def, option_name, value)
}

/// The same, for an option table entry directly.
pub fn parse_with(def: &OptionDef, opt: &str, value: &str) -> OdooResult<Value> {
    match def.action {
        Action::StoreTrue | Action::StoreFalse => {
            Ok(Value::from(_check_bool(Some(def), opt, value)?))
        }
        _ => match def.ty {
            Ty::Int => Ok(Value::from(check_int(def, opt, value)?)),
            Ty::Float => Ok(Value::from(check_float(def, opt, value)?)),
            Ty::Str => Ok(Value::from(check_string(def, opt, value)?)),
            Ty::Choice(choices) => Ok(Value::from(check_choice(def, opt, value, choices)?)),
            Ty::Bool => Ok(Value::from(_check_bool(Some(def), opt, value)?)),
            Ty::Path => Ok(Value::from(_check_path(Some(def), opt, value))),
            Ty::Comma => Ok(Value::from_vec(_check_comma(Some(def), opt, value))),
            Ty::AddonsPath => Ok(Value::from_vec(check_addons_path(def, opt, value)?)),
            Ty::UpgradePath => Ok(Value::from_vec(check_upgrade_path(def, opt, value)?)),
            Ty::PreUpgradeScripts => Ok(Value::from_vec(check_scripts(def, opt, value)?)),
            Ty::WithoutDemo => Ok(Value::from(_check_without_demo(Some(def), opt, value))),
        },
    }
}

/// `TYPE_FORMATTER[option.type]`: render a parsed option value back to its
/// configuration-file form.
pub fn format_with(def: &OptionDef, value: &Value) -> String {
    match def.action {
        Action::StoreTrue | Action::StoreFalse => format_with_ty(Ty::Bool, value),
        _ => format_with_ty(def.ty, value),
    }
}

fn format_with_ty(ty: Ty, value: &Value) -> String {
    match ty {
        Ty::Comma | Ty::AddonsPath | Ty::UpgradePath | Ty::PreUpgradeScripts => value
            .as_slice()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default(),
        Ty::WithoutDemo => py_bool_repr(value),
        _ => match value {
            Value::Bool(_) => py_bool_repr(value),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => crate::value::py_float_repr(*f),
            Value::Str(s) => s.clone(),
            other => other.to_string(),
        },
    }
}

// -- individual checkers -----------------------------------------------------

/// `int(value)` (`optparse`'s builtin `int` checker).
pub fn check_int(_def: &OptionDef, opt: &str, value: &str) -> OdooResult<i64> {
    let trimmed = value.trim();
    trimmed.parse::<i64>().map_err(|_| {
        OdooError::internal(format!("option {opt}: invalid integer value: {value:?}"))
    })
}

/// `float(value)` (`optparse`'s builtin `float` checker).
pub fn check_float(_def: &OptionDef, opt: &str, value: &str) -> OdooResult<f64> {
    let trimmed = value.trim();
    trimmed.parse::<f64>().map_err(|_| {
        OdooError::internal(format!("option {opt}: invalid float value: {value:?}"))
    })
}

/// `str(value)`.
pub fn check_string(_def: &OptionDef, _opt: &str, value: &str) -> OdooResult<String> {
    Ok(value.to_string())
}

/// `optparse.check_choice`.
pub fn check_choice(
    _def: &OptionDef,
    opt: &str,
    value: &str,
    choices: &[&str],
) -> OdooResult<String> {
    if choices.contains(&value) {
        Ok(value.to_string())
    } else {
        Err(OdooError::internal(format!(
            "option {opt}: invalid choice: {value:?} (choose from {})",
            py_repr_list(&choices.iter().map(|c| c.to_string()).collect::<Vec<_>>())
        )))
    }
}

/// `_check_addons_path`: keep the paths that are Odoo addons directories,
/// expanding glob patterns.
pub fn check_addons_path(def: &OptionDef, opt: &str, value: &str) -> OdooResult<Vec<String>> {
    let mut ad_paths = Vec::new();
    for path in _check_comma(Some(def), opt, value).iter().map(|p| _normalize(p)) {
        if has_magic(&path) {
            let mut matches: Vec<String> = glob_path(&path)
                .filter(|p| p.is_dir() && _is_addons_path(p))
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            matches.sort();
            ad_paths.extend(matches);
            continue;
        }
        let p = std::path::Path::new(&path);
        if !p.is_dir() {
            cfg_log(
                loglevels::WARNING,
                format!("option {opt}, no such directory {path:?}, skipped"),
            );
            continue;
        }
        if !_is_addons_path(p) {
            cfg_log(
                loglevels::WARNING,
                format!("option {opt}, invalid addons directory {path:?}, skipped"),
            );
            continue;
        }
        ad_paths.push(path);
    }
    Ok(ad_paths)
}

/// `_check_upgrade_path`.
pub fn check_upgrade_path(def: &OptionDef, opt: &str, value: &str) -> OdooResult<Vec<String>> {
    let mut upgrade_path = Vec::new();
    for path in _check_comma(Some(def), opt, value).iter().map(|p| _normalize(p)) {
        let p = std::path::Path::new(&path);
        if !p.is_dir() {
            cfg_log(
                loglevels::WARNING,
                format!("option {opt}, no such directory {path:?}, skipped"),
            );
            continue;
        }
        if !_is_upgrades_path(p) {
            cfg_log(
                loglevels::WARNING,
                format!("option {opt}, invalid upgrade directory {path:?}, skipped"),
            );
            continue;
        }
        if !upgrade_path.contains(&path) {
            upgrade_path.push(path);
        }
    }
    Ok(upgrade_path)
}

/// `_check_scripts`.
pub fn check_scripts(def: &OptionDef, opt: &str, value: &str) -> OdooResult<Vec<String>> {
    let mut pre_upgrade_scripts = Vec::new();
    for path in _check_comma(Some(def), opt, value).iter().map(|p| _normalize(p)) {
        let p = std::path::Path::new(&path);
        if !p.is_file() {
            cfg_log(
                loglevels::WARNING,
                format!("option {opt}, no such file {path:?}, skipped"),
            );
            continue;
        }
        if !pre_upgrade_scripts.contains(&path) {
            pre_upgrade_scripts.push(path);
        }
    }
    Ok(pre_upgrade_scripts)
}

/// `_is_addons_path`: the directory contains a subdirectory with both
/// `__init__.py` and `__manifest__.py`.
pub fn _is_addons_path(path: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(path) else {
        return false;
    };
    for entry in entries.flatten() {
        let modpath = entry.path();
        let hasfile = |name: &str| modpath.join(name).is_file();
        if hasfile("__init__.py") && hasfile("__manifest__.py") {
            return true;
        }
    }
    false
}

/// `_is_upgrades_path`: contains `*/*/pre-*.py`, `post-*.py` or `end-*.py`.
pub fn _is_upgrades_path(path: &std::path::Path) -> bool {
    ["pre", "post", "end"].iter().any(|prefix| {
        glob_path(&path.join(&format!("*/*/{prefix}-*.py")).to_string_lossy()).next().is_some()
    })
}

/// `glob.has_magic`: whether the path contains glob wildcards.
pub fn has_magic(path: &str) -> bool {
    path.contains(['*', '?', '['])
}

/// `glob.glob(pattern)` (empty on pattern errors).
pub fn glob_path(pattern: &str) -> impl Iterator<Item = PathBuf> {
    match glob::glob(pattern) {
        Ok(paths) => paths.filter_map(Result::ok).collect::<Vec<_>>().into_iter(),
        Err(_) => Vec::new().into_iter(),
    }
}

// ---------------------------------------------------------------------------
// `_normalize` and the `appdirs` defaults of `_load_default_options`.
// ---------------------------------------------------------------------------

/// `os.path.expanduser`: replace a leading `~` with the home directory.
pub fn expanduser(path: &str) -> String {
    if path == "~" || path.starts_with("~/") || path.starts_with("~\\") {
        if let Some(home) = home_dir() {
            let rest = &path[1..];
            let rest = rest.trim_start_matches(['/', '\\']);
            if rest.is_empty() {
                return home.to_string_lossy().to_string();
            }
            return home.join(rest).to_string_lossy().to_string();
        }
    }
    path.to_string()
}

/// `os.path.expandvars`: replace `$NAME` and `${NAME}` with the environment
/// value (left as-is when unset, like Python).
pub fn expandvars(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'{') {
            chars.next();
            let mut name = String::new();
            for c in chars.by_ref() {
                if c == '}' {
                    break;
                }
                name.push(c);
            }
            match std::env::var(&name) {
                Ok(v) => out.push_str(&v),
                Err(_) => out.push_str(&format!("${{{name}}}")),
            }
        } else {
            let mut name = String::new();
            while let Some(&n) = chars.peek() {
                if !(n.is_ascii_alphanumeric() || n == '_') {
                    break;
                }
                name.push(n);
                chars.next();
            }
            if name.is_empty() {
                out.push('$');
            } else {
                match std::env::var(&name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => out.push_str(&format!("${name}")),
                }
            }
        }
    }
    out
}

fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(PathBuf::from)
}

/// Lexical cleanup of `.`/`..`/duplicate separators (`os.path.normpath`).
fn lexiclean(path: &std::path::Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `configmanager._normalize`:
/// `normcase(realpath(abspath(expanduser(expandvars(path.strip())))))`.
pub fn _normalize(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let expanded = expandvars(&expanduser(path));
    let p = std::path::Path::new(&expanded);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(p)
    };
    // realpath: resolve symlinks when the path (or its parent) exists.
    let resolved = match std::fs::canonicalize(&abs) {
        Ok(p) => strip_verbatim(&p),
        Err(_) => match abs.parent().map(|parent| std::fs::canonicalize(parent)) {
            Some(Ok(parent)) => strip_verbatim(&parent).join(abs.file_name().unwrap_or_default()),
            _ => lexiclean(&abs),
        },
    };
    let s = resolved.to_string_lossy().replace('/', if cfg!(windows) { "\\" } else { "/" });
    // normcase: lower-case on Windows.
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn strip_verbatim(p: &std::path::Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    p.to_path_buf()
}

fn win_folder(env_var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(env_var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(fallback))
}

/// `appdirs.user_data_dir('Odoo', 'OpenERP S.A.')`.
pub fn user_data_dir(appname: &str, appauthor: &str) -> PathBuf {
    if cfg!(windows) {
        // roaming=False -> CSIDL_LOCAL_APPDATA
        let base = win_folder("LOCALAPPDATA", r"%USERPROFILE%\AppData\Local");
        base.join(appauthor).join(appname)
    } else if cfg!(target_os = "macos") {
        PathBuf::from(expanduser("~/Library/Application Support/")).join(appname)
    } else {
        let base = std::env::var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|_| {
            PathBuf::from(expanduser("~/.local/share"))
        });
        base.join(appname)
    }
}

/// `appdirs.site_data_dir('Odoo', 'OpenERP S.A.')`.
pub fn site_data_dir(appname: &str, appauthor: &str) -> PathBuf {
    if cfg!(windows) {
        let base = win_folder("ProgramData", r"C:\ProgramData");
        base.join(appauthor).join(appname)
    } else if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support").join(appname)
    } else {
        let first = std::env::var("XDG_DATA_DIRS")
            .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
        let first = first.split(':').next().unwrap_or("/usr/local/share");
        PathBuf::from(first).join(appname)
    }
}

/// `appdirs.user_config_dir('Odoo', 'OpenERP S.A.')` (same as user_data_dir
/// on Windows and macOS).
pub fn user_config_dir(appname: &str, appauthor: &str) -> PathBuf {
    if cfg!(windows) || cfg!(target_os = "macos") {
        user_data_dir(appname, appauthor)
    } else {
        let base = std::env::var("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|_| {
            PathBuf::from(expanduser("~/.config"))
        });
        base.join(appname)
    }
}

/// `appdirs.site_config_dir('Odoo', 'OpenERP S.A.')`.
pub fn site_config_dir(appname: &str, appauthor: &str) -> PathBuf {
    if cfg!(windows) || cfg!(target_os = "macos") {
        site_data_dir(appname, appauthor)
    } else {
        let first = std::env::var("XDG_CONFIG_DIRS")
            .unwrap_or_else(|_| "/etc/xdg".to_string());
        let first = first.split(':').next().unwrap_or("/etc/xdg");
        PathBuf::from(first).join(appname)
    }
}

/// Whether the home directory exists (`os.path.isdir(os.path.expanduser('~'))`).
pub fn home_is_dir() -> bool {
    home_dir().map(|p| p.is_dir()).unwrap_or(false)
}

/// `_load_default_options`: the default `data_dir` option value.
pub fn default_data_dir_string() -> String {
    if home_is_dir() {
        user_data_dir(crate::release::PRODUCT_NAME, crate::release::AUTHOR)
    } else if cfg!(windows) || cfg!(target_os = "macos") {
        site_data_dir(crate::release::PRODUCT_NAME, crate::release::AUTHOR)
    } else {
        PathBuf::from(format!("/var/lib/{}", crate::release::PRODUCT_NAME))
    }
    .to_string_lossy()
    .to_string()
}

/// `_load_default_options`: the default rcfile path (the `config` option).
pub fn default_config_file_string() -> String {
    let default_config_dir = if home_is_dir() {
        user_config_dir(crate::release::PRODUCT_NAME, crate::release::AUTHOR)
    } else {
        site_config_dir(crate::release::PRODUCT_NAME, crate::release::AUTHOR)
    };
    let default_config_file = default_config_dir.join("odoo.conf");

    let rcfilepath;
    if default_config_file.is_file() {
        rcfilepath = default_config_file;
    } else if cfg!(windows) {
        rcfilepath = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("odoo.conf");
    } else if let Some(odoorc) = home_dir().map(|h| h.join(".odoorc")) {
        if odoorc.is_file() {
            rcfilepath = odoorc;
        } else {
            let openerp_rc = home_dir().map(|h| h.join(".openerp_serverrc")).unwrap_or_default();
            if openerp_rc.is_file() {
                cfg_warn(
                    "Since ages ago, the ~/.openerp_serverrc file has been replaced by ~/.odoorc".to_string(),
                );
                rcfilepath = openerp_rc;
            } else {
                rcfilepath = default_config_file;
            }
        }
    } else {
        rcfilepath = default_config_file;
    }
    _normalize(&rcfilepath.to_string_lossy())
}

// ---------------------------------------------------------------------------
// Buffered log/warn entries: `configmanager._log` / `._warn` accumulate
// messages until logging is configured, then `._flush_log_and_warn_entries`
// emits them.
// ---------------------------------------------------------------------------

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static LOG_ENTRIES: Mutex<Vec<(i32, String)>> = Mutex::new(Vec::new());
static WARN_ENTRIES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FLUSHED: AtomicBool = AtomicBool::new(false);

fn push_log(level: i32, message: String) {
    if FLUSHED.load(Ordering::Relaxed) {
        emit_log(level, &message);
    } else if let Ok(mut entries) = LOG_ENTRIES.lock() {
        entries.push((level, message));
    }
}

fn push_warn(message: String) {
    if FLUSHED.load(Ordering::Relaxed) {
        log::warn!("{message}");
    } else if let Ok(mut entries) = WARN_ENTRIES.lock() {
        entries.push(message);
    }
}

/// `configmanager._log(loglevel, message)`.
pub fn cfg_log(level: i32, message: String) {
    push_log(level, message);
}

/// `configmanager._warn(message)` (a `DeprecationWarning` in Python).
pub fn cfg_warn(message: String) {
    push_warn(message);
}

fn emit_log(level: i32, message: &str) {
    match level {
        loglevels::DEBUG => log::debug!("{message}"),
        loglevels::INFO => log::info!("{message}"),
        loglevels::WARNING => log::warn!("{message}"),
        loglevels::ERROR => log::error!("{message}"),
        loglevels::CRITICAL => log::error!("{message}"),
        _ => log::info!("{message}"),
    }
}

/// `configmanager._flush_log_and_warn_entries`.
pub fn _flush_log_and_warn_entries() {
    if let Ok(mut entries) = LOG_ENTRIES.lock() {
        for (level, message) in entries.iter() {
            emit_log(*level, message);
        }
        entries.clear();
    }
    if let Ok(mut entries) = WARN_ENTRIES.lock() {
        for message in entries.iter() {
            log::warn!("{message}");
        }
        entries.clear();
    }
    FLUSHED.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_well_formed() {
        for def in OPTIONS {
            assert!(!def.dest.is_empty());
            assert!(
                def.cli_loadable || !def.cli_loadable(),
                "flags must resolve"
            );
            for long in def.long {
                assert!(long.starts_with("--"), "{long}");
            }
            for short in def.short {
                assert!(short.len() == 2 && short.starts_with('-'), "{short}");
            }
        }
        // --with-demo and --without-demo share the with_demo dest.
        assert_eq!(find("with_demo").map(|d| d.long), Some(&["--with-demo"][..]));
    }

    #[test]
    fn long_opt_matching() {
        // Exact match.
        let (matched, def) = match_long_opt("--stop-after-init").unwrap();
        assert_eq!(matched, "--stop-after-init");
        assert_eq!(def.dest, "stop_after_init");
        // --st is a prefix of --stop and --stop-after-init which are the same
        // option: accepted (OdooOptionParser._match_long_opt).
        let (matched, def) = match_long_opt("--st").unwrap();
        assert_eq!(matched, "--stop");
        assert_eq!(def.dest, "stop_after_init");
        // Unambiguous abbreviation.
        let (_, def) = match_long_opt("--addons").unwrap();
        assert_eq!(def.dest, "addons_path");
        // Ambiguous prefix.
        let err = match_long_opt("--log").unwrap_err();
        assert!(err.contains("ambiguous option: --log"), "{err}");
        // Unknown.
        let err = match_long_opt("--nope").unwrap_err();
        assert_eq!(err, "no such option: --nope");
    }

    #[test]
    fn env_names() {
        assert_eq!(find("config").unwrap().env_name().as_deref(), Some("ODOO_RC"));
        assert_eq!(find("db_host").unwrap().env_name().as_deref(), Some("PGHOST"));
        assert_eq!(find("log_config").unwrap().env_name().as_deref(), Some("ODOO_LOG_CONFIG"));
        // file_loadable=False -> no generated env name.
        assert_eq!(find("init").unwrap().env_name(), None);
        // PosixOnly options have no env name on Windows.
        let workers = find("workers").unwrap();
        if cfg!(windows) {
            assert_eq!(workers.env_name(), None);
        } else {
            assert_eq!(workers.env_name().as_deref(), Some("ODOO_WORKERS"));
        }
    }

    #[test]
    fn check_bool_values() {
        assert!(_check_bool(None, "--x", "1").unwrap());
        assert!(_check_bool(None, "--x", "TRUE").unwrap());
        assert!(!_check_bool(None, "--x", "off").unwrap());
        assert!(_check_bool(None, "--x", "maybe").is_err());
    }

    #[test]
    fn comma_check() {
        let items = _check_comma(None, "--load", " a , b,,c ");
        assert_eq!(items, vec!["a", "b", "c"]);
    }

    #[test]
    fn normalize_paths() {
        assert_eq!(_normalize(""), "");
        let normalized = _normalize("./sub/dir/../file.txt");
        assert!(!normalized.contains(".."), "{normalized}");
        if cfg!(windows) {
            assert_eq!(normalized, normalized.to_lowercase());
        }
        // expandvars
        std::env::set_var("OPR_TEST_VAR", "hello");
        assert_eq!(expandvars("$OPR_TEST_VAR/x"), "hello/x");
        assert_eq!(expandvars("${OPR_TEST_VAR}y"), "helloy");
        assert_eq!(expandvars("$UNSET_OPR_VAR/x"), "$UNSET_OPR_VAR/x");
        std::env::remove_var("OPR_TEST_VAR");
    }

    #[test]
    fn parse_and_format_round_trip() {
        let v = parse("http_port", "8070").unwrap();
        assert_eq!(v, Value::Int(8070));
        assert_eq!(format_with(find("http_port").unwrap(), &v), "8070");
        assert!(parse("http_port", "abc").is_err());

        let v = parse("server_wide_modules", "base,rpc").unwrap();
        assert_eq!(v, Value::from_vec(["base", "rpc"]));
        assert_eq!(format_with(find("server_wide_modules").unwrap(), &v), "base,rpc");

        assert_eq!(parse("http_enable", "0").unwrap(), Value::Bool(false));
        assert_eq!(parse("with_demo", "1").unwrap(), Value::Bool(true));
        // 'None' is None.
        assert!(parse("db_replica_host", "None").unwrap().is_null());
        assert!(parse("no_such_option", "x").is_err());
    }
}
