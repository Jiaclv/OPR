//! Port of `odoo/tests/test_module_operations.py` (unit: tests-case).
//!
//! Script for testing the install / uninstall / reinstall cycle of Odoo
//! modules. Prefer the 'cycle' subcommand to running this without anything
//! specified (this is the default behaviour).
//!
//! Deviations from the Python (see the status file):
//! - the argparse `__main__` entry of the script is not ported (the port's
//!   commands live in the `odoo` binary, unit cli); [`parse_args`] keeps the
//!   signature and [`TestModuleOperationsArgs`] carries the parser's
//!   namespace;
//! - `test_standalone` receives the `@standalone` registry explicitly
//!   (Python reads the `common.standalone_tests` global — unit tests-common)
//!   and registers the script names alongside the functions (Python reads
//!   `func.__name__` for its logs);
//! - the model calls go through the dynamic calling convention
//!   (`recs.call(...)`).

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_tools::misc::topological_sort;

use crate::suite::BoxFuture;

/// `_logger = logging.getLogger('odoo.tests.test_module_operations')` — the
/// target of the log calls.
const TARGET: &str = "odoo.tests.test_module_operations";

/// `BLACKLIST`
pub const BLACKLIST: [&str; 1] = ["auth_ldap"];
/// `IGNORE`
pub const IGNORE: [&str; 4] = ["hw_", "theme_", "l10n_", "test_"];

/// `INSTALL_BLACKLIST` — deprecated modules (cannot be installed manually
/// through button_install anymore)
pub const INSTALL_BLACKLIST: [&str; 3] =
    ["payment_alipay", "payment_payulatam", "payment_payumoney"];

/// The `unique(func for tag in args.standalone.split(',') for func in
/// standalone_tests[tag])` of `test_standalone` (factored out for
/// testability): the scripts registered under the requested tags, in order,
/// deduplicated by the function like the Python (`unique(func ...)`).
fn _collect_scripts(standalone: &str, standalone_tests: &StandaloneTests) -> Vec<StandaloneScript> {
    odoo_tools::misc::unique_by(
        standalone
            .split(',')
            .flat_map(|tag| standalone_tests.get(tag).cloned().unwrap_or_default()),
        |script| script.1,
    )
    .collect()
}

/// The namespace of the script's `argparse` parser (`parse_args`): the
/// database is required, `func` defaults to `test_cycle` with `reinstall`
/// on. The `--data-dir` / `--skip` / `--resume-at` / `--addons-path` /
/// `uninstall` / `standalone` options carry their values here; which of
/// `test_cycle` / `test_uninstall` / `test_standalone` runs is the caller's
/// choice (the Python parser stores it as `args.func`).
#[derive(Debug, Clone, Default)]
pub struct TestModuleOperationsArgs {
    /// `--database, -d`
    pub database: String,
    /// `--data-dir, -D`
    pub data_dir: Option<String>,
    /// `--skip, -s`: comma-separated list of modules to skip (they will only
    /// be installed)
    pub skip: Option<String>,
    /// `--resume-at, -r`: skip modules (only install) up to the specified
    /// one in topological order
    pub resume_at: Option<String>,
    /// `--addons-path, -p`
    pub addons_path: Option<Vec<String>>,
    /// the `uninstall` subcommand's module list
    pub uninstall: Option<String>,
    /// the `standalone` subcommand's module names or tags
    pub standalone: Option<String>,
    /// `-n, --no-reinstall` — set to `false` by it; the parser's default is
    /// `reinstall=True`
    pub reinstall: bool,
}

impl TestModuleOperationsArgs {
    /// The defaults of the parser for the optional flags
    /// (`parser.set_defaults(func=test_cycle, reinstall=True)`).
    pub fn new(database: impl Into<String>) -> TestModuleOperationsArgs {
        TestModuleOperationsArgs {
            database: database.into(),
            reinstall: true,
            ..Default::default()
        }
    }
}

/// `parse_args()`: the script's argument parsing is `argparse` machinery
/// (mutually exclusive fake commands, subparsers, custom actions); the
/// available crates have no equivalent, and the script entry belongs to the
/// `odoo` binary (unit cli).
pub fn parse_args() -> TestModuleOperationsArgs {
    todo!(
        "TODO(port): test_module_operations.py:59-115 uses argparse (subparsers, \
         UninstallAction/StandaloneAction); no argparse crate is a dependency of this crate"
    )
}

