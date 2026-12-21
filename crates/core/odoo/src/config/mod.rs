//! Port of `odoo/tools/config.py`: the server options (`configmanager`).
//!
//! Options come from four places, in increasing precedence: built-in defaults,
//! the configuration file (`[options]` section), environment variables
//! (`ODOO_*` / `PG*`), the command line; `_postprocess_options` then derives
//! runtime values on top. The result is global state, read through [`config`].
//!
//! The option table lives in [`options`], the optparse-compatible command
//! line parser in [`cli`].

pub mod cli;
pub mod options;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use indexmap::IndexMap;

use crate::exceptions::{OdooError, OdooResult};
use crate::loglevels;
use crate::value::{py_float_repr, Value};

use options::{
    _check_bool, _check_comma, _normalize, check_addons_path, check_choice, check_float,
    check_int, check_scripts, check_upgrade_path, Action, Default_, Ty,
    ALIASES, ALL_DEV_MODE, DEFAULT_SERVER_WIDE_MODULES, FUTURE_OPTIONS,
    OPTIONS, REQUIRED_SERVER_WIDE_MODULES,
};

// Re-exports other units reach for: the color machinery of logging.py and the
// option table types.
pub use options::{Colors, DEFAULT_COLOR_SPEC, OptionDef};

const MIB: i64 = 1024 * 1024;

/// The server options (`odoo.tools.config`).
///
/// Every option of `tools/config.py` is a typed field; the dest (option key)
/// is in the doc comment. Fields marked *legacy* are leftovers of earlier
/// Odoo versions kept for API compatibility; they are not options of Odoo 20.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    // -- file-only options (FileOnlyOption) --
    /// `admin_passwd`: the super-admin password hash (see [`Config::verify_admin_password`]).
    pub admin_passwd: String,
    /// `bin_path`: path to the external programs (pg_dump, psql, ...).
    pub bin_path: String,
    /// `csv_internal_sep`.
    pub csv_internal_sep: String,
    /// `default_productivity_apps`.
    pub default_productivity_apps: bool,
    /// `import_file_maxbytes`.
    pub import_file_maxbytes: i64,
    /// `import_file_timeout`.
    pub import_file_timeout: i64,
    /// `import_url_regex`.
    pub import_url_regex: String,
    /// `proxy_access_token`.
    pub proxy_access_token: String,
    /// `publisher_warranty_url`.
    pub publisher_warranty_url: String,
    /// `reportgz`.
    pub reportgz: bool,
    /// `websocket_keep_alive_timeout`.
    pub websocket_keep_alive_timeout: i64,
    /// `websocket_rate_limit_burst`.
    pub websocket_rate_limit_burst: i64,
    /// `websocket_rate_limit_delay`.
    pub websocket_rate_limit_delay: f64,

    // -- common options --
    /// Directories searched for modules, `os.pathsep` separated on the command line.
    pub addons_path: Vec<String>,
    /// Directory holding filestore, sessions and so on; defaults to the platform data dir.
    pub data_dir: Option<String>,
    /// Modules loaded in every database.
    pub server_wide_modules: Vec<String>,
    /// `config`: the configuration file that was loaded (or the default one).
    pub config_file: Option<String>,
    /// `save`.
    pub save: bool,
    /// Modules to install (`-i`).
    pub init: Vec<String>,
    /// Modules to update (`-u`).
    pub update: Vec<String>,
    /// Modules to reinitialize (`--reinit`).
    pub reinit: Vec<String>,
    /// `with_demo`: whether to install demo data in new databases
    /// (`--with-demo`, `--without-demo` and the config-file `without_demo`).
    pub with_demo: bool,
    /// `skip_auto_install`.
    pub skip_auto_install: bool,
    /// `import_partial`: filename for intermediate importation states.
    pub import_partial: Option<String>,
    /// `pidfile`.
    pub pidfile: Option<String>,
    /// `upgrade_path`.
    pub upgrade_path: Vec<String>,
    /// `pre_upgrade_scripts`.
    pub pre_upgrade_scripts: Vec<String>,
    /// `unsafe_policy`.
    pub unsafe_policy: String,

    // -- http --
    pub http_port: i64,
    pub gevent_port: i64,
    pub http_enable: bool,
    pub http_interface: String,
    pub proxy_mode: bool,
    pub x_sendfile: bool,

    // -- web --
    /// `dbfilter` (`--db-filter`).
    pub db_filter: Option<String>,

    // -- testing --
    /// `test_file` (a single path in Odoo 20; kept as a list for API
    /// compatibility, replaced on every `--test-file`).
    pub test_file: Vec<String>,
    pub test_enable: bool,
    pub test_tags: String,
    /// `screencasts`.
    pub screencasts: String,
    /// `screenshots`.
    pub screenshots: String,

    // -- logging --
    pub logfile: Option<String>,
    pub syslog: bool,
    /// `log_handler`: `MODULE:LEVEL` configurations (repeatable `--log-handler`,
    /// `--log-web`, `--log-sql`), deduplicated by `_postprocess_options`.
    pub log_handler: Vec<String>,
    pub log_db: Option<String>,
    pub log_db_level: String,
    pub log_config: Option<String>,
    pub log_level: String,
    /// The resolved `[colors]` options (`configmanager.colors`), set by
    /// [`Config::load_color_options`]; all false until then.
    pub colors: Colors,

    // -- smtp --
    pub smtp_server: String,
    pub smtp_port: i64,
    pub smtp_user: Option<String>,
    pub smtp_password: Option<String>,
    pub smtp_ssl: bool,
    pub smtp_ssl_certificate_filename: Option<String>,
    pub smtp_ssl_private_key_filename: Option<String>,
    /// `email_from`.
    pub email_from: Option<String>,
    /// `from_filter`.
    pub from_filter: Option<String>,

    // -- database --
    /// `None` is "no database given"; `Some(list)` for one or more `-d`.
    pub db_name: Option<Vec<String>>,
    pub db_user: Option<String>,
    pub db_password: Option<String>,
    pub pg_path: Option<String>,
    pub db_host: Option<String>,
    pub db_replica_host: Option<String>,
    pub db_port: Option<i64>,
    pub db_replica_port: Option<i64>,
    pub db_sslmode: String,
    pub db_app_name: String,
    pub db_maxconn: i64,
    pub db_maxconn_gevent: Option<i64>,
    pub db_template: String,
    /// `db_system`: the database for shared system operations.
    pub db_system: Option<String>,

    // -- i18n / security --
    /// `load_language` (`--load-language`).
    pub language: Option<String>,
    /// `overwrite_existing_translations` (`--i18n-overwrite`).
    pub i18n_overwrite: bool,
    pub list_db: bool,

    // -- advanced --
    /// `dev_mode` (`--dev`).
    pub dev_mode: Vec<String>,
    pub stop_after_init: bool,
    pub osv_memory_count_limit: i64,
    pub transient_age_limit: f64,
    pub max_cron_threads: i64,
    pub limit_time_worker_cron: i64,
    pub unaccent: bool,
    /// `geoip_city_db` (`--geoip-city-db` / `--geoip-db`).
    pub geoip_database: String,
    /// `geoip_country_db`.
    pub geoip_country_db: String,

    // -- multiprocessing (PosixOnlyOption) --
    pub workers: i64,
    pub gevent_workers: i64,
    pub limit_memory_soft: i64,
    pub limit_memory_soft_gevent: Option<i64>,
    pub limit_memory_hard: i64,
    pub limit_memory_hard_gevent: Option<i64>,
    pub limit_time_cpu: i64,
    pub limit_time_real: i64,
    pub limit_time_real_cron: i64,
    pub limit_request: i64,

    // -- legacy fields, kept for API compatibility (not Odoo 20 options) --
    /// *legacy*: Odoo 20 has no `gevent_enable` option.
    pub gevent_enable: bool,
    /// *legacy*: Odoo 20 has no `gevent_interface` option.
    pub gevent_interface: String,
    /// *legacy*: Odoo 20 has no `db_replica_sslmode` option.
    pub db_replica_sslmode: String,
    /// *legacy*: Odoo 20 has no replica user/password options (sql_db reads
    /// them; a replica connection reuses `db_user`/`db_password` when unset).
    pub db_replica_user: Option<String>,
    /// *legacy*: see `db_replica_user`.
    pub db_replica_password: Option<String>,
    /// *legacy*: Odoo 20 has no `log_request` option.
    pub log_request: bool,
    /// *legacy*: Odoo 20 has no `colors_sql` option (see `colors`).
    pub colors_sql: String,
    /// *legacy*: Odoo 20 has no `translate_modules` option.
    pub translate_modules: Vec<String>,
    /// *legacy*: Odoo 20 has no `i18n_export` option.
    pub i18n_export: Option<String>,
    /// *legacy*: Odoo 20 has no `i18n_import` option.
    pub i18n_import: Option<String>,
    /// *legacy*: the Odoo 20 option is `with_demo` (a bool); kept in sync by
    /// [`Config::set`] (`Some([])` when demo data is disabled).
    pub without_demo: Option<Vec<String>>,
    /// *legacy*: Odoo 20 has no `websocket_write_limit` option.
    pub websocket_write_limit: i64,
    /// *legacy*: Odoo 20 has no `shell_interface` option.
    pub shell_interface: String,

    /// Options set in the configuration file that this struct does not model,
    /// kept as-is without parsing (like Python's `_file_options` unknowns).
    pub custom: IndexMap<String, String>,
}

/// `crypt_context` — `CryptContext(schemes=['pbkdf2_sha512', 'plaintext'],
/// deprecated=['plaintext'], pbkdf2_sha512__rounds=600_000)`.
const PBKDF2_ROUNDS: u32 = 600_000;
const PBKDF2_PREFIX: &str = "$pbkdf2-sha512$";

impl Default for Config {
    fn default() -> Self {
        static DEFAULTS: OnceLock<Config> = OnceLock::new();
        DEFAULTS.get_or_init(compute_defaults).clone()
    }
}

