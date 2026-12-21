//! Port of `odoo/tools/config.py`: the server options.
//!
//! Options come from three places, in increasing precedence: built-in defaults,
//! the configuration file (`[options]` section), the command line. The result is
//! global state, read through [`config`].
//!
//! STATUS: the option table covers the options the server needs to start and the
//! ones used by the core crates. Compare with `tools/config.py` when porting
//! code that reads an option missing here: unknown keys are kept in
//! [`Config::custom`] instead of being rejected.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use indexmap::IndexMap;

use crate::exceptions::{OdooError, OdooResult};
use crate::value::Value;

const MIB: i64 = 1024 * 1024;

/// The server options (`odoo.tools.config`).
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Directories searched for modules, `os.pathsep` separated on the command line.
    pub addons_path: Vec<String>,
    /// Directory holding filestore, sessions and so on; defaults to the platform data dir.
    pub data_dir: Option<String>,
    /// Modules loaded in every database (`base,web`).
    pub server_wide_modules: Vec<String>,
    pub http_port: i64,
    pub gevent_port: i64,
    pub http_enable: bool,
    pub gevent_enable: bool,
    pub http_interface: String,
    pub gevent_interface: String,
    pub workers: i64,
    pub max_cron_threads: i64,
    pub limit_time_cpu: i64,
    pub limit_time_real: i64,
    pub limit_time_real_cron: i64,
    pub limit_memory_soft: i64,
    pub limit_memory_hard: i64,
    pub limit_request: i64,
    pub proxy_mode: bool,
    pub x_sendfile: bool,
    pub db_host: Option<String>,
    pub db_port: Option<i64>,
    pub db_user: Option<String>,
    pub db_password: Option<String>,
    /// `None` is `False` (no default database); `Some(list)` for one or more `-d`.
    pub db_name: Option<Vec<String>>,
    pub db_template: String,
    pub db_sslmode: String,
    pub db_maxconn: i64,
    pub db_app_name: String,
    pub db_filter: Option<String>,
    pub db_replica_host: Option<String>,
    pub db_replica_port: Option<i64>,
    pub db_replica_user: Option<String>,
    pub db_replica_password: Option<String>,
    pub db_replica_sslmode: String,
    pub db_system: Option<String>,
    pub list_db: bool,
    pub pg_path: Option<String>,
    pub logfile: Option<String>,
    pub log_level: String,
    pub log_handler: String,
    pub log_db: Option<String>,
    pub log_db_level: String,
    pub log_request: bool,
    pub syslog: bool,
    pub colors_sql: String,
    pub test_enable: bool,
    pub test_file: Vec<String>,
    pub test_tags: String,
    pub stop_after_init: bool,
    pub smtp_server: String,
    pub smtp_port: i64,
    pub smtp_user: Option<String>,
    pub smtp_password: Option<String>,
    pub smtp_ssl: bool,
    pub email_from: Option<String>,
    pub import_partial: bool,
    /// `None` is `False`; `Some([])` means "without demo everywhere".
    pub without_demo: Option<Vec<String>>,
    pub language: Option<String>,
    pub i18n_export: Option<String>,
    pub i18n_import: Option<String>,
    pub i18n_overwrite: bool,
    pub translate_modules: Vec<String>,
    pub unaccent: bool,
    pub geoip_database: String,
    pub websocket_write_limit: i64,
    pub shell_interface: String,
    pub save: bool,
    /// Modules to install (`-i`).
    pub init: Vec<String>,
    /// Modules to update (`-u`).
    pub update: Vec<String>,
    /// The configuration file that was loaded, if any.
    pub config_file: Option<String>,
    /// Options set in the file or on the command line that this struct does not model.
    pub custom: IndexMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            addons_path: Vec::new(),
            data_dir: None,
            server_wide_modules: vec!["base".to_string(), "web".to_string()],
            http_port: 8069,
            gevent_port: 8072,
            http_enable: true,
            gevent_enable: false,
            http_interface: String::new(),
            gevent_interface: String::new(),
            workers: 0,
            max_cron_threads: 2,
            limit_time_cpu: 60,
            limit_time_real: 120,
            limit_time_real_cron: -1,
            limit_memory_soft: 2048 * MIB,
            limit_memory_hard: 2560 * MIB,
            limit_request: 8192,
            proxy_mode: false,
            x_sendfile: false,
            db_host: None,
            db_port: None,
            db_user: None,
            db_password: None,
            db_name: None,
            db_template: "template0".to_string(),
            db_sslmode: "prefer".to_string(),
            db_maxconn: 64,
            db_app_name: String::new(),
            db_filter: None,
            db_replica_host: None,
            db_replica_port: None,
            db_replica_user: None,
            db_replica_password: None,
            db_replica_sslmode: "prefer".to_string(),
            db_system: None,
            list_db: true,
            pg_path: None,
            logfile: None,
            log_level: "info".to_string(),
            log_handler: ":INFO".to_string(),
            log_db: None,
            log_db_level: "warning".to_string(),
            log_request: true,
            syslog: false,
            colors_sql: "auto".to_string(),
            test_enable: false,
            test_file: Vec::new(),
            test_tags: "+standard".to_string(),
            stop_after_init: false,
            smtp_server: "localhost".to_string(),
            smtp_port: 25,
            smtp_user: None,
            smtp_password: None,
            smtp_ssl: false,
            email_from: None,
            import_partial: false,
            without_demo: None,
            language: None,
            i18n_export: None,
            i18n_import: None,
            i18n_overwrite: false,
            translate_modules: vec!["all".to_string()],
            unaccent: false,
            geoip_database: "/usr/share/GeoIP/GeoLite2-City.mmdb".to_string(),
            websocket_write_limit: 67_108_864,
            shell_interface: "ipython".to_string(),
            save: false,
            init: Vec::new(),
            update: Vec::new(),
            config_file: None,
            custom: IndexMap::new(),
        }
    }
}