/// `addons_path(value)`: `config._check_addons_path(config.options_index['init'], '-i', value)`
pub fn addons_path(value: &str) -> OdooResult<Vec<String>> {
    let Some(def) = odoo::config::options::find("init") else {
        return Err(OdooError::internal("no 'init' option in the config"));
    };
    odoo::config::options::check_addons_path(def, "-i", value)
}

/// `install(db_name, module_id, module_name)`
pub async fn install(db_name: &str, module_id: i64, module_name: &str) -> OdooResult<()> {
    let env = _environment(db_name).await?;
    let module = env.model("ir.module.module").browse(vec![Id::Db(module_id)]);
    module.call("button_immediate_install", &[], &Object::new()).await?;
    log::info!(target: TARGET, "{module_name} installed");
    Ok(())
}

/// `uninstall(db_name, module_id, module_name)`
pub async fn uninstall(db_name: &str, module_id: i64, module_name: &str) -> OdooResult<()> {
    let env = _environment(db_name).await?;
    let module = env.model("ir.module.module").browse(vec![Id::Db(module_id)]);
    module.call("button_immediate_uninstall", &[], &Object::new()).await?;
    log::info!(target: TARGET, "{module_name} uninstalled");
    Ok(())
}

/// `cycle(db_name, module_id, module_name)`
pub async fn cycle(db_name: &str, module_id: i64, module_name: &str) -> OdooResult<()> {
    install(db_name, module_id, module_name).await?;
    uninstall(db_name, module_id, module_name).await?;
    install(db_name, module_id, module_name).await
}

/// The `with Registry(args.database).cursor() as cr: env = api.Environment(cr,
/// api.SUPERUSER_ID, {})` opening of the script's bodies.
async fn _environment(db_name: &str) -> OdooResult<Environment> {
    let registry = Registry::get_or_new(db_name)?;
    let cr = registry.cursor(false).await?;
    Environment::new(cr, SUPERUSER_ID, Object::new(), false, registry)
}

/// `test_cycle(args)`: test full install/uninstall/reinstall cycle for all
/// modules
pub async fn test_cycle(args: &TestModuleOperationsArgs) -> OdooResult<()> {
    let env = _environment(&args.database).await?;

    let search = env
        .model("ir.module.module")
        .call("search", &[v!([])], &Object::new())
        .await?;
    let Ret::Records(modules) = search else {
        return Err(OdooError::internal("search did not return a recordset"));
    };
    // `modules.search([]).filtered(valid)` — the `valid` closure of the
    // Python, factored into [`valid_module`].
    let mut graph: IndexMap<i64, Vec<i64>> = IndexMap::new();
    let mut names: HashMap<i64, String> = HashMap::new();
    for module in modules.iter() {
        let name = module.get("name").await?;
        let state = module.get("state").await?;
        let Some(name) = name.as_str() else {
            continue;
        };
        let Some(state) = state.as_str() else {
            continue;
        };
        if !valid_module(name, state) {
            continue;
        }
        let module_id = _module_id(&module)?;
        // `module.dependencies_id.depend_id.ids`
        let dependencies = _dependency_ids(&module).await?;
        graph.insert(module_id, dependencies);
        names.insert(module_id, name.to_string());
    }

    // order modules in topological order
    let ordered = topological_sort(&graph);
    let modules_todo: Vec<(i64, String)> = ordered
        .into_iter()
        .map(|module_id| {
            let name = names.get(&module_id).cloned().unwrap_or_default();
            (module_id, name)
        })
        .collect();

    // the `with` block of the Python ends here: the cursor is closed before
    // the (installing) loop runs
    drop(env);

    let mut resume = args.resume_at.clone();
    let skip: HashSet<String> = args
        .skip
        .as_ref()
        .map(|skip| skip.split(',').map(str::to_string).collect())
        .unwrap_or_default();
    for (module_id, module_name) in modules_todo {
        if Some(&module_name) == resume.as_ref() {
            resume = None;
        }

        if resume.is_some() || skip.contains(&module_name) {
            install(&args.database, module_id, &module_name).await?;
        } else {
            cycle(&args.database, module_id, &module_name).await?;
        }
    }
    Ok(())
}