/// The built-in option defaults (`_load_default_options`): every option's
/// `my_default`, plus the appdirs `data_dir` and the default rcfile path.
fn compute_defaults() -> Config {
    let screenshots_default = std::env::temp_dir().join("odoo_tests").to_string_lossy().to_string();
    Config {
        admin_passwd: "admin".to_string(),
        bin_path: String::new(),
        csv_internal_sep: ",".to_string(),
        default_productivity_apps: false,
        import_file_maxbytes: 10 * 1024 * 1024,
        import_file_timeout: 3,
        import_url_regex: r"^(?:http|https)://".to_string(),
        proxy_access_token: String::new(),
        publisher_warranty_url: "http://services.odoo.com/publisher-warranty/".to_string(),
        reportgz: false,
        websocket_keep_alive_timeout: 3600,
        websocket_rate_limit_burst: 10,
        websocket_rate_limit_delay: 0.2,

        addons_path: Vec::new(),
        data_dir: Some(options::default_data_dir_string()),
        server_wide_modules: DEFAULT_SERVER_WIDE_MODULES.iter().map(|s| s.to_string()).collect(),
        config_file: Some(options::default_config_file_string()),
        save: false,
        init: Vec::new(),
        update: Vec::new(),
        reinit: Vec::new(),
        with_demo: false,
        skip_auto_install: false,
        import_partial: None,
        pidfile: None,
        upgrade_path: Vec::new(),
        pre_upgrade_scripts: Vec::new(),
        unsafe_policy: "log".to_string(),

        http_port: 8069,
        gevent_port: 8072,
        http_enable: true,
        http_interface: "127.0.0.1".to_string(),
        proxy_mode: false,
        x_sendfile: false,

        db_filter: None,

        test_file: Vec::new(),
        test_enable: false,
        test_tags: String::new(),
        screencasts: String::new(),
        screenshots: screenshots_default,

        logfile: None,
        syslog: false,
        log_handler: vec![":INFO".to_string()],
        log_db: None,
        log_db_level: "warning".to_string(),
        log_config: None,
        log_level: "info".to_string(),
        colors: Colors::default(),

        smtp_server: "localhost".to_string(),
        smtp_port: 25,
        smtp_user: None,
        smtp_password: None,
        smtp_ssl: false,
        smtp_ssl_certificate_filename: None,
        smtp_ssl_private_key_filename: None,
        email_from: None,
        from_filter: None,

        db_name: None,
        db_user: None,
        db_password: None,
        pg_path: None,
        db_host: None,
        db_replica_host: None,
        db_port: None,
        db_replica_port: None,
        db_sslmode: "prefer".to_string(),
        db_app_name: "odoo-{pid}".to_string(),
        db_maxconn: 64,
        db_maxconn_gevent: None,
        db_template: "template0".to_string(),
        db_system: Some("postgres".to_string()),

        language: None,
        i18n_overwrite: false,
        list_db: true,

        dev_mode: Vec::new(),
        stop_after_init: false,
        osv_memory_count_limit: 0,
        transient_age_limit: 1.0,
        max_cron_threads: 2,
        limit_time_worker_cron: 0,
        unaccent: false,
        geoip_database: "/usr/share/GeoIP/GeoLite2-City.mmdb".to_string(),
        geoip_country_db: "/usr/share/GeoIP/GeoLite2-Country.mmdb".to_string(),

        workers: 0,
        gevent_workers: 1,
        limit_memory_soft: 2048 * MIB,
        limit_memory_soft_gevent: None,
        limit_memory_hard: 2560 * MIB,
        limit_memory_hard_gevent: None,
        limit_time_cpu: 60,
        limit_time_real: 120,
        limit_time_real_cron: -1,
        limit_request: 2u32.pow(16) as i64,

        // legacy fields
        gevent_enable: false,
        gevent_interface: String::new(),
        db_replica_sslmode: "prefer".to_string(),
        db_replica_user: None,
        db_replica_password: None,
        log_request: true,
        colors_sql: "auto".to_string(),
        translate_modules: vec!["all".to_string()],
        i18n_export: None,
        i18n_import: None,
        without_demo: None,
        websocket_write_limit: 67_108_864,
        shell_interface: "ipython".to_string(),

        custom: IndexMap::new(),
    }
}

/// Call `$body` once per modelled option (table dests first, then the legacy
/// fields), with `$name` (the option key), `$kind` (`"str"`, `"int"`, ...),
/// `$cur` (the option's value in `$self`) and `$dflt` (its value in `$def`)
/// bound in scope.
macro_rules! for_each_option {
    ($self:ident, $def:ident, $name:ident, $kind:ident, $cur:ident, $dflt:ident, $body:tt) => {{
        macro_rules! opt_bool { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "bool"; let $cur = Value::Bool($self.$c); let $dflt = Value::Bool($def.$c); $body }}; }
        macro_rules! opt_int { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "int"; let $cur = Value::Int($self.$c); let $dflt = Value::Int($def.$c); $body }}; }
        macro_rules! opt_optint { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "int"; let $cur = $self.$c.map(Value::Int).unwrap_or(Value::Null); let $dflt = $def.$c.map(Value::Int).unwrap_or(Value::Null); $body }}; }
        macro_rules! opt_float { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "float"; let $cur = Value::Float($self.$c); let $dflt = Value::Float($def.$c); $body }}; }
        macro_rules! opt_str { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "str"; let $cur = Value::from($self.$c.clone()); let $dflt = Value::from($def.$c.clone()); $body }}; }
        macro_rules! opt_optstr { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "str"; let $cur = $self.$c.clone().map(Value::from).unwrap_or(Value::Null); let $dflt = $def.$c.clone().map(Value::from).unwrap_or(Value::Null); $body }}; }
        macro_rules! opt_list { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "list"; let $cur = Value::from_vec($self.$c.iter().cloned()); let $dflt = Value::from_vec($def.$c.iter().cloned()); $body }}; }
        macro_rules! opt_optlist { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "list"; let $cur = $self.$c.clone().map(|l| Value::from_vec(l)).unwrap_or(Value::Null); let $dflt = $def.$c.clone().map(|l| Value::from_vec(l)).unwrap_or(Value::Null); $body }}; }
        // -- file-only options --
        opt_str!("admin_passwd", admin_passwd);
        opt_str!("bin_path", bin_path);
        opt_str!("csv_internal_sep", csv_internal_sep);
        opt_bool!("default_productivity_apps", default_productivity_apps);
        opt_int!("import_file_maxbytes", import_file_maxbytes);
        opt_int!("import_file_timeout", import_file_timeout);
        opt_str!("import_url_regex", import_url_regex);
        opt_str!("proxy_access_token", proxy_access_token);
        opt_str!("publisher_warranty_url", publisher_warranty_url);
        opt_bool!("reportgz", reportgz);
        opt_int!("websocket_keep_alive_timeout", websocket_keep_alive_timeout);
        opt_int!("websocket_rate_limit_burst", websocket_rate_limit_burst);
        opt_float!("websocket_rate_limit_delay", websocket_rate_limit_delay);
        // -- common options --
        opt_list!("addons_path", addons_path);
        opt_optstr!("data_dir", data_dir);
        opt_list!("server_wide_modules", server_wide_modules);
        opt_optstr!("config", config_file);
        opt_bool!("save", save);
        opt_list!("init", init);
        opt_list!("update", update);
        opt_list!("reinit", reinit);
        opt_bool!("with_demo", with_demo);
        opt_bool!("skip_auto_install", skip_auto_install);
        opt_optstr!("import_partial", import_partial);
        opt_optstr!("pidfile", pidfile);
        opt_list!("upgrade_path", upgrade_path);
        opt_list!("pre_upgrade_scripts", pre_upgrade_scripts);
        opt_str!("unsafe_policy", unsafe_policy);
        // -- http --
        opt_str!("http_interface", http_interface);
        opt_int!("http_port", http_port);
        opt_int!("gevent_port", gevent_port);
        opt_bool!("http_enable", http_enable);
        opt_bool!("proxy_mode", proxy_mode);
        opt_bool!("x_sendfile", x_sendfile);
        // -- web --
        opt_optstr!("dbfilter", db_filter);
        // -- testing --
        opt_list!("test_file", test_file);
        opt_bool!("test_enable", test_enable);
        opt_str!("test_tags", test_tags);
        opt_str!("screencasts", screencasts);
        opt_str!("screenshots", screenshots);
        // -- logging --
        opt_optstr!("logfile", logfile);
        opt_bool!("syslog", syslog);
        opt_list!("log_handler", log_handler);
        opt_optstr!("log_db", log_db);
        opt_str!("log_db_level", log_db_level);
        opt_optstr!("log_config", log_config);
        opt_str!("log_level", log_level);
        // -- smtp --
        opt_str!("smtp_server", smtp_server);
        opt_int!("smtp_port", smtp_port);
        opt_bool!("smtp_ssl", smtp_ssl);
        opt_optstr!("smtp_user", smtp_user);
        opt_optstr!("smtp_password", smtp_password);
        opt_optstr!("smtp_ssl_certificate_filename", smtp_ssl_certificate_filename);
        opt_optstr!("smtp_ssl_private_key_filename", smtp_ssl_private_key_filename);
        opt_optstr!("email_from", email_from);
        opt_optstr!("from_filter", from_filter);
        // -- database --
        opt_optlist!("db_name", db_name);
        opt_optstr!("db_user", db_user);
        opt_optstr!("db_password", db_password);
        opt_optstr!("pg_path", pg_path);
        opt_optstr!("db_host", db_host);
        opt_optstr!("db_replica_host", db_replica_host);
        opt_optint!("db_port", db_port);
        opt_optint!("db_replica_port", db_replica_port);
        opt_str!("db_sslmode", db_sslmode);
        opt_str!("db_app_name", db_app_name);
        opt_int!("db_maxconn", db_maxconn);
        opt_optint!("db_maxconn_gevent", db_maxconn_gevent);
        opt_str!("db_template", db_template);
        opt_optstr!("db_system", db_system);
        // -- i18n / security --
        opt_optstr!("load_language", language);
        opt_bool!("overwrite_existing_translations", i18n_overwrite);
        opt_bool!("list_db", list_db);
        // -- advanced --
        opt_list!("dev_mode", dev_mode);
        opt_bool!("stop_after_init", stop_after_init);
        opt_int!("osv_memory_count_limit", osv_memory_count_limit);
        opt_float!("transient_age_limit", transient_age_limit);
        opt_int!("max_cron_threads", max_cron_threads);
        opt_int!("limit_time_worker_cron", limit_time_worker_cron);
        opt_bool!("unaccent", unaccent);
        opt_str!("geoip_city_db", geoip_database);
        opt_str!("geoip_country_db", geoip_country_db);
        // -- multiprocessing --
        opt_int!("workers", workers);
        opt_int!("gevent_workers", gevent_workers);
        opt_int!("limit_memory_soft", limit_memory_soft);
        opt_optint!("limit_memory_soft_gevent", limit_memory_soft_gevent);
        opt_int!("limit_memory_hard", limit_memory_hard);
        opt_optint!("limit_memory_hard_gevent", limit_memory_hard_gevent);
        opt_int!("limit_time_cpu", limit_time_cpu);
        opt_int!("limit_time_real", limit_time_real);
        opt_int!("limit_time_real_cron", limit_time_real_cron);
        opt_int!("limit_request", limit_request);
        // -- legacy fields (not Odoo 20 options) --
        opt_bool!("gevent_enable", gevent_enable);
        opt_str!("gevent_interface", gevent_interface);
        opt_str!("db_replica_sslmode", db_replica_sslmode);
        opt_optstr!("db_replica_user", db_replica_user);
        opt_optstr!("db_replica_password", db_replica_password);
        opt_bool!("log_request", log_request);
        opt_str!("colors_sql", colors_sql);
        opt_list!("translate_modules", translate_modules);
        opt_optstr!("i18n_export", i18n_export);
        opt_optstr!("i18n_import", i18n_import);
        opt_optlist!("without_demo", without_demo);
        opt_int!("websocket_write_limit", websocket_write_limit);
        opt_str!("shell_interface", shell_interface);
    }};
}

/// A converted option value (`Null` is Python `None`).
#[derive(Debug, Clone)]
enum FieldVal {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<String>),
    Null,
}

fn into_bool(v: FieldVal) -> Option<bool> {
    match v {
        FieldVal::Bool(b) => Some(b),
        _ => None,
    }
}

fn into_int(v: FieldVal) -> Option<i64> {
    match v {
        FieldVal::Int(i) => Some(i),
        _ => None,
    }
}

fn into_float(v: FieldVal) -> Option<f64> {
    match v {
        FieldVal::Float(f) => Some(f),
        _ => None,
    }
}

fn into_string(v: FieldVal) -> Option<String> {
    match v {
        FieldVal::Str(s) => Some(s),
        _ => None,
    }
}

fn into_list(v: FieldVal) -> Option<Vec<String>> {
    match v {
        FieldVal::List(l) => Some(l),
        _ => None,
    }
}

