//! Port of `odoo/cli/module.py` (unit: cli-db).
//!
//! The Python `Module` command builds one argparse parser with a required
//! `add_subparsers` group (install, upgrade, uninstall, force-demo, list);
//! the `-c/-d/-D` and `-n` options belong to each subparser. The minimal
//! argparse of [`crate::cli_command`] has no subparser machinery, so the
//! subcommand is split off the front of the command line and the rest is
//! parsed with the subcommand's own [`ArgSpec`] table. The `ir.module.module`
//! model calls go through the calling convention
//! (`Environment` → `Records::call`); the ones whose methods live in the base
//! addon or in other ORM units are `todo!()` until the integrator wires them.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db::Cursor;

use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

use crate::cli_command::{parse_args, parse_config, parse_known_args, ArgSpec};

/// `MODULE_TO_CHANGE_DOMAIN`.
fn module_to_change_domain() -> Value {
    v!([("state", "in", v!(["to install", "to upgrade", "to remove"]))])
}

/// The subcommands (`subparsers.add_parser(...)`): the name and the `help=`
/// text.
const SUBCOMMANDS: &[(&str, &str)] = &[
    ("install", "Install modules"),
    ("upgrade", "Upgrade modules"),
    ("uninstall", "Uninstall modules"),
    ("force-demo", "Install demo data (force)"),
    ("list", "List modules"),
];

/// The description of each subparser (`add_parser(description=...)`).
fn subcommand_description(name: &str) -> &'static str {
    match name {
        "install" => "Install selected modules",
        "upgrade" => "Upgrade selected modules",
        "uninstall" => "Uninstall selected modules",
        "force-demo" => "Install demonstration data (force)",
        "list" => "List modules",
        _ => "",
    }
}

/// Whether the subcommand takes the `modules` positional and the `-n` flag.
fn takes_modules(name: &str) -> bool {
    matches!(name, "install" | "uninstall" | "upgrade")
}

/// The specs of one subparser: the common `-c/-d/-D` options, then `-n` and
/// the `modules` positional (`nargs='+'`), then `--outdated`.
fn subcommand_arg_specs(name: &str) -> Vec<ArgSpec> {
    let mut specs = vec![
        ArgSpec::opt("config", Some('c'), "--config", "use a specific configuration file"),
        ArgSpec::opt(
            "db_name",
            Some('d'),
            "--database",
            "database name, connection details will be taken from the config file",
        ),
        ArgSpec::opt("data_dir", Some('D'), "--data-dir", "directory where to store Odoo data"),
    ];
    if takes_modules(name) {
        specs.push(ArgSpec::flag("dry_run", Some('n'), "--dry-run", "simulate changes"));
        let modules_help = match name {
            "install" => "names of the modules to be installed. For data modules (.zip), use the path instead",
            "uninstall" => "names of the modules to be uninstalled",
            _ => "name of the modules to be upgraded, use 'base' or 'all' if you want to upgrade everything",
        };
        specs.push(ArgSpec::positional("modules", modules_help));
    }
    if name == "upgrade" {
        specs.push(ArgSpec::flag(
            "outdated",
            None,
            "--outdated",
            "only update modules that have a newer version on disk. If 'all' is used as \
             `modules` argument, this applies to all installed modules.",
        ));
    }
    specs
}

/// The `epilog` of the `install` subparser (`install_parser.epilog`,
/// textwrap.dedent'ed).
const INSTALL_EPILOG: &str = "\nBefore installing modules, an Odoo database needs to be created and initialized\
                              \non your PostgreSQL instance, using the `db init` command:\
                              \n\n$ odoo-bin db init <db_name>\
                              \n\nTo get help on its parameters, see:\
                              \n\n$ odoo-bin db init --help\n";

/// The `format_help` of the `module` parser: only `-h` and the
/// `subcommands:` section (the Python main parser has no other options).
fn main_help() -> String {
    let mut help = crate::cli_command::format_help(&[], &prog_for_module(), "Manage modules, install demo data");
    let choices = SUBCOMMANDS.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(",");
    if let Some(position) = help.find("\n\n") {
        help.insert_str(position, &format!(" [-h] {{{choices}}} ..."));
    }
    // the `-h, --help` line the Python parser shows under `options:`
    if let Some(position) = help.find("options:\n") {
        let after = position + "options:\n".len();
        help.insert_str(
            after,
            "  -h, --help            show this help message and exit\n",
        );
    }
    help.push('\n');
    help.push_str("subcommands:\n");
    for (name, sub_help) in SUBCOMMANDS {
        help.push_str(&format!("  {name:<12}{sub_help}\n"));
    }
    help
}

