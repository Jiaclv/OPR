//! Integration tests for the public config/logging surface of the base crate
//! (`odoo::config`, `odoo::logging`, `odoo::netsvc`) — the API the other
//! units build on.

use odoo::config::{
    config, default_data_dir, parse_config, set_config, update_config, Config,
};
use odoo::logging::Logger;
use odoo::netsvc::{init_logger, with_dbname_sync};

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn global_parse_config_flow() {
    let dir = std::env::temp_dir().join(format!("odoo_cfg_it_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let conf = dir.join("it.conf");
    std::fs::write(&conf, "[options]\ndb_maxconn = 55\ndb_host = ithost\n").unwrap();

    parse_config(&args(&[
        "-c", conf.to_string_lossy().as_ref(),
        "--stop-after-init",
        "--log-handler=odoo.it:DEBUG",
        "--test-tags=/it_module",
        "-d", "it-db",
    ]))
    .unwrap();

    let c = config();
    assert!(c.stop_after_init);
    assert!(c.test_enable);
    assert_eq!(c.db_host.as_deref(), Some("ithost"));
    assert_eq!(c.db_maxconn, 55);
    assert_eq!(c.db_name, Some(vec!["it-db".to_string()]));
    assert!(c.log_handler.contains(&"odoo.it:DEBUG".to_string()));

    // update_config / set_config mutate the global snapshot
    update_config(|c| c.db_maxconn = 77);
    assert_eq!(config().db_maxconn, 77);
    set_config(Config::default());
    assert_eq!(config().db_maxconn, 64);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn config_get_set_has_and_save_file() {
    let mut c = Config::default();
    assert!(c.has("db_host"));
    assert!(!c.has("no_such_thing"));
    assert!(c.set("db_host", "h").unwrap());
    assert!(!c.set("no_such_thing", "v").unwrap()); // kept in custom
    assert_eq!(c.get("no_such_thing").to_string(), "v");
    assert_eq!(c.get("db_host").to_string(), "h");

    let dir = std::env::temp_dir().join(format!("odoo_cfg_it2_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("saved.conf");
    c.save_file(path.to_string_lossy().as_ref()).unwrap();
    let mut loaded = Config::default();
    loaded.load_file(&path).unwrap();
    assert_eq!(loaded.db_host.as_deref(), Some("h"));
    assert_eq!(loaded.get("no_such_thing").to_string(), "v");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn parse_args_on_a_fresh_config() {
    let mut c = Config::default();
    c.parse_args(&args(&["--gevent-port", "8073", "--no-database-list"])).unwrap();
    assert_eq!(c.gevent_port, 8073);
    assert!(!c.list_db);
}

#[test]
fn data_dirs_and_filestore() {
    let c = Config::default();
    // default_data_dir / data_dir agree when the option is not overridden
    assert_eq!(c.data_dir(), default_data_dir());
    let fs = c.filestore("demo");
    assert!(fs.starts_with(c.data_dir()));
    assert!(fs.display().to_string().contains("filestore"));
    let _ = c.session_dir();
}

#[test]
fn admin_password_through_the_public_api() {
    update_config(|c| c.set_admin_password("topsecret"));
    let mut c = (*config()).clone();
    assert!(!c.verify_admin_password("wrong"));
    assert!(c.verify_admin_password("topsecret"));
    assert!(c.admin_passwd.starts_with("$pbkdf2-sha512$"));
    set_config(Config::default());
}

#[test]
fn loggers_and_dbname_context() {
    // init_logger is idempotent: only the first call installs the logger.
    let _ = init_logger();
    let logger = Logger::new("odoo.config_it");
    logger.info("integration test message");
    logger.warning("and a warning");
    logger.log(odoo::loglevels::DEBUG, "debug via numeric level");
    let out = with_dbname_sync("mydb", || 7);
    assert_eq!(out, 7);
}