/// Compatibility aliases accepted by [`Config::set`] for keys that were
/// options (or option names) of earlier Odoo versions. The Python-20
/// `configmanager.aliases` (`import_image_*`) are *not* resolved here: like
/// Python, they are kept as-is in `custom` and handled by
/// `_warn_deprecated_options`.
fn legacy_alias(key: &str) -> &str {
    match key {
        "db_filter" => "dbfilter",
        "language" => "load_language",
        "i18n_overwrite" => "overwrite_existing_translations",
        "geoip_database" | "geoip_db" => "geoip_city_db",
        "server_wide_module" => "server_wide_modules",
        "xmlrpc_port" | "port" => "http_port",
        "longpolling_port" => "gevent_port",
        "xmlrpc" => "http_enable",
        "xmlrpc_interface" => "http_interface",
        "database" | "db_names" => "db_name",
        other => other,
    }
}

impl Config {
    /// Set one option from its textual form (`config[key] = value` with a
    /// string value): the value is cast by the option's type. Returns `false`
    /// when the key is not modelled (the value is then kept in `custom`).
    pub fn set(&mut self, key: &str, raw: &str) -> OdooResult<bool> {
        let normalized = key.trim().replace(['-', '.'], "_").to_ascii_lowercase();
        let key = legacy_alias(&normalized).to_string();

        // Legacy fields kept for compatibility (options of earlier Odoo
        // versions, removed in Odoo 20).
        match key.as_str() {
            "gevent_enable" => {
                self.gevent_enable = _check_bool(None, &key, raw)?;
                return Ok(true);
            }
            "gevent_interface" => {
                self.gevent_interface = raw.to_string();
                return Ok(true);
            }
            "db_replica_sslmode" => {
                self.db_replica_sslmode = raw.to_string();
                return Ok(true);
            }
            "db_replica_user" => {
                self.db_replica_user = if raw.is_empty() { None } else { Some(raw.to_string()) };
                return Ok(true);
            }
            "db_replica_password" => {
                self.db_replica_password = if raw.is_empty() { None } else { Some(raw.to_string()) };
                return Ok(true);
            }
            "log_request" => {
                self.log_request = _check_bool(None, &key, raw)?;
                return Ok(true);
            }
            "colors_sql" => {
                self.colors_sql = raw.to_string();
                return Ok(true);
            }
            "translate_modules" => {
                self.translate_modules = _check_comma(None, &key, raw);
                return Ok(true);
            }
            "i18n_export" => {
                self.i18n_export = if raw.is_empty() { None } else { Some(raw.to_string()) };
                return Ok(true);
            }
            "i18n_import" => {
                self.i18n_import = if raw.is_empty() { None } else { Some(raw.to_string()) };
                return Ok(true);
            }
            "websocket_write_limit" => {
                self.websocket_write_limit = check_int(&dummy_def(), &key, raw)?;
                return Ok(true);
            }
            "shell_interface" => {
                self.shell_interface = raw.to_string();
                return Ok(true);
            }
            "without_demo" => {
                // Odoo 17 and earlier accepted a module list; the value of the
                // bool option is inverted ("without demo"). The faithful
                // Odoo 20 mapping happens in `_load_file_options`, which
                // pre-maps the key to `with_demo`.
                let without = raw.is_empty() || _check_bool(None, &key, raw)?;
                self.without_demo = Some(if without { Vec::new() } else { _check_comma(None, &key, raw) });
                return Ok(true);
            }
            _ => {}
        }

        let Some(def) = options::find(&key) else {
            self.custom.insert(key, raw.to_string());
            return Ok(false);
        };

        // `parse()`: the string 'None' becomes None before the type check.
        let value = if raw == "None" {
            FieldVal::Null
        } else {
            match def.ty {
                Ty::Int => FieldVal::Int(check_int(def, &key, raw)?),
                Ty::Float => FieldVal::Float(check_float(def, &key, raw)?),
                Ty::Str => FieldVal::Str(raw.to_string()),
                Ty::Choice(choices) => FieldVal::Str(check_choice(def, &key, raw, choices)?),
                Ty::Bool => FieldVal::Bool(_check_bool(Some(def), &key, raw)?),
                Ty::Path => FieldVal::Str(_normalize(raw)),
                Ty::Comma => FieldVal::List(_check_comma(Some(def), &key, raw)),
                Ty::AddonsPath => FieldVal::List(check_addons_path(def, &key, raw)?),
                Ty::UpgradePath => FieldVal::List(check_upgrade_path(def, &key, raw)?),
                Ty::PreUpgradeScripts => FieldVal::List(check_scripts(def, &key, raw)?),
                Ty::WithoutDemo => FieldVal::Bool(options::_check_without_demo(Some(def), &key, raw)),
            }
        };
        self.store_field(&key, value);
        Ok(true)
    }

    /// Store a converted option value into its typed field
    /// (`setattr(values, dest, value)`). `FieldVal::Null` (Python `None`) is
    /// only representable for the optional fields; other fields keep their
    /// current value.
    fn store_field(&mut self, dest: &str, value: FieldVal) {
        match dest {
            "admin_passwd" => if let Some(v) = into_string(value) { self.admin_passwd = v; },
            "bin_path" => if let Some(v) = into_string(value) { self.bin_path = v; },
            "csv_internal_sep" => if let Some(v) = into_string(value) { self.csv_internal_sep = v; },
            "default_productivity_apps" => if let Some(v) = into_bool(value) { self.default_productivity_apps = v; },
            "import_file_maxbytes" => if let Some(v) = into_int(value) { self.import_file_maxbytes = v; },
            "import_file_timeout" => if let Some(v) = into_int(value) { self.import_file_timeout = v; },
            "import_url_regex" => if let Some(v) = into_string(value) { self.import_url_regex = v; },
            "proxy_access_token" => if let Some(v) = into_string(value) { self.proxy_access_token = v; },
            "publisher_warranty_url" => if let Some(v) = into_string(value) { self.publisher_warranty_url = v; },
            "reportgz" => if let Some(v) = into_bool(value) { self.reportgz = v; },
            "websocket_keep_alive_timeout" => if let Some(v) = into_int(value) { self.websocket_keep_alive_timeout = v; },
            "websocket_rate_limit_burst" => if let Some(v) = into_int(value) { self.websocket_rate_limit_burst = v; },
            "websocket_rate_limit_delay" => if let Some(v) = into_float(value) { self.websocket_rate_limit_delay = v; },
            "addons_path" => if let Some(v) = into_list(value) { self.addons_path = v; },
            "data_dir" => self.data_dir = into_string(value).filter(|s| !s.is_empty()),
            "server_wide_modules" => if let Some(v) = into_list(value) { self.server_wide_modules = v; },
            "config" => self.config_file = into_string(value).filter(|s| !s.is_empty()),
            "save" => if let Some(v) = into_bool(value) { self.save = v; },
            "init" => if let Some(v) = into_list(value) { self.init = v; },
            "update" => if let Some(v) = into_list(value) { self.update = v; },
            "reinit" => if let Some(v) = into_list(value) { self.reinit = v; },
            "with_demo" => {
                if let Some(v) = into_bool(value.clone()) {
                    self.with_demo = v;
                    // keep the legacy field in sync: Some([]) is "without demo"
                    self.without_demo = if v { None } else { Some(Vec::new()) };
                }
            }
            "skip_auto_install" => if let Some(v) = into_bool(value) { self.skip_auto_install = v; },
            "import_partial" => self.import_partial = into_string(value).filter(|s| !s.is_empty()),
            "pidfile" => self.pidfile = into_string(value).filter(|s| !s.is_empty()),
            "upgrade_path" => if let Some(v) = into_list(value) { self.upgrade_path = v; },
            "pre_upgrade_scripts" => if let Some(v) = into_list(value) { self.pre_upgrade_scripts = v; },
            "unsafe_policy" => if let Some(v) = into_string(value) { self.unsafe_policy = v; },
            "http_interface" => if let Some(v) = into_string(value) { self.http_interface = v; },
            "http_port" => if let Some(v) = into_int(value) { self.http_port = v; },
            "gevent_port" => if let Some(v) = into_int(value) { self.gevent_port = v; },
            "http_enable" => if let Some(v) = into_bool(value) { self.http_enable = v; },
            "proxy_mode" => if let Some(v) = into_bool(value) { self.proxy_mode = v; },
            "x_sendfile" => if let Some(v) = into_bool(value) { self.x_sendfile = v; },
            "dbfilter" => self.db_filter = into_string(value).filter(|s| !s.is_empty()),
            "test_file" => match value {
                FieldVal::Str(s) if !s.is_empty() => self.test_file = vec![s],
                FieldVal::Str(_) | FieldVal::Null => self.test_file = Vec::new(),
                FieldVal::List(l) => self.test_file = l,
                _ => {}
            },
            "test_enable" => if let Some(v) = into_bool(value) { self.test_enable = v; },
            "test_tags" => if let Some(v) = into_string(value) { self.test_tags = v; },
            "screencasts" => if let Some(v) = into_string(value) { self.screencasts = v; },
            "screenshots" => if let Some(v) = into_string(value) { self.screenshots = v; },
            "logfile" => self.logfile = into_string(value).filter(|s| !s.is_empty()),
            "syslog" => if let Some(v) = into_bool(value) { self.syslog = v; },
            "log_handler" => if let Some(v) = into_list(value) { self.log_handler = v; },
            "log_db" => self.log_db = into_string(value).filter(|s| !s.is_empty()),
            "log_db_level" => if let Some(v) = into_string(value) { self.log_db_level = v; },
            "log_config" => self.log_config = into_string(value).filter(|s| !s.is_empty()),
            "log_level" => if let Some(v) = into_string(value) { self.log_level = v; },
            "smtp_server" => if let Some(v) = into_string(value) { self.smtp_server = v; },
            "smtp_port" => if let Some(v) = into_int(value) { self.smtp_port = v; },
            "smtp_ssl" => if let Some(v) = into_bool(value) { self.smtp_ssl = v; },
            "smtp_user" => self.smtp_user = into_string(value).filter(|s| !s.is_empty()),
            "smtp_password" => self.smtp_password = into_string(value).filter(|s| !s.is_empty()),
            "smtp_ssl_certificate_filename" => self.smtp_ssl_certificate_filename = into_string(value).filter(|s| !s.is_empty()),
            "smtp_ssl_private_key_filename" => self.smtp_ssl_private_key_filename = into_string(value).filter(|s| !s.is_empty()),
            "email_from" => self.email_from = into_string(value).filter(|s| !s.is_empty()),
            "from_filter" => self.from_filter = into_string(value).filter(|s| !s.is_empty()),
            "db_name" => self.db_name = into_list(value),
            "db_user" => self.db_user = into_string(value).filter(|s| !s.is_empty()),
            "db_password" => self.db_password = into_string(value).filter(|s| !s.is_empty()),
            "pg_path" => self.pg_path = into_string(value).filter(|s| !s.is_empty()),
            "db_host" => self.db_host = into_string(value).filter(|s| !s.is_empty()),
            "db_replica_host" => self.db_replica_host = into_string(value),
            "db_port" => self.db_port = into_int(value),
            "db_replica_port" => self.db_replica_port = into_int(value),
            "db_sslmode" => if let Some(v) = into_string(value) { self.db_sslmode = v; },
            "db_app_name" => if let Some(v) = into_string(value) { self.db_app_name = v; },
            "db_maxconn" => if let Some(v) = into_int(value) { self.db_maxconn = v; },
            "db_maxconn_gevent" => self.db_maxconn_gevent = into_int(value),
            "db_template" => if let Some(v) = into_string(value) { self.db_template = v; },
            "db_system" => self.db_system = into_string(value).filter(|s| !s.is_empty()),
            "load_language" => self.language = into_string(value).filter(|s| !s.is_empty()),
            "overwrite_existing_translations" => if let Some(v) = into_bool(value) { self.i18n_overwrite = v; },
            "list_db" => if let Some(v) = into_bool(value) { self.list_db = v; },
            "dev_mode" => if let Some(v) = into_list(value) { self.dev_mode = v; },
            "stop_after_init" => if let Some(v) = into_bool(value) { self.stop_after_init = v; },
            "osv_memory_count_limit" => if let Some(v) = into_int(value) { self.osv_memory_count_limit = v; },
            "transient_age_limit" => if let Some(v) = into_float(value) { self.transient_age_limit = v; },
            "max_cron_threads" => if let Some(v) = into_int(value) { self.max_cron_threads = v; },
            "limit_time_worker_cron" => if let Some(v) = into_int(value) { self.limit_time_worker_cron = v; },
            "unaccent" => if let Some(v) = into_bool(value) { self.unaccent = v; },
            "geoip_city_db" => if let Some(v) = into_string(value) { self.geoip_database = v; },
            "geoip_country_db" => if let Some(v) = into_string(value) { self.geoip_country_db = v; },
            "workers" => if let Some(v) = into_int(value) { self.workers = v; },
            "gevent_workers" => if let Some(v) = into_int(value) { self.gevent_workers = v; },
            "limit_memory_soft" => if let Some(v) = into_int(value) { self.limit_memory_soft = v; },
            "limit_memory_soft_gevent" => self.limit_memory_soft_gevent = into_int(value),
            "limit_memory_hard" => if let Some(v) = into_int(value) { self.limit_memory_hard = v; },
            "limit_memory_hard_gevent" => self.limit_memory_hard_gevent = into_int(value),
            "limit_time_cpu" => if let Some(v) = into_int(value) { self.limit_time_cpu = v; },
            "limit_time_real" => if let Some(v) = into_int(value) { self.limit_time_real = v; },
            "limit_time_real_cron" => if let Some(v) = into_int(value) { self.limit_time_real_cron = v; },
            "limit_request" => if let Some(v) = into_int(value) { self.limit_request = v; },
            _ => {}
        }
    }