/// The `valid(module)` closure of `test_cycle` (factored out for
/// testability): a module is to cycle when it is not blacklisted, not a
/// deprecated module, not in the ignored prefixes, and not installed or
/// uninstallable.
pub fn valid_module(name: &str, state: &str) -> bool {
    !(
        // module.name in BLACKLIST
        BLACKLIST.contains(&name)
        // module.name in INSTALL_BLACKLIST
        || INSTALL_BLACKLIST.contains(&name)
        // module.name.startswith(IGNORE)
        || IGNORE.iter().any(|prefix| name.starts_with(prefix))
        // module.state in ('installed', 'uninstallable')
        || state == "installed"
        || state == "uninstallable"
    )
}

/// `module.id`
fn _module_id(module: &Records) -> OdooResult<i64> {
    module.ensure_one()?;
    module.id()?.as_i64().ok_or_else(|| {
        OdooError::missing("the module record has no database id yet")
    })
}

/// `module.dependencies_id.depend_id.ids` — the two relational hops of the
/// graph of `test_cycle`.
async fn _dependency_ids(module: &Records) -> OdooResult<Vec<i64>> {
    let dependencies = module.recs("dependencies_id").await?;
    let mapped = dependencies
        .call("mapped", &[Value::from("depend_id")], &Object::new())
        .await?;
    match mapped {
        Ret::Records(records) => Ok(records.int_ids()?),
        Ret::Value(Value::Int(id)) => Ok(vec![id]),
        Ret::Value(values) => Ok(values
            .as_slice()
            .into_iter()
            .flatten()
            .filter_map(Value::to_i64)
            .collect()),
        Ret::None => Ok(Vec::new()),
    }
}

/// `test_uninstall(args)`: tries to uninstall/reinstall one ore more modules
pub async fn test_uninstall(args: &TestModuleOperationsArgs) -> OdooResult<()> {
    let Some(module_names) = args.uninstall.as_ref() else {
        return Ok(());
    };
    for module_name in module_names.split(',') {
        let env = _environment(&args.database).await?;
        let modules = env
            .model("ir.module.module")
            .call(
                "search",
                &[v!([v!(["name", "=", module_name])])],
                &Object::new(),
            )
            .await?;
        let Ret::Records(module) = modules else {
            return Err(OdooError::internal("search did not return a recordset"));
        };
        let module_id = _module_id(&module)?;
        let module_state = module.get("state").await?.to_string();

        if module_state == "installed" {
            drop(env);
            uninstall(&args.database, module_id, module_name).await?;
            if args.reinstall && !INSTALL_BLACKLIST.contains(&module_name) {
                install(&args.database, module_id, module_name).await?;
            }
        } else if !module_state.is_empty() && module_state != "false" {
            // `elif module_state:` — a truthy state
            log::warn!(target: TARGET, "Module {module_name:?} is not installed");
        } else {
            log::warn!(target: TARGET, "Module {module_name:?} does not exist");
        }
    }
    Ok(())
}

/// `@standalone` script: an async function of the environment (Python:
/// `func(env)`).
pub type StandaloneFn = for<'a> fn(&'a Environment) -> BoxFuture<'a, OdooResult<()>>;

/// One registered standalone script: the name (Python reads
/// `func.__name__` for its logs) and the function.
pub type StandaloneScript = (String, StandaloneFn);

/// `common.standalone_tests`: the registry the `@standalone` decorator fills
/// (`common.py`, unit tests-common owns the decorator), keyed by module name
/// or arbitrary tag.
pub type StandaloneTests = HashMap<String, Vec<StandaloneScript>>;