/// `Command.prog` for the `module` command.
fn prog_for_module() -> String {
    crate::cli_command::prog_for("module")
}

/// The `format_help` of a subparser, plus the `install` epilog.
fn subcommand_help(name: &str, specs: &[ArgSpec]) -> String {
    let mut help = crate::cli_command::format_help(
        specs,
        &format!("{} {}", prog_for_module(), name),
        subcommand_description(name),
    );
    if name == "install" {
        help.push('\n');
        help.push_str(INSTALL_EPILOG);
    }
    help
}

/// The subcommand and the tokens its subparser parses: the Python main parser
/// has no option besides `-h` (handled by the caller), so the first token
/// decides everything.
fn split_subcommand(args: &[String]) -> Option<(String, Vec<String>)> {
    let first = args.first()?;
    if first.starts_with('-') {
        // an unknown option of the main parser: argparse reports the extras
        return None;
    }
    Some((first.clone(), args[1..].to_vec()))
}

/// The `modules` positional (`nargs='+'`): the value the minimal parser put
/// in the dest, then the non-option tokens it did not recognise.
fn positional_rest(ns: &crate::cli_command::Namespace, dest: &str) -> OdooResult<Vec<String>> {
    let mut values = Vec::new();
    if let Some(first) = ns.str(dest) {
        values.push(first.to_string());
    }
    for unknown in &ns.unknown {
        if unknown.starts_with('-') && unknown.len() > 1 && unknown.parse::<f64>().is_err() {
            return Err(OdooError::internal(format!("unrecognized arguments: {unknown}")));
        }
        values.push(unknown.clone());
    }
    if values.is_empty() {
        return Err(OdooError::internal(format!(
            "the following arguments are required: {dest}"
        )));
    }
    Ok(values)
}

/// The `config.parse_config([...])` arguments of `Module.run`:
/// `['--no-http']` plus the `-c/-d/-D` options that were given.
fn config_args_from(ns: &crate::cli_command::Namespace) -> Vec<String> {
    let mut config_args = vec!["--no-http".to_string()];
    if let Some(config) = ns.str("config") {
        config_args.push("-c".to_string());
        config_args.push(config.to_string());
    }
    if let Some(db_name) = ns.str("db_name") {
        config_args.push("-d".to_string());
        config_args.push(db_name.to_string());
    }
    if let Some(data_dir) = ns.str("data_dir") {
        config_args.push("-D".to_string());
        config_args.push(data_dir.to_string());
    }
    config_args
}

// ---------------------------------------------------------------------------
// The environment (`_create_env_context`)
// ---------------------------------------------------------------------------

/// `_create_env_context(db_name)`: `Registry.new(db_name)` (the loading
/// constructor), a cursor and the superuser environment. The Python `with`
/// block commits and closes the cursor at the end ([`Cursor::commit`] then
/// [`Cursor::close`], the `Cursor.__exit__` of the source); the callers run
/// their body between the creation and the exit.
async fn create_env_context(db_name: &str) -> OdooResult<(Arc<Registry>, Cursor, Environment)> {
    let registry = Registry::new(db_name.to_string(), Vec::new(), Vec::new(), Vec::new(), None, 15)?;
    let cr = registry.cursor(false).await?;
    let env = Environment::new(cr.clone(), odoo::init::SUPERUSER_ID, Object::new(), false, Arc::clone(&registry))?;
    Ok((registry, cr, env))
}

/// The `with` block exit (`Cursor.__exit__`): commit on a clean exit, close
/// in any case; a commit error replaces the result, like the Python `finally`.
async fn exit_env_context(cr: &Cursor, result: OdooResult<()>) -> OdooResult<()> {
    let exit = match &result {
        Ok(()) => cr.commit().await,
        Err(_) => Ok(()),
    };
    let _ = cr.close().await;
    exit?;
    result
}