    /// Apply the values parsed from the command line (`_load_cli_options`).
    /// Only options given on the command line are in `values`.
    fn apply_cli(&mut self, values: &IndexMap<&'static str, cli::CliVal>, cli_log_handler: &mut Vec<String>) {
        for (dest, val) in values {
            let field_val = match val {
                cli::CliVal::Bool(b) => FieldVal::Bool(*b),
                cli::CliVal::Int(i) => FieldVal::Int(*i),
                cli::CliVal::Float(f) => FieldVal::Float(*f),
                cli::CliVal::Str(s) => FieldVal::Str(s.clone()),
                cli::CliVal::List(l) => FieldVal::List(l.clone()),
            };
            self.store_field(dest, field_val);
            if *dest == "log_handler" {
                *cli_log_handler = self.log_handler.clone();
            }
        }
    }

    /// `config[key]` for any option, as a `Value` (`Value::Null` when unset).
    pub fn get(&self, key: &str) -> Value {
        let normalized = key.trim().replace(['-', '.'], "_").to_ascii_lowercase();
        let key = legacy_alias(&normalized).to_string();
        let def = Config::default();
        let mut found = Value::Null;
        for_each_option!(self, def, name, _kind, cur, _dflt, {
            if name == key {
                found = cur;
            }
        });
        match found {
            Value::Null => self.custom.get(&key).map(|s| Value::from(s.clone())).unwrap_or(Value::Null),
            other => other,
        }
    }

    /// Whether an option has a modelled key.
    pub fn has(&self, key: &str) -> bool {
        let normalized = key.trim().replace(['-', '.'], "_").to_ascii_lowercase();
        let key = legacy_alias(&normalized).to_string();
        let def = Config::default();
        let mut found = false;
        for_each_option!(self, def, name, _kind, _cur, _dflt, {
            if name == key {
                found = true;
            }
        });
        found
    }

    /// `config.parse(option_name, value)`: cast a string to the option's type,
    /// as a `Value` (`Value::Null` for `'None'`).
    pub fn parse(&self, option_name: &str, value: &str) -> OdooResult<Value> {
        options::parse(option_name, value)
    }

    /// `config.format(option_name, value)`: render a parsed value back to its
    /// configuration-file form.
    pub fn format(&self, option_name: &str, value: &Value) -> OdooResult<String> {
        let def = options::find(option_name)
            .ok_or_else(|| OdooError::internal(format!("no such option: {option_name}")))?;
        Ok(options::format_with(def, value))
    }

    /// Read the `[options]` section of a configuration file
    /// (`_load_file_options`).
    pub fn load_file(&mut self, path: &Path) -> OdooResult<()> {
        let mut file_log_handler = Vec::new();
        self.load_file_options(&path.to_string_lossy(), &mut file_log_handler)?;
        self.config_file = Some(path.to_string_lossy().to_string());
        Ok(())
    }

    /// `_load_file_options(rcfile)`: read and parse the `[options]` section.
    /// `file_log_handler` receives the file's `log_handler` list (empty when
    /// the file does not set one) for `_postprocess_options`.
    fn load_file_options(&mut self, rcfile: &str, file_log_handler: &mut Vec<String>) -> OdooResult<()> {
        // RawConfigParser.read silently ignores files that cannot be opened.
        let ini = match ini::Ini::load_from_file(rcfile) {
            Ok(ini) => ini,
            Err(_) => return Ok(()),
        };
        let Some(section) = ini.section(Some("options")) else {
            return Ok(());
        };
        let config_shown = self.get("config").to_string();
        for (name, value) in section.iter() {
            // configparser lower-cases option names (optionxform).
            let mut name = name.trim().to_ascii_lowercase();
            let mut value = value.trim().to_string();
            if name == "without_demo" {
                name = "with_demo".to_string();
                value = if options::_check_without_demo(None, "without_demo", &value) {
                    "True".to_string()
                } else {
                    "False".to_string()
                };
            }
            let Some(def) = options::find(&name) else {
                if !ALIASES.iter().any(|(old, _)| *old == name)
                    && !FUTURE_OPTIONS.contains(&name.as_str())
                {
                    options::cfg_log(
                        loglevels::WARNING,
                        format!(
                            "unknown option {name:?} in the config file at {config_shown}, option stored as-is, without parsing"
                        ),
                    );
                }
                self.custom.insert(name, value);
                continue;
            };
            if !def.file_loadable() {
                continue;
            }
            let is_bool_action = matches!(def.action, Action::StoreTrue | Action::StoreFalse);
            if (value == "False" || value == "false") && !is_bool_action && def.optional_const.is_none() {
                // "False" used to be the my_default of many non-bool options
                options::cfg_log(
                    loglevels::WARNING,
                    format!(
                        "option {name} reads {value:?} in the config file at {config_shown} but isn't a boolean option, skip"
                    ),
                );
                continue;
            }
            self.set(&name, &value)?;
            if name == "log_handler" {
                *file_log_handler = self.log_handler.clone();
            }
        }
        Ok(())
    }

    /// `_load_env_options()`: read the `ODOO_*` / `PG*` environment variables.
    pub fn load_env_options_with(
        &mut self,
        getenv: &dyn Fn(&str) -> Option<String>,
    ) -> OdooResult<()> {
        let mut env_log_handler = Vec::new();
        self.load_env_options_track(getenv, &mut env_log_handler)
    }

    /// The same, tracking the env's `log_handler` for `_postprocess_options`.
    fn load_env_options_track(
        &mut self,
        getenv: &dyn Fn(&str) -> Option<String>,
        env_log_handler: &mut Vec<String>,
    ) -> OdooResult<()> {
        let mut seen: Vec<&'static str> = Vec::new();
        for def in OPTIONS {
            // Two table entries share the with_demo dest: the env applies once.
            if seen.contains(&def.dest) {
                continue;
            }
            seen.push(def.dest);
            let Some(env_name) = def.env_name() else { continue };
            if let Some(value) = getenv(&env_name) {
                // self._env_options[dest] = self.parse(dest, environ[env_name])
                self.set(def.dest, &value)?;
                if def.dest == "log_handler" {
                    *env_log_handler = self.log_handler.clone();
                }
            }
        }
        if getenv("OPENERP_SERVER").is_some() {
            options::cfg_warn(
                "Since ages ago, the OPENERP_SERVER environment variable has been replaced by ODOO_RC".to_string(),
            );
        }
        Ok(())
    }

    /// `configmanager._parse_config`: preprocess the args, apply the config
    /// file, the environment and the command line, then post-process.
    ///
    /// A parse always starts from the built-in defaults
    /// (`configmanager.__init__` re-creates all the option sources);
    /// `odoo.cli.command.main` parses the configuration twice and only
    /// `--addons-path` is carried over between the two parses.
    pub fn parse_args(&mut self, args: &[String]) -> OdooResult<()> {
        self.parse_args_with_env(args, &|name| std::env::var(name).ok())
    }

    /// [`Config::parse_args`] with an injectable environment (the
    /// `os.environ` of the Python source).
    pub fn parse_args_with_env(
        &mut self,
        args: &[String],
        getenv: &dyn Fn(&str) -> Option<String>,
    ) -> OdooResult<()> {
        // preprocess the args to add support for nargs='?'
        let args = cli::preprocess_optional_args(args);
        // parser.parse_args(args) — errors where Python calls parser.error
        let cli_vals = cli::parse_cli(&args)?;

        // "the config file ... selected with -c/--config doesn't exist or is
        // not readable, use --save if you want to generate it"
        let cli_config = match cli_vals.get("config") {
            Some(cli::CliVal::Str(s)) => Some(s.clone()),
            _ => None,
        };
        if !cli_vals.contains_key("save") {
            if let Some(config) = &cli_config {
                let readable = std::fs::File::open(config).is_ok();
                if !readable {
                    return Err(OdooError::internal(format!(
                        "the config file {config:?} selected with -c/--config doesn't exist or is not readable, use --save if you want to generate it"
                    )));
                }
            }
        }

        // The config file that will be loaded: command line, then ODOO_RC,
        // then the default rcfile.
        let config_path = cli_config
            .or_else(|| getenv("ODOO_RC").map(|v| _normalize(&v)))
            .unwrap_or_else(|| Config::default().config_file.unwrap_or_default());

        // odoo.cli.command.main parses the config twice: only --addons-path
        // is persisted between the two parses.
        let persisted_addons_path = std::mem::take(&mut self.addons_path);
        *self = Config::default();
        self.addons_path = persisted_addons_path;

        // Apply the sources in increasing precedence: the config file, then
        // the environment (self._load_env_options), then the command line
        // (self._load_cli_options) — the chain lookup of the Python source
        // resolves to the same result.
        let mut file_log_handler = Vec::new();
        self.load_file_options(&config_path, &mut file_log_handler)?;

        let mut env_log_handler = Vec::new();
        self.load_env_options_track(getenv, &mut env_log_handler)?;

        let mut cli_log_handler = Vec::new();
        self.apply_cli(&cli_vals, &mut cli_log_handler);

        // self._postprocess_options()
        self.postprocess_options((file_log_handler, env_log_handler, cli_log_handler))?;

        if self.save {
            // self.save() — after the post-processing, like Python.
            self.save(None)?;
        }
        Ok(())
    }