fn non_empty(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("false") || raw == "0" {
        None
    } else {
        Some(raw.to_string())
    }
}

fn split_list(raw: &str) -> Vec<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('[') || raw.starts_with('(') {
        // "[]" / "()" / empty: Python's repr of an empty list.
        return Vec::new();
    }
    raw.split(|c| c == ',' || c == ';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn parse_bool(raw: &str) -> OdooResult<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "false" | "off" | "no" | "none" => Ok(false),
        "1" | "true" | "on" | "yes" => Ok(true),
        other => Err(OdooError::internal(format!("expected a boolean, got '{other}'"))),
    }
}

fn parse_int(raw: &str) -> OdooResult<i64> {
    let raw = raw.trim();
    if raw.eq_ignore_ascii_case("false") || raw.is_empty() {
        return Ok(0);
    }
    if raw.eq_ignore_ascii_case("true") {
        return Ok(1);
    }
    raw.parse::<i64>().map_err(|_| OdooError::internal(format!("expected an integer, got '{raw}'")))
}

/// Call `$body` once per modelled option, with `$name` (the option key), `$kind`
/// (`"str"`, `"int"`, `"bool"` or `"list"`), `$cur` (the option's value in
/// `$self`) and `$dflt` (its value in `$def`) bound in scope.
macro_rules! for_each_option {
    ($self:ident, $def:ident, $name:ident, $kind:ident, $cur:ident, $dflt:ident, $body:tt) => {{
        macro_rules! opt_bool { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "bool"; let $cur = Value::Bool($self.$c); let $dflt = Value::Bool($def.$c); $body }}; }
        macro_rules! opt_int { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "int"; let $cur = Value::Int($self.$c); let $dflt = Value::Int($def.$c); $body }}; }
        macro_rules! opt_optint { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "int"; let $cur = $self.$c.map(Value::Int).unwrap_or(Value::Null); let $dflt = $def.$c.map(Value::Int).unwrap_or(Value::Null); $body }}; }
        macro_rules! opt_str { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "str"; let $cur = Value::from($self.$c.clone()); let $dflt = Value::from($def.$c.clone()); $body }}; }
        macro_rules! opt_optstr { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "str"; let $cur = $self.$c.clone().map(Value::from).unwrap_or(Value::Null); let $dflt = $def.$c.clone().map(Value::from).unwrap_or(Value::Null); $body }}; }
        macro_rules! opt_list { ($k:expr, $c:ident) => {{ let $name = $k; let $kind = "list"; let $cur = Value::from_vec($self.$c.iter().cloned()); let $dflt = Value::from_vec($def.$c.iter().cloned()); $body }}; }
        opt_list!("addons_path", addons_path);
        opt_optstr!("data_dir", data_dir);
        opt_list!("server_wide_modules", server_wide_modules);
        opt_int!("http_port", http_port);
        opt_int!("gevent_port", gevent_port);
        opt_bool!("http_enable", http_enable);
        opt_bool!("gevent_enable", gevent_enable);
        opt_str!("http_interface", http_interface);
        opt_str!("gevent_interface", gevent_interface);
        opt_int!("workers", workers);
        opt_int!("max_cron_threads", max_cron_threads);
        opt_int!("limit_time_cpu", limit_time_cpu);
        opt_int!("limit_time_real", limit_time_real);
        opt_int!("limit_time_real_cron", limit_time_real_cron);
        opt_int!("limit_memory_soft", limit_memory_soft);
        opt_int!("limit_memory_hard", limit_memory_hard);
        opt_int!("limit_request", limit_request);
        opt_bool!("proxy_mode", proxy_mode);
        opt_bool!("x_sendfile", x_sendfile);
        opt_optstr!("db_host", db_host);
        opt_optint!("db_port", db_port);
        opt_optstr!("db_user", db_user);
        opt_optstr!("db_password", db_password);
        opt_int!("db_maxconn", db_maxconn);
        opt_str!("db_template", db_template);
        opt_str!("db_sslmode", db_sslmode);
        opt_str!("db_app_name", db_app_name);
        opt_optstr!("db_filter", db_filter);
        opt_optstr!("db_replica_host", db_replica_host);
        opt_optint!("db_replica_port", db_replica_port);
        opt_optstr!("db_replica_user", db_replica_user);
        opt_optstr!("db_replica_password", db_replica_password);
        opt_str!("db_replica_sslmode", db_replica_sslmode);
        opt_optstr!("db_system", db_system);
        opt_bool!("list_db", list_db);
        opt_optstr!("pg_path", pg_path);
        opt_optstr!("logfile", logfile);
        opt_str!("log_level", log_level);
        opt_str!("log_handler", log_handler);
        opt_optstr!("log_db", log_db);
        opt_str!("log_db_level", log_db_level);
        opt_bool!("log_request", log_request);
        opt_bool!("syslog", syslog);
        opt_str!("colors_sql", colors_sql);
        opt_bool!("test_enable", test_enable);
        opt_list!("test_file", test_file);
        opt_str!("test_tags", test_tags);
        opt_bool!("stop_after_init", stop_after_init);
        opt_str!("smtp_server", smtp_server);
        opt_int!("smtp_port", smtp_port);
        opt_optstr!("smtp_user", smtp_user);
        opt_optstr!("smtp_password", smtp_password);
        opt_bool!("smtp_ssl", smtp_ssl);
        opt_optstr!("email_from", email_from);
        opt_bool!("import_partial", import_partial);
        opt_optstr!("language", language);
        opt_optstr!("i18n_export", i18n_export);
        opt_optstr!("i18n_import", i18n_import);
        opt_bool!("i18n_overwrite", i18n_overwrite);
        opt_list!("translate_modules", translate_modules);
        opt_bool!("unaccent", unaccent);
        opt_str!("geoip_database", geoip_database);
        opt_int!("websocket_write_limit", websocket_write_limit);
        opt_str!("shell_interface", shell_interface);
    }};
}