/// `test_standalone(args)`: tries to launch standalone scripts tagged with
/// @post_testing
///
/// `standalone_tests` is the `common.standalone_tests` registry (Python
/// reads the global; the port passes it). The script discovery of the Python
/// (`loader.get_test_modules` per loaded module, which has the side effect of
/// registering the scripts) is the addon `tests()` convention of the port.
// the `todo!()` seam of the faketime check makes the body unreachable for
// now (the same shape as `OdooSuite::run` in tests-core)
#[allow(unreachable_code, unused_variables)]
pub async fn test_standalone(
    database: &str,
    standalone: &str,
    standalone_tests: &StandaloneTests,
) -> OdooResult<()> {
    // `_check_faketime_mode(args.database)` — the function is ported in
    // `odoo-modules` (`db::_check_faketime_mode`) but not exported (it is
    // `pub(crate)` there; see the status file, "For the integrator").
    todo!(
        "TODO(port): test_module_operations.py:184 uses odoo.modules.db._check_faketime_mode — \
         the function exists in odoo-modules::db but is private; make it pub (unit modules-db)"
    );
    #[allow(unreachable_code)]
    {
        let _ = (database, standalone, standalone_tests);
        // `_check_faketime_mode(args.database)` — unit modules-db

        // load the registry once for script discovery
        let _registry = Registry::get_or_new(database)?;
        // (`loader.get_test_modules(module_name)` per loaded module — the
        // ported tests are statically linked and register themselves)

        // fetch and filter scripts to test
        let funcs = _collect_scripts(standalone, standalone_tests);

        let start_time = std::time::Instant::now();
        let total = funcs.len();
        for (index, (name, func)) in funcs.iter().enumerate() {
            let env = _environment(database).await?;
            log::info!(
                target: TARGET,
                "Executing standalone script: {} ({} / {})",
                name,
                index + 1,
                total,
            );
            if let Err(err) = func(&env).await {
                log::error!(target: TARGET, "Standalone script {name} failed: {err}");
            }
        }

        log::info!(
            target: TARGET,
            "{} standalone scripts executed in {:.2}s",
            total,
            start_time.elapsed().as_secs_f64(),
        );
        Ok(())
    }
}

// The `if __name__ == '__main__'` block of the script is not ported: the
// config mutations, `initialize_sys_path`, `init_logger`, the logging
// `dictConfig` and the `ODOO_PROFILE_PRELOAD` profiler are server startup
// concerns owned by the `odoo` binary (unit cli) — see the status file.

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> TestModuleOperationsArgs {
        TestModuleOperationsArgs::new("test_db")
    }

    #[test]
    fn test_valid_module_rules() {
        // the rules of the `valid` closure of test_cycle
        assert!(valid_module("sale_subscription", "uninstalled"));
        // blacklist
        assert!(!valid_module("auth_ldap", "uninstalled"));
        // deprecated install blacklist
        assert!(!valid_module("payment_alipay", "uninstalled"));
        // ignored prefixes
        assert!(!valid_module("hw_printer", "uninstalled"));
        assert!(!valid_module("theme_backend", "uninstalled"));
        assert!(!valid_module("l10n_be", "uninstalled"));
        assert!(!valid_module("test_new_api", "uninstalled"));
        // states
        assert!(!valid_module("sale", "installed"));
        assert!(!valid_module("sale", "uninstallable"));
        assert!(valid_module("sale", "to upgrade"), "only the two states are excluded");
    }

    #[test]
    fn test_args_defaults() {
        let args = args();
        // `parser.set_defaults(func=test_cycle, reinstall=True)`
        assert_eq!(args.database, "test_db");
        assert!(args.reinstall);
        assert_eq!(args.skip, None);
        assert_eq!(args.resume_at, None);
        assert_eq!(args.addons_path, None);
        assert_eq!(args.uninstall, None);
        assert_eq!(args.standalone, None);
    }

    #[test]
    fn test_collect_standalone_scripts() {
        // `unique(func for tag in args.standalone.split(',') for func in
        // standalone_tests[tag])` — order preserved, duplicates removed by
        // the function, missing tags empty
        let script_a: StandaloneFn = |_env| Box::pin(async { Ok(()) });
        let script_b: StandaloneFn = |_env| Box::pin(async { Ok(()) });
        let mut standalone_tests: StandaloneTests = HashMap::new();
        standalone_tests.insert(
            "sale".to_string(),
            vec![
                ("sale_a".to_string(), script_a),
                ("sale_b".to_string(), script_b),
            ],
        );
        standalone_tests.insert(
            "all".to_string(),
            vec![
                ("sale_a".to_string(), script_a),
                ("sale_b".to_string(), script_b),
                ("mail_c".to_string(), script_b),
            ],
        );

        // `mail_c` is the same function as `sale_b`: unique keeps the first
        // occurrence in order
        let collected: Vec<String> = _collect_scripts("sale,all", &standalone_tests)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(collected, ["sale_a", "sale_b"]);

        // a missing tag contributes nothing (the Python defaultdict)
        let collected: Vec<String> = _collect_scripts("sale,not_a_tag", &standalone_tests)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(collected, ["sale_a", "sale_b"]);
    }
}