    /// `_postprocess_options`: checks and runtime-derived values.
    fn postprocess_options(
        &mut self,
        log_handler_sources: (Vec<String>, Vec<String>, Vec<String>),
    ) -> OdooResult<()> {
        let (file_log_handler, env_log_handler, cli_log_handler) = log_handler_sources;

        // check for mutualy exclusive / dependant options
        if self.syslog && self.logfile.is_some() {
            return Err(OdooError::internal("the syslog and logfile options are exclusive"));
        }
        if self.i18n_overwrite && self.update.is_empty() {
            return Err(OdooError::internal(
                "the i18n-overwrite option cannot be used without the update option",
            ));
        }
        let db_name_count = self.db_name.as_ref().map(|d| d.len()).unwrap_or(0);
        if db_name_count > 1 && (!self.init.is_empty() || !self.update.is_empty()) {
            return Err(OdooError::internal(
                "Cannot use -i/--init or -u/--update with multiple databases in the -d/--database/db_name",
            ));
        }

        // ensure default server wide modules are present
        if self.server_wide_modules.is_empty() {
            self.server_wide_modules =
                DEFAULT_SERVER_WIDE_MODULES.iter().map(|s| s.to_string()).collect();
        }
        for module in REQUIRED_SERVER_WIDE_MODULES {
            if !self.server_wide_modules.iter().any(|m| m == module) {
                options::cfg_log(
                    loglevels::INFO,
                    format!("adding missing {module:?} to --load/server_wide_modules"),
                );
                let current = self.server_wide_modules.clone();
                let mut updated = vec![module.to_string()];
                updated.extend(current);
                self.server_wide_modules = updated;
            }
        }

        // ensure default http_interface is set
        if self.http_interface.is_empty() {
            self.http_interface = "127.0.0.1".to_string();
        }

        // check here some envvar options that are exposed as property
        self.max_http_threads()?;
        let _ = self.http_socket_activation();

        // accumulate all log_handlers
        let mut entries = vec![":INFO".to_string()];
        entries.extend(file_log_handler);
        entries.extend(env_log_handler);
        entries.extend(cli_log_handler);
        self.log_handler = _deduplicate_loggers(entries);

        // self._runtime_options['init'] / ['update'] are dict.fromkeys(...):
        // an ordered set of module names.
        self.init = dict_fromkeys(std::mem::take(&mut self.init));
        self.update = if self.update.iter().any(|m| m == "all") {
            vec!["base".to_string()]
        } else {
            dict_fromkeys(std::mem::take(&mut self.update))
        };

        // TODO saas-22.1: remove support for the empty db_replica_host
        if self.db_replica_host.as_deref() == Some("") {
            self.db_replica_host = None;
            if !self.dev_mode.iter().any(|m| m == "replica") {
                // Conditional warning so it is possible to have a single
                // config file (with db_replica_host= dev_mode=replica) that
                // works in both 18.0 and 19.0.
                options::cfg_warn(
                    "Since 19.0, an empty --db_replica_host/db_replica_host was the 18.0 \
                     way to open a replica connection on the same server as \
                     --db_host/db_host, for development/testing purpose, the feature \
                     now exists as --dev/dev_mode=replica"
                        .to_string(),
                );
                self.dev_mode.push("replica".to_string());
            }
        }

        if self.dev_mode.iter().any(|m| m == "all") {
            self.dev_mode.extend(ALL_DEV_MODE.iter().map(|s| s.to_string()));
        }

        if let Some(test_file) = self.test_file.first().filter(|f| !f.is_empty()) {
            let path = Path::new(test_file);
            if !path.is_file() {
                options::cfg_log(
                    loglevels::WARNING,
                    format!("test file {test_file:?} cannot be found"),
                );
            } else if !test_file.ends_with(".py") {
                options::cfg_log(
                    loglevels::WARNING,
                    format!("test file {test_file:?} is not a python file"),
                );
            } else {
                options::cfg_log(loglevels::INFO, "Transforming --test-file into --test-tags".to_string());
                // (self['test_tags'] or '').split(',') keeps the empty entry.
                let mut tags: Vec<String> =
                    self.test_tags.split(',').map(|s| s.to_string()).collect();
                tags.push(abspath(test_file));
                self.test_tags = tags.join(",");
                self.test_enable = true;
            }
        }
        if self.test_enable && self.test_tags.is_empty() {
            self.test_tags = "+standard".to_string();
        }
        self.test_enable = !self.test_tags.is_empty();
        if self.test_enable {
            self.stop_after_init = true;
            if self.db_name.as_ref().map(|d| d.is_empty()).unwrap_or(true) {
                options::cfg_log(
                    loglevels::WARNING,
                    "Empty -d/--database/db_name, tests won't run".to_string(),
                );
            }
        }
        Ok(())
    }

    /// `_warn_deprecated_options`: the `import_image_*` aliases.
    pub fn warn_deprecated_options(&mut self) -> OdooResult<()> {
        for (old_option_name, new_option_name) in ALIASES {
            for (source_name, deprecated_value) in self.get_sources(old_option_name) {
                let Some(deprecated_value) = deprecated_value else {
                    continue; // EMPTY
                };
                let default_value = Config::default().get(new_option_name);
                let current_value = self.get(new_option_name);
                let deprecated = Value::from(deprecated_value.clone());

                if deprecated.py_eq(&current_value) || deprecated.py_eq(&default_value) {
                    // Surely this is from a --save that was run in a prior
                    // version: it holds the same value as the correct option.
                    options::cfg_log(
                        loglevels::INFO,
                        format!(
                            "The {old_option_name:?} option found in the {source_name} is a deprecated alias to \
                             {new_option_name:?}. The configuration value is the same as the default value, it can \
                             safely be removed."
                        ),
                    );
                } else if current_value == default_value {
                    // assume the new option was not set
                    self.set(new_option_name, &deprecated_value)?;
                    options::cfg_warn(format!(
                        "The {old_option_name:?} option found in the {source_name} is a deprecated alias to \
                         {new_option_name:?}, please use the latter."
                    ));
                } else {
                    return Err(OdooError::internal(format!(
                        "The two options {old_option_name:?} (found in the {source_name} but deprecated) and \
                         {new_option_name:?} are set to different values. Please remove the first one and make \
                         sure the second is correct."
                    )));
                }
            }
        }
        Ok(())
    }

    /// `_get_sources(name)`: extract the option from the many sources.
    /// Values are the raw strings as stored (`None` is Python's `EMPTY`).
    pub fn get_sources(&self, name: &str) -> Vec<(&'static str, Option<String>)> {
        let hardcoded = Config::default().get(name);
        vec![
            ("runtime", None),
            ("command line", None),
            ("environment variable", None),
            ("configuration file", self.custom.get(name).cloned()),
            (
                "hardcoded default",
                if hardcoded.is_null() { None } else { Some(python_str(&hardcoded)) },
            ),
        ]
    }

    /// `load_color_options()`: resolve the `[colors]` options from the
    /// environment, then the config file's `[colors]` section.
    pub fn load_color_options_with(
        &mut self,
        getenv: &dyn Fn(&str) -> Option<String>,
    ) -> OdooResult<()> {
        if getenv("NO_COLOR").is_some() {
            self.colors = Colors::all(false);
            return Ok(());
        }
        if getenv("FORCE_COLOR").is_some() {
            self.colors = Colors::all(true);
            return Ok(());
        }

        // 'auto': whether the root handler stream is a terminal.
        let is_tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
        let color2bool = |value: &str| -> Option<bool> {
            match value {
                "always" => Some(true),
                "never" => Some(false),
                "auto" => Some(is_tty),
                _ => None,
            }
        };

        if let Some(color) = getenv("ODOO_PY_COLORS").filter(|c| !c.is_empty()) {
            let value = match color2bool(&color) {
                Some(v) => v,
                None => match _check_bool(None, "ODOO_PY_COLORS", &color) {
                    Ok(v) => v, // backward compat
                    Err(_) => {
                        return Err(OdooError::internal(format!(
                            "environ['ODOO_PY_COLORS'] is not always/never/auto: {color:?}"
                        )));
                    }
                },
            };
            self.colors = Colors::all(value);
            return Ok(());
        }

        for (name, value) in DEFAULT_COLOR_SPEC {
            self.colors.set(name, color2bool(value).unwrap_or(false));
        }

        // the [colors] section of the config file
        let config_path = self.get("config").to_string();
        let ini = match ini::Ini::load_from_file(&config_path) {
            Ok(ini) => ini,
            Err(_) => return Ok(()),
        };
        if let Some(section) = ini.section(Some("colors")) {
            for (name, value) in section.iter() {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim();
                if !DEFAULT_COLOR_SPEC.iter().any(|(k, _)| *k == name) {
                    options::cfg_log(
                        loglevels::WARNING,
                        format!("unknown color option: {name:?}, skipped"),
                    );
                    continue;
                }
                let Some(enabled) = color2bool(value) else {
                    return Err(OdooError::internal(format!(
                        "color option {name}: invalid value: {value:?}"
                    )));
                };
                self.colors.set(&name, enabled);
            }
        }
        Ok(())
    }

    /// `load_color_options()` reading the real environment.
    pub fn load_color_options(&mut self) -> OdooResult<()> {
        self.load_color_options_with(&|name| std::env::var(name).ok())
    }