/// The recordset a model method call returned (`Module.search(...)`, ...).
fn ret_recs(ret: Ret) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::Value(value) => Err(OdooError::internal(format!(
            "expected records, got {}",
            value.py_repr()
        ))),
        Ret::None => Err(OdooError::internal("expected records, got None".to_string())),
    }
}

// ---------------------------------------------------------------------------
// The helpers of the Python source
// ---------------------------------------------------------------------------

/// `_get_zip_path(path)`: the resolved path when it is an existing `.zip`
/// file, `None` otherwise.
fn _get_zip_path(path: &str) -> Option<PathBuf> {
    // fullpath = Path(path).resolve() — Path.resolve() keeps going when the
    // path does not exist, canonicalize() does not
    let fullpath = std::fs::canonicalize(path).unwrap_or_else(|_| {
        PathBuf::from(crate::cli_command::abspath(path))
    });
    let is_zip = fullpath.is_file()
        && fullpath
            .extension()
            .map(|ext| ext.to_string_lossy().to_lowercase() == "zip")
            .unwrap_or(false);
    if is_zip {
        Some(fullpath)
    } else {
        None
    }
}

/// `get_module_path(module)` (`odoo/modules/module.py`): truthiness of the
/// path (the Python function returns the path or a falsy value).
fn get_module_path(module: &str) -> bool {
    odoo_modules::module::get_module_path(module, true)
        .map(|path| path.is_some())
        .unwrap_or(false)
}

/// `_get_module_names(module_names)`: get valid module names from disk before
/// starting the Db environment.
fn _get_module_names(module_names: &[String]) -> OdooResult<HashSet<String>> {
    // initialize_sys_path()
    odoo_modules::module::initialize_sys_path();
    // return {module for module in set(module_names)
    //         if get_module_path(module) or self._get_zip_path(module)}
    let mut names = HashSet::new();
    for module in module_names {
        if get_module_path(module) || _get_zip_path(module).is_some() {
            names.insert(module.clone());
        }
    }
    Ok(names)
}

/// `show_modules(modules)`: one line per module
/// (`name source_version target_version repr(state) description`).
async fn show_modules(modules: &Records) -> OdooResult<()> {
    for module in modules.iter() {
        // source_version = module.latest_version or '-'
        let source_version = field_or_dash(&module, "latest_version").await?;
        let target_version = field_or_dash(&module, "installed_version").await?;
        let description = field_or_dash(&module, "shortdesc").await?;
        let name = module.get("name").await?;
        let state = module.get("state").await?;
        // print(module.name, source_version, target_version, repr(module.state), description)
        println!("{} {} {} {} {}", name.to_string(), source_version, target_version, state.py_repr(), description);
    }
    Ok(())
}

/// `module.<field> or '-'`.
async fn field_or_dash(module: &Records, field: &str) -> OdooResult<String> {
    let value = module.get(field).await?;
    Ok(if value.is_truthy() { value.to_string() } else { "-".to_string() })
}

// ---------------------------------------------------------------------------
// The subcommand implementations (`Module._install`, ...)
// ---------------------------------------------------------------------------