impl Config {
    /// Set one option from its textual form. Returns `false` when the key is not
    /// modelled (the value is then kept in `custom`).
    pub fn set(&mut self, key: &str, raw: &str) -> OdooResult<bool> {
        let key = key.trim().replace(['-', '.'], "_");
        let raw = raw.trim();
        match key.as_str() {
            "addons_path" => self.addons_path = split_list(raw),
            "data_dir" => self.data_dir = non_empty(raw),
            "server_wide_modules" | "server_wide_module" => self.server_wide_modules = split_list(raw),
            "http_port" | "xmlrpc_port" | "port" => self.http_port = parse_int(raw)?,
            "gevent_port" | "longpolling_port" => self.gevent_port = parse_int(raw)?,
            "http_enable" | "xmlrpc" => self.http_enable = parse_bool(raw)?,
            "gevent_enable" => self.gevent_enable = parse_bool(raw)?,
            "http_interface" | "xmlrpc_interface" => self.http_interface = raw.to_string(),
            "gevent_interface" => self.gevent_interface = raw.to_string(),
            "workers" => self.workers = parse_int(raw)?,
            "max_cron_threads" => self.max_cron_threads = parse_int(raw)?,
            "limit_time_cpu" => self.limit_time_cpu = parse_int(raw)?,
            "limit_time_real" => self.limit_time_real = parse_int(raw)?,
            "limit_time_real_cron" => self.limit_time_real_cron = parse_int(raw)?,
            "limit_memory_soft" => self.limit_memory_soft = parse_int(raw)?,
            "limit_memory_hard" => self.limit_memory_hard = parse_int(raw)?,
            "limit_request" => self.limit_request = parse_int(raw)?,
            "proxy_mode" => self.proxy_mode = parse_bool(raw)?,
            "x_sendfile" => self.x_sendfile = parse_bool(raw)?,
            "db_host" => self.db_host = non_empty(raw),
            "db_port" => self.db_port = if raw.is_empty() || raw == "-1" || raw.eq_ignore_ascii_case("false") { None } else { Some(parse_int(raw)?) },
            "db_user" => self.db_user = non_empty(raw),
            "db_password" => self.db_password = non_empty(raw),
            "db_name" | "database" | "db_names" => self.db_name = Some(split_list(raw)),
            "db_template" => self.db_template = raw.to_string(),
            "db_sslmode" => self.db_sslmode = raw.to_string(),
            "db_maxconn" => self.db_maxconn = parse_int(raw)?,
            "db_app_name" => self.db_app_name = raw.to_string(),
            "db_filter" => self.db_filter = non_empty(raw),
            "db_replica_host" => self.db_replica_host = non_empty(raw),
            "db_replica_port" => self.db_replica_port = if raw.is_empty() { None } else { Some(parse_int(raw)?) },
            "db_replica_user" => self.db_replica_user = non_empty(raw),
            "db_replica_password" => self.db_replica_password = non_empty(raw),
            "db_replica_sslmode" => self.db_replica_sslmode = raw.to_string(),
            "db_system" => self.db_system = non_empty(raw),
            "list_db" => self.list_db = parse_bool(raw)?,
            "pg_path" => self.pg_path = non_empty(raw),
            "logfile" => self.logfile = non_empty(raw),
            "log_level" => self.log_level = raw.to_string(),
            "log_handler" => self.log_handler = raw.to_string(),
            "log_db" => self.log_db = non_empty(raw),
            "log_db_level" => self.log_db_level = raw.to_string(),
            "log_request" => self.log_request = parse_bool(raw)?,
            "syslog" => self.syslog = parse_bool(raw)?,
            "colors_sql" => self.colors_sql = raw.to_string(),
            "test_enable" => self.test_enable = parse_bool(raw)?,
            "test_file" => self.test_file = split_list(raw),
            "test_tags" => self.test_tags = raw.to_string(),
            "stop_after_init" => self.stop_after_init = parse_bool(raw)?,
            "smtp_server" => self.smtp_server = raw.to_string(),
            "smtp_port" => self.smtp_port = parse_int(raw)?,
            "smtp_user" => self.smtp_user = non_empty(raw),
            "smtp_password" => self.smtp_password = non_empty(raw),
            "smtp_ssl" => self.smtp_ssl = parse_bool(raw)?,
            "email_from" => self.email_from = non_empty(raw),
            "import_partial" => self.import_partial = parse_bool(raw)?,
            "without_demo" => {
                self.without_demo = if raw.is_empty() || parse_bool(raw)? {
                    Some(Vec::new())
                } else {
                    Some(split_list(raw))
                }
            }
            "language" | "load_language" => self.language = non_empty(raw),
            "i18n_export" => self.i18n_export = non_empty(raw),
            "i18n_import" => self.i18n_import = non_empty(raw),
            "i18n_overwrite" => self.i18n_overwrite = parse_bool(raw)?,
            "translate_modules" => self.translate_modules = split_list(raw),
            "unaccent" => self.unaccent = parse_bool(raw)?,
            "geoip_database" => self.geoip_database = raw.to_string(),
            "websocket_write_limit" => self.websocket_write_limit = parse_int(raw)?,
            "shell_interface" => self.shell_interface = raw.to_string(),
            "init" => self.init = split_list(raw),
            "update" => self.update = split_list(raw),
            "save" => self.save = parse_bool(raw)?,
            other => {
                self.custom.insert(other.to_string(), raw.to_string());
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `config[key]` for any option, as a `Value` (`Value::Null` when unset).
    pub fn get(&self, key: &str) -> Value {
        let key = key.trim().replace(['-', '.'], "_");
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
        let key = key.trim().replace(['-', '.'], "_");
        let def = Config::default();
        let mut found = false;
        for_each_option!(self, def, name, _kind, _cur, _dflt, {
            if name == key {
                found = true;
            }
        });
        found
    }

    /// Read the `[options]` section of a configuration file.
    pub fn load_file(&mut self, path: &Path) -> OdooResult<()> {
        let ini = ini::Ini::load_from_file(path)
            .map_err(|e| OdooError::internal(format!("cannot read config file {}: {e}", path.display())))?;
        let section = match ini.section(Some("options")) {
            Some(s) => s,
            None => return Ok(()),
        };
        for (k, v) in section.iter() {
            self.set(k, v)?;
        }
        self.config_file = Some(path.to_string_lossy().to_string());
        Ok(())
    }

    /// Options that differ from the built-in defaults, as `(key, value)` pairs
    /// in configuration-file syntax.
    pub fn to_entries(&self) -> Vec<(String, String)> {
        let def = Config::default();
        let mut out = Vec::new();
        for_each_option!(self, def, name, _kind, cur, dflt, {
            if cur != dflt {
                out.push((name.to_string(), config_value_to_string(&cur)));
            }
        });
        if self.init != def.init {
            out.push(("init".to_string(), self.init.join(",")));
        }
        if self.update != def.update {
            out.push(("update".to_string(), self.update.join(",")));
        }
        if let Some(demo) = &self.without_demo {
            out.push((
                "without_demo".to_string(),
                if demo.is_empty() { "True".to_string() } else { demo.join(",") },
            ));
        }
        for (k, v) in &self.custom {
            out.push((k.clone(), v.clone()));
        }
        out
    }

    /// `config.save()`: write the non-default options to `path`.
    pub fn save_file(&self, path: &str) -> OdooResult<()> {
        let mut ini = ini::Ini::new();
        let mut section = ini.with_section(Some("options"));
        for (k, v) in self.to_entries() {
            section.set(k, v);
        }
        ini.write_to_file(path)
            .map_err(|e| OdooError::internal(format!("cannot write config file {path}: {e}")))
    }

    /// `config.parse_config(args)`: apply `-c`, the config file, then the
    /// remaining command line arguments. Positional arguments are ignored.
    pub fn parse_args(&mut self, args: &[String]) -> OdooResult<()> {
        // The config file comes first: the command line overrides it.
        let mut save_file: Option<String> = None;
        let mut i = 0;
        let mut positional = Vec::new();
        while i < args.len() {
            let arg = &args[i];
            let (name, inline) = match arg.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (arg.clone(), None),
            };
            let name = name.as_str();
            let take_value = |i: &mut usize, inline: Option<String>| -> Option<String> {
                match inline {
                    Some(v) => Some(v),
                    None if *i + 1 < args.len() && !args[*i + 1].starts_with('-') => {
                        *i += 1;
                        Some(args[*i].clone())
                    }
                    None => None,
                }
            };
            match name {
                "-c" | "--config" => {
                    let path = take_value(&mut i, inline).ok_or_else(|| OdooError::internal("--config needs a file path"))?;
                    self.load_file(Path::new(&path))?;
                }
                "-s" | "--save" => {
                    self.save = true;
                    if let Some(p) = inline {
                        save_file = Some(p);
                    }
                }
                "-d" | "--database" | "--db_name" => {
                    let v = take_value(&mut i, inline).ok_or_else(|| OdooError::internal("--database needs a name"))?;
                    let mut names = self.db_name.take().unwrap_or_default();
                    names.extend(split_list(&v));
                    self.db_name = Some(names);
                }
                "-i" | "--init" => {
                    let v = take_value(&mut i, inline).ok_or_else(|| OdooError::internal("--init needs module names"))?;
                    self.init.extend(split_list(&v));
                }
                "-u" | "--update" => {
                    let v = take_value(&mut i, inline).ok_or_else(|| OdooError::internal("--update needs module names"))?;
                    self.update.extend(split_list(&v));
                }
                "--no-http" | "--no-xmlrpc" => self.http_enable = false,
                "--no-gevent" => self.gevent_enable = false,
                "--no-database" | "--no-list-db" => self.list_db = false,
                "--stop-after-init" => self.stop_after_init = true,
                // Printed by the caller (`odoo.cli`).
                "--version" | "-h" | "--help" => {}
                // `--no-<option>` clears it; the remaining options take a value.
                n if n.starts_with("--no-") => {
                    let value = inline.clone().unwrap_or_else(|| "False".to_string());
                    self.set(&n[5..], &value)?;
                }
                n if n.starts_with('-') && n.len() > 1 => {
                    let value = take_value(&mut i, inline).unwrap_or_else(|| "True".to_string());
                    self.set(n.trim_start_matches('-'), &value)?;
                }
                _ => positional.push(arg.clone()),
            }
            i += 1;
        }
        let _ = positional;
        if let Some(path) = save_file {
            self.save_file(&path)?;
        }
        Ok(())
    }

    /// The data directory, defaulting to the platform's per-user data directory.
    pub fn data_dir(&self) -> PathBuf {
        match &self.data_dir {
            Some(d) => PathBuf::from(d),
            None => default_data_dir(),
        }
    }
}

fn config_value_to_string(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "True".to_string() } else { "False".to_string() },
        Value::Str(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Array(a) | Value::Tuple(a) => a
            .iter()
            .map(|x| match x {
                Value::Str(s) => s.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Null => "False".to_string(),
        other => other.to_string(),
    }
}

/// The default data directory (`~/.local/share/Odoo` on Linux, `%APPDATA%\Odoo`
/// on Windows).
pub fn default_data_dir() -> std::path::PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return std::path::PathBuf::from(appdata).join("Odoo");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return std::path::PathBuf::from(home).join(".local").join("share").join("Odoo");
    }
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
}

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
/// configuration.
pub fn parse_config(args: &[String]) -> OdooResult<()> {
    let mut config = (*config()).clone();
    config.parse_args(args)?;
    set_config(config);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_overrides() {
        let mut c = Config::default();
        let args = ["--db-host=localhost", "--db-port", "5433", "-d", "db1", "--database=db2", "--workers", "4", "--no-http"];
            let strs: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        c.parse_args(&strs).unwrap();
        assert_eq!(c.db_host.as_deref(), Some("localhost"));
        assert_eq!(c.db_port, Some(5433));
        assert_eq!(c.db_name, Some(vec!["db1".to_string(), "db2".to_string()]));
        assert_eq!(c.workers, 4);
        assert!(!c.http_enable);
        let roundtrip: Vec<String> = c.to_entries().into_iter().map(|(k, _)| k).collect();
        assert!(roundtrip.contains(&"db_host".to_string()));
    }

    #[test]
    fn unknown_keys_are_kept() {
        let mut c = Config::default();
        assert!(!c.set("something_new", "x").unwrap());
        assert_eq!(c.get("something_new"), Value::from("x"));
        assert!(c.set("smtp_port", "587").unwrap());
        assert_eq!(c.smtp_port, 587);
    }
}