    /// The `[options]` entries to save (`save()`'s selection): file-exportable
    /// options always, file-loadable ones when they differ from the default,
    /// unknown file options as-is; sorted by option name.
    pub fn to_entries(&self) -> Vec<(String, String)> {
        let def = Config::default();
        let mut out: Vec<(String, String)> = Vec::new();
        for_each_option!(self, def, name, kind, cur, dflt, {
            if let Some(d) = options::find(name) {
                let selected = if d.file_exportable() {
                    true
                } else {
                    d.file_loadable() && cur != dflt
                };
                if selected {
                    out.push((name.to_string(), format_by_kind(Some(d), kind, &cur)));
                }
            } else if cur != dflt {
                // legacy field: only when it was set to something
                out.push((name.to_string(), format_by_kind(None, kind, &cur)));
            }
        });
        for (k, v) in &self.custom {
            out.push((k.clone(), v.clone()));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// `config.save()`: write the options to the configured `config` file.
    /// `keys` limits the options written (existing file entries outside
    /// `keys` are preserved, like Python).
    pub fn save(&self, keys: Option<&[String]>) -> OdooResult<()> {
        let path = self.config_file.clone().unwrap_or_default();
        save_config_file(&path, &self.to_entries(), keys)
    }

    /// `config.save()` to an explicit path (`save_file`, the pre-existing
    /// helper of this port).
    pub fn save_file(&self, path: &str) -> OdooResult<()> {
        save_config_file(path, &self.to_entries(), None)
    }

    /// The data directory, defaulting to the platform's per-user data directory.
    pub fn data_dir(&self) -> PathBuf {
        match &self.data_dir {
            Some(d) => PathBuf::from(d),
            None => default_data_dir(),
        }
    }

    /// `config.root_path`: the odoo package directory. The Python source uses
    /// the directory of `tools/config.py`; the Rust port has no package file,
    /// so the directory of the running server binary is used.
    pub fn root_path(&self) -> PathBuf {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        PathBuf::from(_normalize(&exe_dir.to_string_lossy()))
    }

    /// `config.addons_base_dir`: `<root_path>/addons`.
    pub fn addons_base_dir(&self) -> PathBuf {
        self.root_path().join("addons")
    }

    /// `config.addons_community_dir`: `<parent of root_path>/addons`.
    pub fn addons_community_dir(&self) -> PathBuf {
        self.root_path()
            .parent()
            .map(|p| p.join("addons"))
            .unwrap_or_else(|| PathBuf::from("addons"))
    }

    /// `config.addons_data_dir`: `<data_dir>/addons/<series>`, created with
    /// restrictive permissions on first use.
    pub fn addons_data_dir(&self) -> PathBuf {
        let add_dir = self.data_dir().join("addons");
        let d = add_dir.join(crate::release::SERIES);
        if !d.exists() {
            let created = if add_dir.exists() {
                Ok(())
            } else {
                std::fs::create_dir(&add_dir).and_then(|_| set_mode(&add_dir, 0o700))
            }
            .and_then(|_| std::fs::create_dir(&d).and_then(|_| set_mode(&d, 0o500)));
            if created.is_err() {
                options::cfg_log(
                    loglevels::DEBUG,
                    format!("Failed to create addons data dir {}", d.display()),
                );
            }
        }
        d
    }

    /// `config.session_dir`: `<data_dir>/sessions`, created on first use.
    pub fn session_dir(&self) -> PathBuf {
        let d = self.data_dir().join("sessions");
        if !d.exists() {
            if let Err(e) = std::fs::create_dir_all(&d) {
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    options::cfg_log(
                        loglevels::WARNING,
                        format!("Failed to create session dir {}: {e}", d.display()),
                    );
                }
            }
            #[cfg(unix)]
            let _ = set_mode(&d, 0o700);
        }
        d
    }

    /// `config.filestore(dbname)`: `<data_dir>/filestore/<dbname>`.
    pub fn filestore(&self, dbname: &str) -> PathBuf {
        self.data_dir().join("filestore").join(dbname)
    }

    /// `config.set_admin_password(new_password)`: hash the super-admin
    /// password (`crypt_context.hash`).
    pub fn set_admin_password(&mut self, new_password: &str) {
        self.admin_passwd = hash_password(new_password);
    }

    /// `config.verify_admin_password(password)`: verify the super-admin
    /// password, possibly updating the stored hash if needed (the deprecated
    /// `plaintext` scheme is re-hashed).
    pub fn verify_admin_password(&mut self, password: &str) -> bool {
        let stored_hash = self.admin_passwd.clone();
        if stored_hash.is_empty() {
            // empty password/hash => authentication forbidden
            return false;
        }
        let (result, updated_hash) = crypt_verify_and_update(password, &stored_hash);
        if result {
            if let Some(updated_hash) = updated_hash {
                self.admin_passwd = updated_hash;
            }
            return true;
        }
        false
    }

    /// `config.http_socket_activation`.
    pub fn http_socket_activation(&self) -> bool {
        self.http_enable
            && std::env::var("LISTEN_FDS").as_deref() == Ok("1")
            && std::env::var("LISTEN_PID").ok().map(|p| p == std::process::id().to_string()).unwrap_or(false)
    }

    /// `config.max_http_threads`: `ODOO_MAX_HTTP_THREADS` or
    /// `2 * cpu_count + 1`; an error when the variable is not a positive integer.
    pub fn max_http_threads(&self) -> OdooResult<i64> {
        let cpu_count = std::thread::available_parallelism().map(|n| n.get() as i64).unwrap_or(1);
        let mht = std::env::var("ODOO_MAX_HTTP_THREADS")
            .unwrap_or_else(|_| (2 * cpu_count + 1).to_string());
        if mht.is_empty() || !mht.is_ascii() || !mht.chars().all(|c| c.is_ascii_digit()) {
            return Err(OdooError::internal(format!(
                "ODOO_MAX_HTTP_THREADS={mht} but it is not a positive integer"
            )));
        }
        mht.parse::<i64>()
            .map_err(|_| OdooError::internal(format!("ODOO_MAX_HTTP_THREADS={mht} but it is not a positive integer")))
    }

    /// `config.has_db_replica`.
    pub fn has_db_replica(&self) -> bool {
        // bool(config['db_replica_host'] or 'replica' in config['dev_mode'] or config['test_enable'])
        self.db_replica_host.as_deref().map(|h| !h.is_empty()).unwrap_or(false)
            || self.dev_mode.iter().any(|m| m == "replica")
            || self.test_enable
    }

    /// `configmanager._normalize`.
    pub fn _normalize(&self, path: &str) -> String {
        _normalize(path)
    }
}

/// The table default for a key that has no `OptionDef` (legacy fields whose
/// int value must still be parsed).
fn dummy_def() -> OptionDef {
    OptionDef {
        dest: "",
        short: &[],
        long: &[],
        ty: Ty::Int,
        action: Action::Store,
        my_default: Default_::None_,
        env_name: "",
        cli_loadable: false,
        file_loadable: false,
        file_exportable: false,
        optional_const: None,
        posix_only: false,
        help: "",
    }
}

fn format_by_kind(def: Option<&OptionDef>, kind: &str, value: &Value) -> String {
    if let Some(d) = def {
        return options::format_with(d, value);
    }
    match kind {
        "bool" => python_str(value),
        "int" => match value {
            Value::Int(i) => i.to_string(),
            other => other.to_string(),
        },
        "float" => match value {
            Value::Float(f) => py_float_repr(*f),
            other => other.to_string(),
        },
        "list" => value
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
        _ => python_str(value),
    }
}

/// `str(value)` with Python shapes for bools.
fn python_str(value: &Value) -> String {
    match value {
        Value::Bool(b) => if *b { "True".to_string() } else { "False".to_string() },
        other => other.to_string(),
    }
}

/// `dict.fromkeys(items, True)`: ordered deduplication.
fn dict_fromkeys(items: Vec<String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for item in items {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }
    seen
}

/// `_deduplicate_loggers`: avoid saving multiple logging levels for the same
/// loggers to a save file — the last level wins, the first position is kept.
fn _deduplicate_loggers(loggers: Vec<String>) -> Vec<String> {
    let mut levels: IndexMap<&str, &str> = IndexMap::new();
    for item in &loggers {
        if let Some((logger, level)) = item.split_once(':') {
            levels.insert(logger, level);
        }
    }
    levels.into_iter().map(|(logger, level)| format!("{logger}:{level}")).collect()
}

/// `os.path.abspath`: absolute path, `.`/`..` cleaned, no symlink resolution.
fn abspath(path: &str) -> String {
    let p = Path::new(path);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(p)
    };
    let cleaned = match abs.parent().map(|parent| std::fs::canonicalize(parent)) {
        Some(Ok(parent)) => parent.join(abs.file_name().unwrap_or_default()),
        _ => abs,
    };
    cleaned.to_string_lossy().to_string()
}

/// Set file permissions (unix only; Windows ignores file modes).
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

/// Write the `[options]` and `[colors]` sections of a configuration file.
fn save_config_file(
    path: &str,
    entries: &[(String, String)],
    keys: Option<&[String]>,
) -> OdooResult<()> {
    let rc_exists = Path::new(path).exists();
    let mut ini = if rc_exists && keys.is_some() {
        ini::Ini::load_from_file(path).unwrap_or_default()
    } else {
        ini::Ini::new()
    };
    if ini.section(Some("options")).is_none() {
        ini.with_section(Some("options"));
    }
    if ini.section(Some("colors")).is_none() {
        ini.with_section(Some("colors"));
    }
    for (opt, value) in entries {
        if let Some(keys) = keys {
            if !keys.iter().any(|k| k == opt) {
                continue;
            }
        }
        ini.with_section(Some("options")).set(opt, value);
    }
    let existing_colors: Vec<String> = ini
        .section(Some("colors"))
        .map(|s| s.iter().map(|(k, _)| k.to_string()).collect())
        .unwrap_or_default();
    {
        let mut section = ini.with_section(Some("colors"));
        for (color, value) in DEFAULT_COLOR_SPEC {
            if !existing_colors.iter().any(|k| k == color) {
                section.set(color, value);
            }
        }
    }

    // try to create the directories and write the file
    if !rc_exists {
        if let Some(parent) = Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()) {
            if !parent.exists() {
                if std::fs::create_dir_all(parent).is_err() {
                    eprintln!("ERROR: couldn't create the config directory");
                    return Ok(());
                }
            }
        }
    }
    match ini.write_to_file(path) {
        Ok(_) => {
            if !rc_exists {
                let _ = set_mode(Path::new(path), 0o600);
            }
            Ok(())
        }
        Err(_) => {
            eprintln!("ERROR: couldn't write the config file");
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// crypt_context: pbkdf2_sha512 (600000 rounds) + deprecated plaintext.
// ---------------------------------------------------------------------------

/// `crypt_context.hash(new_password)`: a `$pbkdf2-sha512$<rounds>$<salt>$<hash>`
/// string (passlib's format, base64 without padding and `+` replaced by `.`).
pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::fill(&mut salt);
    let digest = pbkdf2_sha512(password.as_bytes(), &salt, PBKDF2_ROUNDS);
    format!(
        "{PBKDF2_PREFIX}{PBKDF2_ROUNDS}${}${}",
        ab64_encode(&salt),
        ab64_encode(&digest)
    )
}

fn pbkdf2_sha512(password: &[u8], salt: &[u8], rounds: u32) -> Vec<u8> {
    let mut out = vec![0u8; 64]; // sha512 digest size
    pbkdf2::pbkdf2_hmac::<sha2::Sha512>(password, salt, rounds, &mut out);
    out
}

/// passlib's `ab64_encode`: base64 without padding, `+` replaced by `.`.
fn ab64_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .encode(data)
        .trim_end_matches('=')
        .replace('+', ".")
}

/// passlib's `ab64_decode`.
fn ab64_decode(encoded: &str) -> OdooResult<Vec<u8>> {
    use base64::Engine;
    let s: String = encoded.replace('.', "+");
    let padded = match s.len() % 4 {
        0 => s,
        2 => format!("{s}=="),
        3 => format!("{s}="),
        _ => return Err(OdooError::internal("invalid ab64 length")),
    };
    base64::engine::general_purpose::STANDARD
        .decode(&padded)
        .map_err(|e| OdooError::internal(format!("invalid ab64: {e}")))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// `crypt_context.verify_and_update(password, stored)`: the schemes are
/// `pbkdf2_sha512` and the deprecated `plaintext`.
fn crypt_verify_and_update(password: &str, stored: &str) -> (bool, Option<String>) {
    if let Some(rest) = stored.strip_prefix(PBKDF2_PREFIX) {
        let parts: Vec<&str> = rest.split('$').collect();
        if parts.len() == 3 {
            if let (Ok(rounds), Ok(salt), Ok(digest)) =
                (parts[0].parse::<u32>(), ab64_decode(parts[1]), ab64_decode(parts[2]))
            {
                let computed = pbkdf2_sha512(password.as_bytes(), &salt, rounds);
                return (ct_eq(&computed, &digest), None);
            }
        }
        // passlib raises on an unknown hash; refuse authentication instead.
        return (false, None);
    }
    // deprecated plaintext scheme: re-hash when the password matches
    let ok = password == stored;
    (ok, ok.then(|| hash_password(password)))
}

// ---------------------------------------------------------------------------
// Global configuration (odoo.tools.config).
// ---------------------------------------------------------------------------

static CONFIG: OnceLock<Mutex<Arc<Config>>> = OnceLock::new();

fn config_cell() -> &'static Mutex<Arc<Config>> {
    CONFIG.get_or_init(|| Mutex::new(Arc::new(Config::default())))
}