/// `Module._install(parsed_args)`.
#[allow(unreachable_code)] // Records.mapped (unit orm-records), _import_zipfile (unit base-ir-model)
async fn _install(parsed_args: &crate::cli_command::Namespace, db_name: &str) -> OdooResult<()> {
    let no_kwargs = Object::new();
    let (_registry, cr, env) = create_env_context(db_name).await?;
    let result = async {
        // valid_module_names = self._get_module_names(parsed_args.modules)
        let valid_module_names = _get_module_names(parsed_args.list("modules"))?;
        // Module = env['ir.module.module']
        let module = env.try_model("ir.module.module")?;
        // Module.update_list()
        module.call("update_list", &[], &no_kwargs).await?;
        // installable_modules = Module.search([('name', 'in', valid_module_names)])
        let names: Vec<Value> = valid_module_names.iter().map(Value::from).collect();
        let domain = v!([("name", "in", names)]);
        let installable_modules =
            ret_recs(module.call("search", &[domain], &no_kwargs).await?)?;

        if parsed_args.flag("dry_run") {
            // _logger.info("Dry-run"); installable_modules.button_install()
            log::info!("Dry-run");
            installable_modules.call("button_install", &[], &no_kwargs).await?;
            // self.show_modules(Module.search(MODULE_TO_CHANGE_DOMAIN))
            let to_change = ret_recs(
                module
                    .call("search", &[module_to_change_domain()], &no_kwargs)
                    .await?,
            )?;
            show_modules(&to_change).await?;
            env.cr().rollback().await?;
        } else if !installable_modules.is_empty() {
            installable_modules
                .call("button_immediate_install", &[], &no_kwargs)
                .await?;
        }

        // non_installable_modules = OrderedSet(
        //     module for module in parsed_args.modules
        //     if module not in set(installable_modules.mapped("name")))
        // — `mapped("name")` is the per-record `name` read of the recordset
        // (the recordset helpers of the port read the field record by record)
        let mut installed_names = HashSet::new();
        for record in installable_modules.iter() {
            installed_names.insert(record.get("name").await?.to_string());
        }
        let mut non_installable_modules = indexmap::IndexSet::new();
        for name in parsed_args.list("modules") {
            if !installed_names.contains(name) {
                non_installable_modules.insert(name.clone());
            }
        }
        // importable_zipfiles = [fullpath for module in non_installable_modules
        //                         if (fullpath := self._get_zip_path(module))]
        let importable_zipfiles: Vec<PathBuf> = non_installable_modules
            .iter()
            .filter_map(|module| _get_zip_path(module))
            .collect();
        if !importable_zipfiles.is_empty() {
            // if 'imported' not in env['ir.module.module']._fields:
            if module.class().fields.contains_key("imported") {
                if parsed_args.flag("dry_run") {
                    // _logger.warning("Dry-run does not support importable zip files")
                    log::warn!("Dry-run does not support importable zip files");
                } else {
                    // for importable_zipfile in importable_zipfiles:
                    //     env['ir.module.module']._import_zipfile(importable_zipfile)
                    for importable_zipfile in &importable_zipfiles {
                        module
                            .call(
                                "_import_zipfile",
                                &[Value::from(importable_zipfile.to_string_lossy().to_string())],
                                &no_kwargs,
                            )
                            .await?;
                    }
                }
            } else {
                // _logger.warning("Cannot import data modules unless the
                //                  `base_import_module` module is installed")
                log::warn!(
                    "Cannot import data modules unless the `base_import_module` module is installed"
                );
            }
        }
        Ok(())
    }
    .await;
    exit_env_context(&cr, result).await?;
    Ok(())
}

/// `Module._upgrade(parsed_args)`.
#[allow(unreachable_code)] // Records.filtered (unit orm-records)
async fn _upgrade(parsed_args: &crate::cli_command::Namespace, db_name: &str) -> OdooResult<()> {
    let no_kwargs = Object::new();
    let (_registry, cr, env) = create_env_context(db_name).await?;
    let result = async {
        let module = env.try_model("ir.module.module")?;
        module.call("update_list", &[], &no_kwargs).await?;
        // if 'all' in parsed_args.modules:
        //     upgradable_modules = Module.search([('state', '=', 'installed')])
        // else:
        //     valid_module_names = self._get_module_names(parsed_args.modules)
        //     upgradable_modules = Module.search([('name', 'in', valid_module_names)])
        let upgradable_modules = if parsed_args.list("modules").iter().any(|m| m == "all") {
            ret_recs(
                module
                    .call(
                        "search",
                        &[v!([("state", "=", "installed")])],
                        &no_kwargs,
                    )
                    .await?,
            )?
        } else {
            let valid_module_names = _get_module_names(parsed_args.list("modules"))?;
            let names: Vec<Value> = valid_module_names.iter().map(Value::from).collect();
            ret_recs(module.call("search", &[v!([("name", "in", names)])], &no_kwargs).await?)?
        };
        // if parsed_args.outdated:
        //     upgradable_modules = upgradable_modules.filtered(
        //         lambda x: parse_version(x.installed_version) > parse_version(x.latest_version))
        // — the `filtered` predicate is the per-record field read + the
        // version comparison (`odoo::parse_version`, the port of
        // tools.parse_version)
        let upgradable_modules = if parsed_args.flag("outdated") {
            let mut outdated = Vec::new();
            for record in upgradable_modules.iter() {
                let installed = record.get("installed_version").await?.to_string();
                let latest = record.get("latest_version").await?.to_string();
                if odoo::parse_version::parse_version(&installed) > odoo::parse_version::parse_version(&latest) {
                    outdated.push(record.id()?);
                }
            }
            upgradable_modules.browse(outdated)
        } else {
            upgradable_modules
        };
        if parsed_args.flag("dry_run") {
            // _logger.info("Dry-run"); upgradable_modules.button_upgrade()
            log::info!("Dry-run");
            upgradable_modules.call("button_upgrade", &[], &no_kwargs).await?;
            let to_change = ret_recs(
                module
                    .call("search", &[module_to_change_domain()], &no_kwargs)
                    .await?,
            )?;
            show_modules(&to_change).await?;
            env.cr().rollback().await?;
        } else if !upgradable_modules.is_empty() {
            upgradable_modules
                .call("button_immediate_upgrade", &[], &no_kwargs)
                .await?;
        }
        Ok(())
    }
    .await;
    exit_env_context(&cr, result).await?;
    Ok(())
}

/// `Module._uninstall(parsed_args)`.
async fn _uninstall(parsed_args: &crate::cli_command::Namespace, db_name: &str) -> OdooResult<()> {
    let no_kwargs = Object::new();
    let (_registry, cr, env) = create_env_context(db_name).await?;
    let result = async {
        let module = env.try_model("ir.module.module")?;
        // if modules := Module.search([('name', 'in', parsed_args.modules)]):
        let module_names: Vec<Value> = parsed_args.list("modules").iter().map(Value::from).collect();
        let modules = ret_recs(
            module
                .call("search", &[v!([("name", "in", module_names)])], &no_kwargs)
                .await?,
        )?;
        if !modules.is_empty() {
            module.call("update_list", &[], &no_kwargs).await?;
            if parsed_args.flag("dry_run") {
                // _logger.info("Dry-run"); modules.button_uninstall()
                log::info!("Dry-run");
                modules.call("button_uninstall", &[], &no_kwargs).await?;
                let to_change = ret_recs(
                    module
                        .call("search", &[module_to_change_domain()], &no_kwargs)
                        .await?,
                )?;
                show_modules(&to_change).await?;
                env.cr().rollback().await?;
            } else {
                modules
                    .call("button_immediate_uninstall", &[], &no_kwargs)
                    .await?;
            }
        }
        Ok(())
    }
    .await;
    exit_env_context(&cr, result).await?;
    Ok(())
}

/// `Module._force_demo(parsed_args)`.
async fn _force_demo(db_name: &str) -> OdooResult<()> {
    let (_registry, cr, env) = create_env_context(db_name).await?;
    // force_demo(env) — driven to completion in place: the loading's convert
    // machinery is not Send (see `cli_command::block_on_modules`)
    let result = crate::cli_command::block_on_modules(odoo_modules::loading::force_demo(&env));
    exit_env_context(&cr, result).await
}