/// The global configuration (`odoo.tools.config`).
pub fn config() -> Arc<Config> {
    config_cell().lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Replace the global configuration.
pub fn set_config(config: Config) {
    *config_cell().lock().unwrap_or_else(|p| p.into_inner()) = Arc::new(config);
}

/// Modify the global configuration in place and return the new snapshot.
pub fn update_config(f: impl FnOnce(&mut Config)) -> Arc<Config> {
    let mut cell = config_cell().lock().unwrap_or_else(|p| p.into_inner());
    let mut config = (**cell).clone();
    f(&mut config);
    *cell = Arc::new(config);
    cell.clone()
}

/// `odoo.tools.config.parse_config()`: parse the command line into the global
/// configuration, then set up logging (`netsvc.init_logger()`), load the color
/// options, warn about deprecated options and flush the buffered messages.
///
/// Typical usage: `odoo::config::parse_config(&std::env::args().skip(1).collect::<Vec<_>>())`.
pub fn parse_config(args: &[String]) -> OdooResult<()> {
    parse_config_with_env(args, &|name| std::env::var(name).ok())
}

/// [`parse_config`] with an injectable environment (the `os.environ` of the
/// Python source).
pub fn parse_config_with_env(
    args: &[String],
    getenv: &dyn Fn(&str) -> Option<String>,
) -> OdooResult<()> {
    let mut cfg = Config::default();
    cfg.parse_args_with_env(args, getenv)?;
    set_config(cfg);

    // Python: netsvc.init_logger(); self.load_color_options();
    crate::netsvc::init_logger();

    {
        let mut cfg = (*config()).clone();
        cfg.load_color_options_with(getenv)?;
        set_config(cfg);
        let mut cfg = (*config()).clone();
        cfg.warn_deprecated_options()?;
        set_config(cfg);
    }
    options::_flush_log_and_warn_entries();
    // Python ends with modules.module.initialize_sys_path() — that is the
    // job of the modules unit.
    Ok(())
}

/// The default data directory (`appdirs.user_data_dir('Odoo',
/// 'OpenERP S.A.')`: `~/.local/share/Odoo` on Linux, `%LOCALAPPDATA%\OpenERP
/// S.A.\Odoo` on Windows, `~/Library/Application Support/Odoo` on macOS).
pub fn default_data_dir() -> std::path::PathBuf {
    PathBuf::from(options::default_data_dir_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::null;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn command_line_overrides() {
        let mut c = Config::default();
        // A repeated -d/--database replaces the previous value (optparse
        // `store` action), like the Python source. --workers is a
        // PosixOnlyOption: on Windows it is "no such option".
        let strs = args(&[
            "--db_host=localhost",
            "--db_port",
            "5433",
            "-d",
            "db1",
            "--database=db2",
            "--max-cron-threads",
            "4",
            "--no-http",
        ]);
        c.parse_args_with_env(&strs, &no_env).unwrap();
        assert_eq!(c.db_host.as_deref(), Some("localhost"));
        assert_eq!(c.db_port, Some(5433));
        assert_eq!(c.db_name, Some(vec!["db2".to_string()]));
        assert_eq!(c.max_cron_threads, 4);
        assert!(!c.http_enable);
        if !cfg!(windows) {
            let strs = args(&["--workers", "4"]);
            c.parse_args_with_env(&strs, &no_env).unwrap();
            assert_eq!(c.workers, 4);
        } else {
            let mut c2 = Config::default();
            let err = c2.parse_args_with_env(&args(&["--workers", "4"]), &no_env).unwrap_err();
            assert_eq!(err.to_string(), "no such option: --workers");
        }
        // --db_host is file-exportable: it shows up in the save entries.
        let keys: Vec<String> = c.to_entries().into_iter().map(|(k, _)| k).collect();
        assert!(keys.contains(&"db_host".to_string()));
    }

    #[test]
    fn unknown_keys_are_kept() {
        let mut c = Config::default();
        assert!(!c.set("something_new", "x").unwrap());
        assert_eq!(c.get("something_new"), Value::from("x"));
        assert!(c.set("smtp_port", "587").unwrap());
        assert_eq!(c.smtp_port, 587);
    }

    #[test]
    fn every_table_dest_is_settable_and_gettable() {
        // a directory that is an addons path, for the AddonsPath type
        let addon = std::env::temp_dir().join(format!("odoo_addons_zz_{}", std::process::id()));
        std::fs::create_dir_all(&addon).unwrap();
        std::fs::create_dir_all(&addon.join("base")).unwrap();
        std::fs::write(addon.join("base").join("__init__.py"), "").unwrap();
        std::fs::write(addon.join("base").join("__manifest__.py"), "{}").unwrap();

        let mut c = Config::default();
        for def in OPTIONS {
            let dest = def.dest;
            let sample: String = match def.ty {
                Ty::Int => "7".to_string(),
                Ty::Float => "2.5".to_string(),
                Ty::Str => "x".to_string(),
                Ty::Choice(choices) => choices[0].to_string(),
                Ty::Bool => "1".to_string(),
                Ty::Path => "somewhere/sub".to_string(),
                Ty::Comma => "a,b".to_string(),
                Ty::AddonsPath | Ty::UpgradePath | Ty::PreUpgradeScripts => {
                    addon.to_string_lossy().to_string()
                }
                Ty::WithoutDemo => "0".to_string(),
            };
            // must not error and must be known (Ok(true)) for every dest of
            // the table; the value must be readable back.
            let known = c.set(dest, &sample).unwrap();
            assert!(known, "dest {dest} is not handled by Config::set");
            assert!(c.has(dest), "dest {dest} not found by Config::has");
            assert!(
                !c.get(dest).is_null(),
                "dest {dest} set to {sample} reads back as None"
            );
        }
        // the with_demo dest is shared by --with-demo and --without-demo
        assert!(c.has("with_demo"));
        std::fs::remove_dir_all(&addon).ok();
    }

    #[test]
    fn defaults_match_the_python_table() {
        let c = Config::default();
        assert_eq!(c.server_wide_modules, vec!["base", "rpc", "web"]);
        assert_eq!(c.http_port, 8069);
        assert_eq!(c.gevent_port, 8072);
        assert!(c.http_enable);
        assert_eq!(c.http_interface, "127.0.0.1");
        assert_eq!(c.max_cron_threads, 2);
        assert_eq!(c.limit_time_cpu, 60);
        assert_eq!(c.limit_time_real, 120);
        assert_eq!(c.limit_time_real_cron, -1);
        assert_eq!(c.limit_time_worker_cron, 0);
        assert_eq!(c.limit_memory_soft, 2048 * 1024 * 1024);
        assert_eq!(c.limit_memory_hard, 2560 * 1024 * 1024);
        assert_eq!(c.limit_request, 65536);
        assert_eq!(c.db_maxconn, 64);
        assert_eq!(c.db_app_name, "odoo-{pid}");
        assert_eq!(c.db_system.as_deref(), Some("postgres"));
        assert_eq!(c.db_sslmode, "prefer");
        assert!(c.list_db);
        assert_eq!(c.log_level, "info");
        assert_eq!(c.log_handler, vec![":INFO"]);
        assert_eq!(c.log_db_level, "warning");
        assert_eq!(c.smtp_server, "localhost");
        assert_eq!(c.smtp_port, 25);
        assert_eq!(c.admin_passwd, "admin");
        assert_eq!(c.csv_internal_sep, ",");
        assert_eq!(c.import_file_maxbytes, 10 * 1024 * 1024);
        assert_eq!(c.websocket_rate_limit_delay, 0.2);
        assert_eq!(c.transient_age_limit, 1.0);
        assert_eq!(c.unsafe_policy, "log");
        assert_eq!(c.geoip_database, "/usr/share/GeoIP/GeoLite2-City.mmdb");
        assert!(c.data_dir.as_deref().map(|d| !d.is_empty()).unwrap_or(false));
        assert!(c.config_file.as_deref().map(|f| f.ends_with("odoo.conf")).unwrap_or(false));
        assert!(!c.test_enable);
        assert_eq!(c.test_tags, "");
    }

    #[test]
    fn set_parses_by_option_type() {
        let mut c = Config::default();
        c.set("http_port", "8071").unwrap();
        assert_eq!(c.http_port, 8071);
        c.set("websocket_rate_limit_delay", "0.3").unwrap();
        assert_eq!(c.websocket_rate_limit_delay, 0.3);
        c.set("db_sslmode", "require").unwrap();
        assert_eq!(c.db_sslmode, "require");
        assert!(c.set("db_sslmode", "bogus").is_err());
        c.set("log_level", "debug_rpc").unwrap();
        assert_eq!(c.log_level, "debug_rpc");
        assert!(c.set("log_level", "bogus").is_err());
        // legacy aliases of the option names
        c.set("db-filter", ".*").unwrap();
        assert_eq!(c.db_filter.as_deref(), Some(".*"));
        c.set("language", "fr_FR").unwrap();
        assert_eq!(c.language.as_deref(), Some("fr_FR"));
        // 'None' is None
        c.set("db_replica_host", "None").unwrap();
        assert!(c.db_replica_host.is_none());
        c.set("db_replica_host", "").unwrap();
        assert_eq!(c.db_replica_host.as_deref(), Some(""));
        assert!(!c.has_db_replica());
    }

    #[test]
    fn env_options_apply_and_are_overridden_by_the_cli() {
        let env = |name: &str| -> Option<String> {
            match name {
                "PGHOST" => Some("envhost".to_string()),
                "PGPORT" => Some("5434".to_string()),
                "PGDATABASE" => Some("envdb1,envdb2".to_string()),
                "ODOO_LOG_HANDLER" => Some("odoo.env:INFO".to_string()),
                "ODOO_DEV" => Some("all".to_string()),
                _ => None,
            }
        };
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["--db_host=clihost"]), &env).unwrap();
        assert_eq!(c.db_host.as_deref(), Some("clihost"));
        assert_eq!(c.db_port, Some(5434));
        assert_eq!(c.db_name, Some(vec!["envdb1".to_string(), "envdb2".to_string()]));
        assert!(c.dev_mode.contains(&"access".to_string()));
        assert!(c.dev_mode.contains(&"xml".to_string()));
        // the env log handler ends up in the accumulated log_handler
        assert!(c.log_handler.contains(&"odoo.env:INFO".to_string()));
        // the OPENERP_SERVER deprecation warning
        let mut c2 = Config::default();
        let env2 = |name: &str| -> Option<String> {
            if name == "OPENERP_SERVER" { Some("x.conf".to_string()) } else { None }
        };
        c2.parse_args_with_env(&args(&[]), &env2).unwrap();
    }

    #[test]
    fn config_file_and_command_line_precedence() {
        let dir = std::env::temp_dir().join(format!("odoo_cfg_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("odoo_test.conf");
        std::fs::write(
            &path,
            "[options]\nhttp_port = 8099\ndb_host = filehost\nmax_cron_threads = 3\nwithout_demo = True\n",
        )
        .unwrap();
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["-c", path.to_string_lossy().as_ref(), "--http-port=8098"]), &no_env)
            .unwrap();
        assert_eq!(c.http_port, 8098); // command line wins
        assert_eq!(c.db_host.as_deref(), Some("filehost")); // file value
        assert_eq!(c.max_cron_threads, 3);
        // without_demo = True -> with_demo = False
        assert!(!c.with_demo);
        // -c is a path option: the value is normalized (normcase on Windows)
        assert_eq!(
            c.config_file.as_deref(),
            Some(options::_normalize(&path.to_string_lossy()).as_str())
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_config_file_errors_only_when_selected_with_c() {
        let mut c = Config::default();
        let err = c
            .parse_args_with_env(&args(&["-c", "definitely_missing_zz.conf"]), &no_env)
            .unwrap_err();
        assert!(err.to_string().contains("doesn't exist or is not readable"), "{err}");
        // with --save it is allowed (it will be generated)
        let mut c = Config::default();
        c.parse_args_with_env(
            &args(&["-c", "definitely_missing_zz.conf", "--save", "--stop-after-init"]),
            &no_env,
        )
        .unwrap();
        assert!(c.save);
        std::fs::remove_file("definitely_missing_zz.conf").ok();
    }

    #[test]
    fn postprocess_exclusive_and_dependant_options() {
        let mut c = Config::default();
        let err = c
            .parse_args_with_env(&args(&["--syslog", "--logfile=x.log"]), &no_env)
            .unwrap_err();
        assert!(err.to_string().contains("exclusive"), "{err}");

        let mut c = Config::default();
        let err = c.parse_args_with_env(&args(&["--i18n-overwrite"]), &no_env).unwrap_err();
        assert!(err.to_string().contains("i18n-overwrite"), "{err}");

        // two databases (comma list) with -i
        let mut c = Config::default();
        let err = c
            .parse_args_with_env(&args(&["-d", "a,b", "-i", "base"]), &no_env)
            .unwrap_err();
        assert!(err.to_string().contains("multiple databases"), "{err}");
    }

    #[test]
    fn server_wide_modules_get_base_and_web() {
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["--load", "rpc"]), &no_env).unwrap();
        // base and web are prepended (web last, reading the updated value)
        assert_eq!(c.server_wide_modules, vec!["web", "base", "rpc"]);

        let mut c = Config::default();
        c.parse_args_with_env(&args(&[]), &no_env).unwrap();
        assert_eq!(c.server_wide_modules, vec!["base", "rpc", "web"]);
    }

    #[test]
    fn test_tags_enable_tests() {
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["--test-tags", "/module"]), &no_env).unwrap();
        assert!(c.test_enable);
        assert!(c.stop_after_init);
        assert_eq!(c.test_tags, "/module");

        let mut c = Config::default();
        c.parse_args_with_env(&args(&["--test-enable"]), &no_env).unwrap();
        assert!(c.test_enable);
        assert_eq!(c.test_tags, "+standard");
        assert!(c.stop_after_init);

        let mut c = Config::default();
        c.parse_args_with_env(&args(&[]), &no_env).unwrap();
        assert!(!c.test_enable);
        assert!(!c.stop_after_init);
    }

    #[test]
    fn log_handlers_are_deduplicated_last_wins() {
        let mut c = Config::default();
        c.parse_args_with_env(
            &args(&["--log-handler", "odoo.orm:DEBUG", "--log-handler", ":WARNING", "--log-sql"]),
            &no_env,
        )
        .unwrap();
        // The default ':INFO' entry is superseded by the CLI ':WARNING' for
        // the root logger (dict first-position, last-value).
        assert_eq!(
            c.log_handler,
            vec![":WARNING", "odoo.orm:DEBUG", "odoo.sql_db:DEBUG"]
        );
    }

    #[test]
    fn init_and_update_become_ordered_sets() {
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["-i", "a,b,a", "-u", "x,y"]), &no_env).unwrap();
        assert_eq!(c.init, vec!["a", "b"]);
        assert_eq!(c.update, vec!["x", "y"]);

        let mut c = Config::default();
        c.parse_args_with_env(&args(&["-u", "all,other"]), &no_env).unwrap();
        assert_eq!(c.update, vec!["base"]);
    }

    #[test]
    fn without_demo_forms() {
        // bare --without-demo -> without demo data
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["--without-demo"]), &no_env).unwrap();
        assert!(!c.with_demo);
        assert_eq!(c.without_demo, Some(Vec::new()));

        // --without-demo 0 -> the value says demo is NOT skipped
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["--without-demo", "0"]), &no_env).unwrap();
        assert!(c.with_demo);
        assert_eq!(c.without_demo, None);

        // --with-demo
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["--with-demo"]), &no_env).unwrap();
        assert!(c.with_demo);
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("odoo_cfg_save_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("roundtrip.conf");
        let mut c = Config::default();
        c.parse_args_with_env(
            &args(&[
                "-c", path.to_string_lossy().as_ref(),
                "--save",
                "--db_host=rt-host",
                "--db_maxconn=31",
                "--no-http",
                "--log-level=debug",
                "-d", "rt-db",
            ]),
            &no_env,
        )
        .unwrap();
        assert!(path.exists());
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("[options]"));
        assert!(content.contains("[colors]"));
        // --save itself is not saved (file_loadable=False)
        assert!(!content.contains("save ="));

        let mut loaded = Config::default();
        loaded.parse_args_with_env(&args(&["-c", path.to_string_lossy().as_ref()]), &no_env).unwrap();
        assert_eq!(loaded.db_host.as_deref(), Some("rt-host"));
        assert_eq!(loaded.db_maxconn, 31);
        assert!(!loaded.http_enable);
        assert_eq!(loaded.log_level, "debug");
        assert_eq!(loaded.db_name, Some(vec!["rt-db".to_string()]));
        // and the option set of the file is exactly the parsed one
        assert_eq!(loaded.get("db_host"), c.get("db_host"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_file_load_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("odoo_cfg_rt2_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rt2.conf");
        let mut c = Config::default();
        c.set("db_host", "h1").unwrap();
        c.set("db_maxconn", "17").unwrap();
        c.save_file(path.to_string_lossy().as_ref()).unwrap();

        let mut loaded = Config::default();
        loaded.load_file(&path).unwrap();
        assert_eq!(loaded.db_host.as_deref(), Some("h1"));
        assert_eq!(loaded.db_maxconn, 17);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn deprecated_alias_options() {
        // import_image_maxbytes is the deprecated alias of import_file_maxbytes
        let dir = std::env::temp_dir().join(format!("odoo_cfg_alias_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("alias.conf");
        std::fs::write(&path, "[options]\nimport_image_maxbytes = 10485760\n").unwrap();
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["-c", path.to_string_lossy().as_ref()]), &no_env).unwrap();
        c.warn_deprecated_options().unwrap();
        // the alias holds the default value: info only, nothing applied
        assert_eq!(c.import_file_maxbytes, 10 * 1024 * 1024);
        assert_eq!(c.custom.get("import_image_maxbytes").map(|s| s.as_str()), Some("10485760"));

        // a different value than the default is applied with a warning
        std::fs::write(&path, "[options]\nimport_image_maxbytes = 42\n").unwrap();
        let mut c = Config::default();
        c.parse_args_with_env(&args(&["-c", path.to_string_lossy().as_ref()]), &no_env).unwrap();
        c.warn_deprecated_options().unwrap();
        assert_eq!(c.import_file_maxbytes, 42);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn colors_from_environment() {
        let env = |name: &str| -> Option<String> {
            match name {
                "NO_COLOR" => Some("1".to_string()),
                _ => None,
            }
        };
        let mut c = Config::default();
        c.load_color_options_with(&env).unwrap();
        assert!(!c.colors.loglevel);

        let env = |name: &str| -> Option<String> {
            match name {
                "FORCE_COLOR" => Some("1".to_string()),
                _ => None,
            }
        };
        let mut c = Config::default();
        c.load_color_options_with(&env).unwrap();
        assert!(c.colors.loglevel);
        assert!(c.colors.pid);

        let env = |name: &str| -> Option<String> {
            match name {
                "ODOO_PY_COLORS" => Some("always".to_string()),
                _ => None,
            }
        };
        let mut c = Config::default();
        c.load_color_options_with(&env).unwrap();
        assert!(c.colors.sql);

        let env = |name: &str| -> Option<String> {
            match name {
                "ODOO_PY_COLORS" => Some("bogus".to_string()),
                _ => None,
            }
        };
        let mut c = Config::default();
        assert!(c.load_color_options_with(&env).is_err());
    }

    #[test]
    fn admin_password_hashes_and_verifies() {
        let mut c = Config::default();
        c.set_admin_password("s3cret");
        let hash = c.admin_passwd.clone();
        assert!(hash.starts_with("$pbkdf2-sha512$600000$"), "{hash}");
        // self-consistent: the stored salt and digest verify the password
        let rest = hash.trim_start_matches("$pbkdf2-sha512$");
        let parts: Vec<&str> = rest.split('$').collect();
        assert_eq!(parts.len(), 3);
        let salt = ab64_decode(parts[1]).unwrap();
        let digest = ab64_decode(parts[2]).unwrap();
        assert_eq!(digest.len(), 64);
        let computed = pbkdf2_sha512(b"s3cret", &salt, 600_000);
        assert!(ct_eq(&computed, &digest));
        // wrong password does not verify
        assert!(!c.verify_admin_password("wrong"));
        assert_eq!(c.admin_passwd, hash);
        // right password verifies without rehashing
        assert!(c.verify_admin_password("s3cret"));
        assert_eq!(c.admin_passwd, hash);
        // empty hash forbids authentication
        let mut c = Config::default();
        assert!(c.admin_passwd == "admin");
        c.admin_passwd = String::new();
        assert!(!c.verify_admin_password("admin"));
        // a stored plaintext (deprecated scheme) verifies and is re-hashed
        let mut c = Config::default();
        c.admin_passwd = "plain".to_string();
        assert!(c.verify_admin_password("plain"));
        assert!(c.admin_passwd.starts_with("$pbkdf2-sha512$"));
        assert!(c.verify_admin_password("plain"));
    }

    #[test]
    fn derived_paths() {
        let c = Config::default();
        // root_path is the binary directory in the Rust port
        assert!(c.root_path().is_absolute() || c.root_path().exists());
        assert_eq!(c.addons_base_dir(), c.root_path().join("addons"));
        assert!(c.filestore("mydb").ends_with("filestore/mydb") || c.filestore("mydb").ends_with("filestore\\mydb"));
        assert!(c.session_dir().display().to_string().contains("sessions"));
        let _ = c.addons_data_dir();
        assert!(c.max_http_threads().unwrap() >= 1);
        assert!(!c.http_socket_activation());
    }

    #[test]
    fn get_and_set_item_shapes() {
        // an addons directory for the addons_path option
        let addon = std::env::temp_dir().join(format!("odoo_addons_gz_{}", std::process::id()));
        std::fs::create_dir_all(&addon).unwrap();
        std::fs::create_dir_all(&addon.join("web")).unwrap();
        std::fs::write(addon.join("web").join("__init__.py"), "").unwrap();
        std::fs::write(addon.join("web").join("__manifest__.py"), "{}").unwrap();

        let mut c = Config::default();
        let addon_str = addon.to_string_lossy().to_string();
        c.set("addons_path", &addon_str).unwrap();
        // _check_addons_path normalizes the paths
        assert_eq!(
            c.get("addons_path"),
            Value::from_vec([crate::config::options::_normalize(&addon_str)])
        );
        // an invalid addons directory is skipped (warning) but the key exists
        c.set("addons_path", "nonexistent_zz").unwrap();
        assert_eq!(c.get("addons_path"), Value::Array(vec![]));

        c.set("list_db", "false").unwrap();
        assert_eq!(c.get("list_db"), Value::Bool(false));
        c.set("db_name", "one,two").unwrap();
        assert_eq!(c.get("db_name"), Value::from_vec(["one", "two"]));
        assert_eq!(c.get("unknown_thing"), null);
        assert_eq!(c.parse("http_port", "8070").unwrap(), Value::Int(8070));
        assert_eq!(c.format("http_port", &Value::Int(8070)).unwrap(), "8070");
        assert_eq!(c.format("with_demo", &Value::Bool(true)).unwrap(), "True");
        std::fs::remove_dir_all(&addon).ok();
    }
}