/// `Module._list_modules(parsed_args)`.
async fn _list_modules(db_name: &str) -> OdooResult<()> {
    let no_kwargs = Object::new();
    let (_registry, cr, env) = create_env_context(db_name).await?;
    let result = async {
        let module = env.try_model("ir.module.module")?;
        // _logger.info("Listing modules")
        log::info!("Listing modules");
        // self.show_modules(Module.search([('state', '=', 'installed')]))
        let installed = ret_recs(
            module
                .call("search", &[v!([("state", "=", "installed")])], &no_kwargs)
                .await?,
        )?;
        show_modules(&installed).await?;
        // if modules := Module.search(MODULE_TO_CHANGE_DOMAIN):
        let to_change = ret_recs(
            module
                .call("search", &[module_to_change_domain()], &no_kwargs)
                .await?,
        )?;
        if !to_change.is_empty() {
            show_modules(&to_change).await?;
        }
        Ok(())
    }
    .await;
    exit_env_context(&cr, result).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Module.run
// ---------------------------------------------------------------------------

/// `Module.run(cmdargs)`.
pub async fn run(cmdargs: Vec<String>) -> i32 {
    // `-h` as the first token: argparse consumes it with the main parser,
    // before the subcommand is even chosen.
    if cmdargs.first().map(|arg| arg == "-h" || arg == "--help").unwrap_or(false) {
        print!("{}", main_help());
        return 0;
    }
    let Some((subcommand, subargs)) = split_subcommand(&cmdargs) else {
        // `module -n install ...`: the option is an extra of the main parser
        let extras = cmdargs.join(" ");
        eprintln!("unrecognized arguments: {extras}");
        return 2;
    };
    let Some((_, _)) = SUBCOMMANDS.iter().find(|(name, _)| *name == subcommand) else {
        let choices = SUBCOMMANDS
            .iter()
            .map(|(name, _)| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!("invalid choice: '{subcommand}' (choose from {choices})");
        return 2;
    };

    // `-h` after the subcommand: the help of the subparser
    let specs = subcommand_arg_specs(&subcommand);
    if subargs.iter().any(|arg| arg == "-h" || arg == "--help") {
        print!("{}", subcommand_help(&subcommand, &specs));
        return 0;
    }

    // parsed_args = self.parser.parse_args(args=cmdargs). The subcommands
    // with the `modules` positional (`nargs='+'`) keep the extra positional
    // tokens instead of rejecting them; the others are strict.
    let parsed = if takes_modules(&subcommand) {
        parse_known_args(&specs, &subargs)
    } else {
        parse_args(&specs, &subargs)
    };
    let parsed_args = match parsed {
        Ok(ns) => ns,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    // the `modules` positional is `nargs='+'`
    let _modules = if takes_modules(&subcommand) {
        match positional_rest(&parsed_args, "modules") {
            Ok(modules) => modules,
            Err(err) => {
                eprintln!("{err}");
                return 2;
            }
        }
    } else {
        Vec::new()
    };

    // config.parse_config(config_args, setup_logging=True)
    let config_args = config_args_from(&parsed_args);
    if let Err(err) = parse_config(&config_args) {
        eprintln!("{err}");
        return 2;
    }

    // db_names = config['db_name']
    // if not db_names or len(db_names) > 1: self.parser.error(...)
    let db_names = odoo::config::config().db_name.clone().unwrap_or_default();
    if db_names.is_empty() || db_names.len() > 1 {
        eprintln!("Please provide a single database in the config file");
        return 2;
    }
    let db_name = db_names[0].as_str();

    // parsed_args.func(parsed_args)
    let outcome = match subcommand.as_str() {
        "install" => _install(&parsed_args, db_name).await.map(|_| 0),
        "upgrade" => _upgrade(&parsed_args, db_name).await.map(|_| 0),
        "uninstall" => _uninstall(&parsed_args, db_name).await.map(|_| 0),
        "force-demo" => _force_demo(db_name).await.map(|_| 0),
        "list" => _list_modules(db_name).await.map(|_| 0),
        _ => unreachable!("the subcommand choice was validated above"),
    };
    match outcome {
        Ok(code) => code,
        // Python: an uncaught exception prints the traceback and exits 1
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_command::Namespace;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn parse(specs: &[ArgSpec], subargs: &[&str]) -> Namespace {
        parse_args(specs, &args(subargs)).unwrap()
    }

    #[test]
    fn install_arguments_and_modules_list() {
        let specs = subcommand_arg_specs("install");
        // the `modules` positional is `nargs='+'`: parse_known_args keeps the
        // extra positional tokens (in `unknown`, in order)
        let ns = parse_known_args(&specs, &args(&["-d", "mydb", "-n", "m1", "m2", "m3"])).unwrap();
        assert_eq!(ns.str("db_name"), Some("mydb"));
        assert!(ns.flag("dry_run"));
        assert_eq!(ns.str("config"), None);
        assert_eq!(positional_rest(&ns, "modules").unwrap(), ["m1", "m2", "m3"]);

        // `force-demo` and `list` have no modules positional and no `-n`
        let specs = subcommand_arg_specs("list");
        let ns = parse(&specs, &["-d", "mydb"]);
        assert_eq!(positional_rest(&ns, "modules").unwrap_err().to_string(), "the following arguments are required: modules");

        // an unknown option mixed in the modules list
        let specs = subcommand_arg_specs("install");
        let ns = parse_known_args(&specs, &args(&["m1", "--nope", "m2"])).unwrap();
        let err = positional_rest(&ns, "modules").unwrap_err().to_string();
        assert_eq!(err, "unrecognized arguments: --nope");

        // no module at all
        let ns = parse_known_args(&specs, &args(&["-d", "mydb"])).unwrap();
        let err = positional_rest(&ns, "modules").unwrap_err().to_string();
        assert_eq!(err, "the following arguments are required: modules");
    }

    #[test]
    fn upgrade_has_the_outdated_flag() {
        let specs = subcommand_arg_specs("upgrade");
        let ns = parse(&specs, &["--outdated", "m1"]);
        assert!(ns.flag("outdated"));

        // install has no --outdated
        let specs = subcommand_arg_specs("install");
        let err = parse_args(&specs, &args(&["--outdated", "m1"])).unwrap_err().to_string();
        assert_eq!(err, "unrecognized arguments: --outdated");
    }

    #[test]
    fn config_args_are_no_http_plus_the_given_options() {
        let specs = subcommand_arg_specs("install");
        let ns = parse(&specs, &["-c", "odoo.conf", "-d", "mydb", "-D", "data", "m1"]);
        assert_eq!(
            config_args_from(&ns),
            args(&["--no-http", "-c", "odoo.conf", "-d", "mydb", "-D", "data"])
        );

        let ns = parse(&specs, &["m1"]);
        assert_eq!(config_args_from(&ns), args(&["--no-http"]));
    }

    #[test]
    fn zip_path_detection() {
        let root = std::env::temp_dir().join(format!(
            "odoo_cli_module_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("data_module.ZIP");
        std::fs::write(&zip_path, b"not really a zip").unwrap();
        // _get_zip_path only checks the extension and that the file exists
        assert_eq!(_get_zip_path(zip_path.to_string_lossy().as_ref()), Some(std::fs::canonicalize(&zip_path).unwrap()));
        assert_eq!(_get_zip_path(root.join("module").to_string_lossy().as_ref()), None);
        assert_eq!(_get_zip_path(root.join("missing.zip").to_string_lossy().as_ref()), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn subcommand_split() {
        // the first token is the subcommand, the rest goes to the subparser
        let (sub, rest) = split_subcommand(&args(&["install", "-d", "mydb", "m1"])).unwrap();
        assert_eq!(sub, "install");
        assert_eq!(rest, args(&["-d", "mydb", "m1"]));

        // an option first: argparse has no main-parser option besides -h
        assert!(split_subcommand(&args(&["-d", "mydb", "install"])).is_none());

        // `module -h install`: argparse consumes -h with the main parser
        // first (run() prints the main help); the split sees no subcommand
        assert!(split_subcommand(&args(&["-h", "install"])).is_none());
    }

    #[test]
    fn run_without_subcommand_fails() {
        // required=True: argparse exits 2
        assert_eq!(futures::executor::block_on(run(Vec::new())), 2);
        assert_eq!(futures::executor::block_on(run(args(&["-d", "mydb", "install", "m1"]))), 2);
        // an unknown subcommand
        assert_eq!(futures::executor::block_on(run(args(&["frobnicate"]))), 2);
    }

    #[test]
    fn run_help_exits_zero() {
        assert_eq!(futures::executor::block_on(run(args(&["-h"]))), 0);
        assert_eq!(futures::executor::block_on(run(args(&["install", "-h"]))), 0);
    }

    #[test]
    fn run_needs_a_single_database() {
        // without -d and without a config file, db_name is empty: parser.error
        assert_eq!(futures::executor::block_on(run(args(&["list"]))), 2);
        // with several databases in db_name (comma separated), same error
        assert_eq!(
            futures::executor::block_on(run(args(&["list", "-d", "one,two"]))),
            2
        );
    }

    #[test]
    fn main_help_lists_the_subcommands() {
        let help = main_help();
        assert!(help.contains("usage: "), "{help}");
        assert!(help.contains("{install,upgrade,uninstall,force-demo,list} ..."), "{help}");
        assert!(help.contains("Manage modules, install demo data"), "{help}");
        assert!(help.contains("subcommands:"), "{help}");
        assert!(help.contains("force-demo  Install demo data (force)"), "{help}");

        let install_help = subcommand_help("install", &subcommand_arg_specs("install"));
        assert!(install_help.contains("Install selected modules"), "{install_help}");
        assert!(install_help.contains("Before installing modules, an Odoo database needs to be created"), "{install_help}");
        // the positional is rendered by its dest (argparse uses the metavar
        // `MODULE`; the minimal help does not)
        assert!(install_help.contains("modules"), "{install_help}");
    }
}
