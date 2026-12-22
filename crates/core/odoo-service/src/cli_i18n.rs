//! Port of `odoo/cli/i18n.py` (unit: cli-dev).
//!
//! The `I18n` command imports, exports and sets up languages. Its argparse
//! parser is rebuilt with the minimal parser of [`crate::cli_command`]: one
//! subcommand (`import` / `export` / `loadlang`) with its own options, parsed
//! strictly (unknown arguments exit 2). The translation machinery itself
//! (`tools.translate`) is ported by unit modules-translate-io; the calls to it
//! are `todo!()`s in this file.

use std::path::{Path, PathBuf};

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

use odoo_tools::misc::OrderedSet;

use crate::cli_command::{ArgSpec, Namespace, format_help, parse_config, parse_known_args, prog_for};

pub const EXPORT_EXTENSIONS: [&str; 4] = [".po", ".pot", ".tgz", ".csv"];
pub const IMPORT_EXTENSIONS: [&str; 2] = [".po", ".csv"];

/// The epilog shared by the three subparsers (`parser.epilog`).
const EPILOG: &str = "\
Language codes must follow the XPG (POSIX) locale format.
see: https://www.gnu.org/software/libc/manual/html_node/Locale-Names.html

To list available codes, you can search them querying the database:
    $ psql -d <dbname> -c \"SELECT iso_code FROM res_lang ORDER BY iso_code\"

Examples:
    odoo-bin i18n loadlang -l en         # English (U.S.)
    odoo-bin i18n loadlang -l es es_AR   # Spanish (Spain, Argentina)
    odoo-bin i18n loadlang -l sr@latin   # Serbian (Latin)";

/// The options shared by the three subparsers (`-c` and `-d`).
fn common_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::opt("config", Some('c'), "--config", "use a specific configuration file"),
        ArgSpec::opt(
            "db_name",
            Some('d'),
            "--database",
            "database name, connection details will be taken from the config file",
        ),
    ]
}

/// The options of the `import` subparser.
fn import_specs() -> Vec<ArgSpec> {
    let mut specs = common_specs();
    specs.push(ArgSpec::positional(
        "files",
        "files to be imported. Allowed extensions: .po, .csv\n",
    ));
    specs.push(ArgSpec::flag("overwrite", Some('w'), "--overwrite", "overwrite existing terms"));
    specs.push(ArgSpec::opt("language", Some('l'), "--language", "language code"));
    specs
}

/// The options of the `export` subparser.
fn export_specs() -> Vec<ArgSpec> {
    let mut specs = common_specs();
    specs.push(ArgSpec::append(
        "languages",
        Some('l'),
        "--languages",
        "list of language codes, 'pot' for template (default)",
    ));
    specs.push(ArgSpec::positional("modules", "modules to be exported"));
    specs.push(ArgSpec::opt(
        "output",
        Some('o'),
        "--output",
        "output only one file with translations from all provided modules\nallowed extensions: .po, .pot, .tgz, .csv, '-' writes a '.po' file to stdout\nonly one language is allowed when this option is active",
    ));
    specs
}

/// The options of the `loadlang` subparser.
fn loadlang_specs() -> Vec<ArgSpec> {
    let mut specs = common_specs();
    specs.push(ArgSpec::append(
        "languages",
        Some('l'),
        "--languages",
        "List of language codes to install",
    ));
    specs
}

/// The parsed arguments of one of the three subparsers.
#[derive(Debug)]
enum Parsed {
    Import {
        config: Option<String>,
        db_name: Option<String>,
        files: Vec<PathBuf>,
        overwrite: bool,
        language: String,
    },
    Export {
        config: Option<String>,
        db_name: Option<String>,
        languages: Vec<String>,
        modules: Vec<String>,
        output: Option<String>,
    },
    Loadlang {
        config: Option<String>,
        db_name: Option<String>,
        languages: Option<Vec<String>>,
    },
}

/// `getattr(ns, dest)` as an owned optional string.
fn opt_value(ns: &Namespace, dest: &str) -> Option<String> {
    ns.str(dest).map(str::to_string)
}

/// The greedy `nargs='+'` of `--languages`: argparse consumes every following
/// non-option argument for the option; the single-value parser of
/// cli_command gets them back as repeated occurrences (`-l fr en` parses like
/// `-l fr -l en` with an `append` action).
fn expand_nargs_plus(args: &[String], flags: &[&str]) -> Vec<String> {
    let mut expanded = Vec::with_capacity(args.len());
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].clone();
        index += 1;
        let is_flag = flags.iter().any(|flag| arg == *flag);
        expanded.push(arg.clone());
        if is_flag {
            // The values up to the next option all belong to the flag; the
            // first keeps its place, the others get the flag again.
            let mut values = Vec::new();
            while index < args.len() && !args[index].starts_with('-') {
                values.push(args[index].clone());
                index += 1;
            }
            for (position, value) in values.into_iter().enumerate() {
                if position > 0 {
                    expanded.push(arg.clone());
                }
                expanded.push(value);
            }
        }
    }
    expanded
}

/// The extra positional values of a subparser with one `nargs='+'` positional
/// (`files` / `modules`): the parser of cli_command keeps at most one value
/// per positional, the rest lands in `unknown`. An unknown *option* there is
/// an argparse error instead.
fn positional_values(ns: &Namespace, dest: &str) -> Result<Vec<String>, String> {
    let mut values = Vec::new();
    if let Some(first) = ns.str(dest) {
        values.push(first.to_string());
    }
    for extra in &ns.unknown {
        if extra.starts_with('-') {
            return Err(format!("unrecognized arguments: {}", ns.unknown.join(" ")));
        }
        values.push(extra.clone());
    }
    Ok(values)
}

/// `self.parser.parse_args(args=cmdargs)` for the whole i18n parser: the
/// first argument selects the subcommand, the rest goes to its subparser.
fn parse_i18n_args(args: &[String]) -> Result<Parsed, String> {
    let Some((subcommand, rest)) = args.split_first() else {
        return Err("the following arguments are required: subcommand".to_string());
    };
    match subcommand.as_str() {
        "import" => parse_import(rest),
        "export" => parse_export(rest),
        "loadlang" => parse_loadlang(rest),
        other if other.starts_with('-') => Err(format!("unrecognized arguments: {other}")),
        other => Err(format!(
            "argument subcommand: invalid choice: '{other}' (choose from 'import', 'export', 'loadlang')"
        )),
    }
}

/// The `import` subparser: `files` (nargs='+', required), `-w/--overwrite`,
/// `-l/--language` (required).
fn parse_import(rest: &[String]) -> Result<Parsed, String> {
    let specs = import_specs();
    let ns = parse_known_args(&specs, rest).map_err(|err| err.to_string())?;
    let files = positional_values(&ns, "files")?.into_iter().map(PathBuf::from).collect::<Vec<_>>();
    let mut missing = Vec::new();
    if files.is_empty() {
        missing.push("files");
    }
    if !ns.is_present("language") {
        missing.push("-l/--language");
    }
    if !missing.is_empty() {
        return Err(format!("the following arguments are required: {}", missing.join(", ")));
    }
    Ok(Parsed::Import {
        config: opt_value(&ns, "config"),
        db_name: opt_value(&ns, "db_name"),
        overwrite: ns.flag("overwrite"),
        language: ns.str("language").unwrap_or_default().to_string(),
        files,
    })
}

/// The `export` subparser: `-l/--languages` (nargs='+', default `['pot']`),
/// `modules` (nargs='+', required), `-o/--output`.
fn parse_export(rest: &[String]) -> Result<Parsed, String> {
    let rest = expand_nargs_plus(rest, &["-l", "--languages"]);
    let specs = export_specs();
    let ns = parse_known_args(&specs, &rest).map_err(|err| err.to_string())?;
    let languages = ns.list("languages").to_vec();
    let modules = positional_values(&ns, "modules")?;
    if modules.is_empty() {
        return Err("the following arguments are required: modules".to_string());
    }
    Ok(Parsed::Export {
        config: opt_value(&ns, "config"),
        db_name: opt_value(&ns, "db_name"),
        languages,
        modules,
        output: opt_value(&ns, "output"),
    })
}

/// The `loadlang` subparser: `-l/--languages` (nargs='+', optional).
fn parse_loadlang(rest: &[String]) -> Result<Parsed, String> {
    let rest = expand_nargs_plus(rest, &["-l", "--languages"]);
    let specs = loadlang_specs();
    let ns = parse_known_args(&specs, &rest).map_err(|err| err.to_string())?;
    // nargs='+' without a default gives None when the option is absent (the
    // parser's append default is an empty list).
    let given = ns.list("languages");
    let languages = if given.is_empty() { None } else { Some(given.to_vec()) };
    Ok(Parsed::Loadlang {
        config: opt_value(&ns, "config"),
        db_name: opt_value(&ns, "db_name"),
        languages,
    })
}

/// The `-h/--help` handling of argparse: the help of the parser that would
/// parse the command line, printed to stdout (exit 0).
fn help_requested(args: &[String]) -> Option<String> {
    if !args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return None;
    }
    let prog = prog_for("i18n");
    match args.first().map(String::as_str) {
        Some("import") => Some(format!(
            "{}\n{EPILOG}",
            format_help(&import_specs(), &format!("{prog} import"), "Imports provided translation files")
        )),
        Some("export") => Some(format!(
            "{}\n{EPILOG}",
            format_help(
                &export_specs(),
                &format!("{prog} export"),
                "Exports language files into the i18n folder of each module"
            )
        )),
        Some("loadlang") => Some(format!(
            "{}\n{EPILOG}",
            format_help(&loadlang_specs(), &format!("{prog} loadlang"), "Loads languages")
        )),
        _ => Some(top_help(&prog)),
    }
}

/// The top-level help of the i18n parser (usage, subcommands, epilog).
fn top_help(prog: &str) -> String {
    let mut help = format!("usage: {prog} [-h] {{import,export,loadlang}} ...\n\n");
    help.push_str("subcommands:\n");
    for (name, description) in [
        ("import", "Import i18n files"),
        ("export", "Export i18n files"),
        ("loadlang", "Load languages"),
    ] {
        help.push_str(&format!("  {name:<11} {description}\n"));
    }
    help.push_str("\noptions:\n  -h, --help            show this help message and exit\n\n");
    help.push_str(EPILOG);
    help
}

/// `config_args = ['--no-http']` + the `-c`/`-d` options of the subparser.
fn config_args(config: Option<&str>, db_name: Option<&str>) -> Vec<String> {
    let mut config_args = vec!["--no-http".to_string()];
    if let Some(config) = config.filter(|config| !config.is_empty()) {
        config_args.push("-c".to_string());
        config_args.push(config.to_string());
    }
    if let Some(db_name) = db_name.filter(|db_name| !db_name.is_empty()) {
        config_args.push("-d".to_string());
        config_args.push(db_name.to_string());
    }
    config_args
}

/// `path.suffix`: the extension with its leading dot (`''` when there is
/// none), like `pathlib.Path.suffix`.
pub fn suffix(path: &Path) -> String {
    match path.extension() {
        Some(ext) => format!(".{}", ext.to_string_lossy()),
        None => String::new(),
    }
}

/// `_import`'s path validation: `paths = OrderedSet(parsed_args.files)` minus
/// the paths that do not exist or have a foreign extension. Returns the
/// remaining paths (de-duplicated, in order) and the invalid ones.
fn filter_paths(paths: &[PathBuf]) -> (OrderedSet<PathBuf>, Vec<PathBuf>) {
    let mut set = OrderedSet::new(paths.iter().cloned());
    let invalid: Vec<PathBuf> = set
        .iter()
        .filter(|path| !path.exists() || !IMPORT_EXTENSIONS.contains(&suffix(path).as_str()))
        .cloned()
        .collect();
    for path in &invalid {
        set.discard(path);
    }
    (set, invalid)
}

/// The `--output` checks of `_export`: the parser error message (exit 2) when
/// the output file cannot be used, `None` to go on.
fn validate_output(output: &str, languages: &[String], export_pot: bool) -> Option<String> {
    if languages.len() != 1 {
        return Some("When --output is specified, one single --language must be supplied".to_string());
    }
    if output != "-" {
        let path = Path::new(output);
        if !EXPORT_EXTENSIONS.contains(&suffix(path).as_str()) {
            return Some(format!("Extensions allowed for --output are {}", EXPORT_EXTENSIONS.join(", ")));
        }
        if export_pot && suffix(path) == ".csv" {
            return Some("Cannot export template in .csv format, please specify a language.".to_string());
        }
    }
    None
}

/// `I18n.run(cmdargs)`.
pub async fn run(args: Vec<String>) -> i32 {
    match run_i18n(args).await {
        Ok(code) => code,
        // An error the Python source does not catch: the message on stderr,
        // the interpreter exits with 1.
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

async fn run_i18n(args: Vec<String>) -> OdooResult<i32> {
    // argparse answers -h/--help before anything else.
    if let Some(help) = help_requested(&args) {
        print!("{help}");
        return Ok(0);
    }
    // parsed_args = self.parser.parse_args(args=cmdargs)
    let parsed = match parse_i18n_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}");
            return Ok(2);
        }
    };

    let (config, db_name) = match &parsed {
        Parsed::Import { config, db_name, .. }
        | Parsed::Export { config, db_name, .. }
        | Parsed::Loadlang { config, db_name, .. } => (config.as_deref(), db_name.as_deref()),
    };
    // config.parse_config(config_args, setup_logging=True)
    if let Err(err) = parse_config(&config_args(config, db_name)) {
        eprintln!("{err}");
        return Ok(2);
    }

    // db_names = config['db_name']
    let db_names = odoo::config::config().db_name.clone().unwrap_or_default();
    if db_names.is_empty() || db_names.len() > 1 {
        eprintln!("Please provide a single database in the config file");
        return Ok(2);
    }
    // parsed_args.db_name = db_names[0]
    let db_name = db_names[0].as_str();

    match parsed {
        Parsed::Import { files, overwrite, language, .. } => import(db_name, &files, overwrite, &language).await,
        Parsed::Export { languages, modules, output, .. } => export(db_name, &languages, &modules, output.as_deref()).await,
        Parsed::Loadlang { languages, .. } => loadlang(db_name, languages.as_deref()).await,
    }
}

/// `env['res.lang']` / `env['ir.module.module']`: an empty recordset of the
/// model (the base addon models are called dynamically through `Records::call`,
/// as every other RPC caller does).
fn model_of(env: &Environment, model_name: &str) -> OdooResult<Records> {
    env.try_model(model_name)
}

/// The recordset a `search` / `search_fetch` call returned (`Ret::Records`;
/// the ids-list shape is accepted as well).
fn records_of(ret: Ret, model: &Records) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::Value(Value::Array(items)) => {
            let ids = items.iter().map(Id::from_value).collect::<OdooResult<Vec<Id>>>()?;
            Ok(model.browse(ids))
        }
        Ret::Value(value) if value.is_null() => Ok(model.browse(Vec::<Id>::new())),
        _ => Err(OdooError::internal("expected a recordset from the search call")),
    }
}

/// `records.mapped(field)` for a text field: the field value of every record
/// (the recordset helpers live in models_recordset.rs, unit orm-records; the
/// per-record `get` is what that mapped does).
async fn mapped_str(records: &Records, field: &str) -> OdooResult<Vec<String>> {
    let mut values = Vec::with_capacity(records.len());
    for record in records.iter() {
        values.push(record.get(field).await?.to_string());
    }
    Ok(values)
}

/// `records.filtered(func)`: the records matching the (async) predicate, in
/// order â€” same reason as [`mapped_str`].
async fn filtered_records<F, Fut>(records: &Records, mut predicate: F) -> OdooResult<Records>
where
    F: FnMut(Records) -> Fut,
    Fut: std::future::Future<Output = OdooResult<bool>>,
{
    let mut ids = Vec::new();
    for record in records.iter() {
        if predicate(record.clone()).await? {
            ids.push(record.id()?);
        }
    }
    Ok(records.browse(ids))
}

/// `I18n._get_languages(env, language_codes, active_test=True)`: the
/// `res.lang` records for the given codes, warning about the unknown ones and
/// (by default) dropping the languages that are not installed.
///
/// (The warnings list the codes in the order they were given; Python collects
/// them in a `set`, whose iteration order is arbitrary.)
async fn get_languages(env: &Environment, language_codes: &[String], active_test: bool) -> OdooResult<Records> {
    // We want to log invalid parameters
    // Lang = env['res.lang'].with_context(active_test=False)
    let lang = model_of(env, "res.lang")?.with_context(vals! {"active_test": false});
    // languages = Lang.search(Domain.OR([Domain('iso_code', 'in', language_codes),
    //                                    Domain('code', 'in', language_codes)]))
    let codes = || {
        CondValue::from_value(Value::from_vec(
            language_codes.iter().map(|code| Value::from(code.as_str())).collect::<Vec<_>>(),
        ))
    };
    let domain = Domain::or_all([
        Domain::condition("iso_code", "in", codes()),
        Domain::condition("code", "in", codes()),
    ]);
    let mut languages =
        records_of(lang.call("search", &[Value::from_vec(domain.iter_legacy())], &Object::new()).await?, &lang)?;
    // if not_found_language_codes := set(language_codes) - set(languages.mapped("iso_code")):
    let iso_codes = mapped_str(&languages, "iso_code").await?;
    let not_found: Vec<&String> = language_codes.iter().filter(|code| !iso_codes.contains(code)).collect();
    if !not_found.is_empty() {
        let not_found = not_found.iter().map(|code| code.as_str()).collect::<Vec<_>>().join(", ");
        log::warn!("Ignoring not found languages: {not_found}");
    }
    if active_test {
        // if not_installed_languages := languages.filtered(lambda x: not x.active):
        let not_installed = filtered_records(&languages, |record| async move {
            Ok(!record.get("active").await?.is_truthy())
        })
        .await?;
        if !not_installed.is_empty() {
            let iso_codes = mapped_str(&not_installed, "iso_code").await?;
            // languages -= not_installed_languages
            languages = languages.difference(&not_installed)?;
            log::warn!(
                "Ignoring not installed languages: {}\nInstall them running the below command, then run this command again.\n\n$ {} -l {}\n",
                iso_codes.join(", "),
                format!("{} loadlang", prog_for("i18n")),
                iso_codes.join(" "),
            );
        }
    }
    Ok(languages)
}

/// `I18n._import(parsed_args)`: import the given translation files into the
/// database.
async fn import(db_name: &str, files: &[PathBuf], overwrite: bool, language: &str) -> OdooResult<i32> {
    // paths = OrderedSet(parsed_args.files), minus the invalid paths
    let (paths, invalid_paths) = filter_paths(files);
    if !invalid_paths.is_empty() {
        let paths_str = invalid_paths.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join(", ");
        log::warn!("Ignoring invalid paths: {paths_str}");
    }
    if paths.is_empty() {
        // self.import_parser.error("No valid path was provided")
        eprintln!("No valid path was provided");
        return Ok(2);
    }

    // with Registry(parsed_args.db_name).cursor() as cr:
    let registry = Registry::get_or_new(db_name)?;
    let cr = registry.cursor(false).await?;
    let env = Environment::new(cr.clone(), odoo::init::SUPERUSER_ID, Object::new(), true, registry.clone())?;
    // language = self._get_languages(env, [parsed_args.language])
    let language_records = get_languages(&env, &[language.to_string()], true).await?;
    if language_records.is_empty() {
        // self.import_parser.error("No valid language has been provided")
        eprintln!("No valid language has been provided");
        return Ok(2);
    }
    // translation_importer = TranslationImporter(cr)
    // for path in paths:
    //     with path.open("rb") as infile:
    //         translation_importer.load(infile, path.suffix.removeprefix('.'), language.code)
    // translation_importer.save(overwrite=parsed_args.overwrite)
    translation_importer_load_save(&cr, &paths, overwrite, &language_records).await?;
    Ok(0)
}

/// The `TranslationImporter` work of `_import` (i18n.py:167-174): load every
/// file into a `tools.translate.TranslationImporter` and save.
async fn translation_importer_load_save(
    cr: &odoo::sql_db::Cursor,
    paths: &OrderedSet<PathBuf>,
    overwrite: bool,
    language: &Records,
) -> OdooResult<()> {
    // translation_importer = TranslationImporter(cr)
    let mut importer = odoo_modules::translate_io::importer::TranslationImporter::new(cr.clone(), true)?;
    // the language recordset of `_get_languages(env, [parsed_args.language])`
    // holds exactly one record; its `code` is the import language
    let codes = mapped_str(language, "code").await?;
    let code = codes.first().ok_or_else(|| OdooError::internal("no language was given"))?;
    for path in paths.iter() {
        // with path.open("rb") as infile:
        //     translation_importer.load(infile, path.suffix.removeprefix('.'), language.code)
        let content = std::fs::read(path)?;
        let fileformat = path
            .extension()
            .map(|ext| ext.to_string_lossy().to_string())
            .unwrap_or_default();
        let source = odoo_modules::translate_io::TranslationSource::named(path.display().to_string(), content);
        importer.load(source, &fileformat, code, None, None).await?;
    }
    // translation_importer.save(overwrite=parsed_args.overwrite)
    importer.save(overwrite, false).await?;
    Ok(())
}

/// `I18n._export(parsed_args)`: export the translations of the given modules,
/// either into one `--output` file or into the modules' i18n folders.
async fn export(db_name: &str, languages: &[String], modules: &[String], output: Option<&str>) -> OdooResult<i32> {
    // The parser's default: languages = ['pot'] when the option is absent.
    let languages: &[String] = if languages.is_empty() { &["pot".to_string()] } else { languages };
    let export_pot = languages.contains(&"pot".to_string());

    if let Some(output_path) = output {
        // The parser.error checks on --output.
        if let Some(message) = validate_output(output_path, languages, export_pot) {
            eprintln!("{message}");
            return Ok(2);
        }
    }

    // parsed_args.languages.remove('pot')
    let mut languages = languages.to_vec();
    if let Some(position) = languages.iter().position(|lang| lang == "pot") {
        languages.remove(position);
    }

    // with Registry(parsed_args.db_name).cursor(readonly=True) as cr:
    let registry = Registry::get_or_new(db_name)?;
    let cr = registry.cursor(true).await?;
    let env = Environment::new(cr.clone(), odoo::init::SUPERUSER_ID, Object::new(), true, registry.clone())?;

    // We want to log invalid parameters
    // modules = env['ir.module.module'].search_fetch(
    //     [('name', 'in', parsed_args.modules)], ['name', 'state'])
    let model = model_of(&env, "ir.module.module")?;
    let domain = Domain::condition(
        "name",
        "in",
        CondValue::from_value(Value::from_vec(modules.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>())),
    );
    let records = records_of(
        model
            .call(
                "search_fetch",
                &[Value::from_vec(domain.iter_legacy()), v!(["name", "state"])],
                &Object::new(),
            )
            .await?,
        &model,
    )?;
    // if not_found_module_names := set(parsed_args.modules) - set(modules.mapped("name")):
    let found_names = mapped_str(&records, "name").await?;
    let not_found: Vec<&String> = modules.iter().filter(|name| !found_names.contains(name)).collect();
    if !not_found.is_empty() {
        let not_found = not_found.iter().map(|name| name.as_str()).collect::<Vec<_>>().join(", ");
        log::warn!("Ignoring not found modules: {not_found}");
    }
    // if not_installed_modules := modules.filtered(lambda x: x.state != 'installed'):
    let not_installed = filtered_records(&records, |record| async move {
        Ok(record.get("state").await?.to_string() != "installed")
    })
    .await?;
    let records = if not_installed.is_empty() {
        records
    } else {
        let names = mapped_str(&not_installed, "name").await?;
        log::warn!("Ignoring not installed modules: {}", names.join(", "));
        records.difference(&not_installed)?
    };
    if records.is_empty() {
        // self.export_parser.error("No valid module has been provided")
        eprintln!("No valid module has been provided");
        return Ok(2);
    }
    let module_names = mapped_str(&records, "name").await?;

    let language_records = get_languages(&env, &languages, true).await?;
    let languages_count = language_records.len() + usize::from(export_pot);
    if languages_count == 0 {
        // self.export_parser.error("No valid language has been provided")
        eprintln!("No valid language has been provided");
        return Ok(2);
    }

    if let Some(output_path) = output {
        // self._export_file(env, module_names, languages.code, parsed_args.output)
        let codes = mapped_str(&language_records, "code").await?;
        export_file(&env, &module_names, Some(&codes), Path::new(output_path)).await?;
    } else {
        // Po(t) files in the modules' i18n folders
        for module_name in &module_names {
            // i18n_path = Path(get_module_path(module_name), 'i18n')
            let i18n_path = get_module_path(module_name)?.join("i18n");
            if export_pot {
                let path = i18n_path.join(format!("{module_name}.pot"));
                export_file(&env, std::slice::from_ref(module_name), None, &path).await?;
            }
            for language in language_records.iter() {
                let iso_code = language.get("iso_code").await?.to_string();
                let code = language.get("code").await?.to_string();
                let path = i18n_path.join(format!("{iso_code}.po"));
                export_file(&env, std::slice::from_ref(module_name), Some(&[code]), &path).await?;
            }
        }
    }
    Ok(0)
}

/// `odoo.modules.get_module_path(module_name)` (module.py; `Path(get_module_path(module_name), 'i18n')`
/// is built from it): the i18n caller assumes the module exists — a missing
/// path is the `TypeError` Python would raise on `Path(False, 'i18n')`.
fn get_module_path(module_name: &str) -> OdooResult<PathBuf> {
    match odoo_modules::module::get_module_path(module_name, true)? {
        Some(path) => Ok(PathBuf::from(path)),
        None => Err(OdooError::internal(format!(
            "expected str, bytes or os.PathLike object, not bool (get_module_path({}))",
            Value::from(module_name).py_repr(),
        ))),
    }
}

/// `I18n._export_file(env, module_names, lang_code, path)`: export the
/// translations into `path` (or stdout for the `-` path). `lang_code` is the
/// language code(s), `None` for the `.pot` template.
async fn export_file(
    env: &Environment,
    module_names: &[String],
    lang_code: Option<&[String]>,
    path: &Path,
) -> OdooResult<()> {
    let source = if module_names.len() == 1 { module_names[0].as_str() } else { "modules" };
    let destination = if path.as_os_str() == "-" { "stdout".to_string() } else { path.display().to_string() };
    // lang_code or 'pot' â€” an empty language list is falsy in Python too.
    let lang_display = match lang_code {
        Some(codes) if !codes.is_empty() => {
            Value::from_vec(codes.iter().map(|code| Value::from(code.as_str())).collect::<Vec<_>>()).to_string()
        }
        _ => "pot".to_string(),
    };
    log::info!("Exporting {source} ({lang_display}) to {destination}");

    if destination == "stdout" {
        // reader half first (async), the stdout lock only around the write
        let rows = trans_export(lang_code.map(|codes| codes.to_vec()), module_names, env).await?;
        let Some(rows) = rows else {
            log::warn!("No translatable terms were found in {}.", terms_of(module_names));
            return Ok(());
        };
        let mut buffer = std::io::stdout().lock();
        trans_export_write(&rows, &mut buffer, "po", lang_code.map(|codes| codes.to_vec()))?;
        return Ok(());
    }

    // path.parent.mkdir(exist_ok=True)
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // export_format = path.suffix.removeprefix('.') â€” the template exports as po.
    let mut export_format = suffix(path).strip_prefix('.').unwrap_or_default().to_string();
    if export_format == "pot" {
        export_format = "po".to_string();
    }
    let rows = trans_export(lang_code.map(|codes| codes.to_vec()), module_names, env).await?;
    let Some(rows) = rows else {
        log::warn!("No translatable terms were found in {}.", terms_of(module_names));
        return Ok(());
    };
    let mut outfile = std::fs::File::create(path)?;
    trans_export_write(&rows, &mut outfile, &export_format, lang_code.map(|codes| codes.to_vec()))?;
    Ok(())
}

/// The `str(list)` shape Python logs the module names with.
fn terms_of(module_names: &[String]) -> String {
    Value::from_vec(module_names.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>()).to_string()
}

/// `tools.translate.trans_export(lang, modules, buffer, format, env)`
/// (translate.py:1618): the `_export_file` callers pass the language codes of
/// ONE language (`['fr_BE']`) or `None` for the `.pot` template, so the
/// reader/writer take that first code (the `Option` of the port's reader).
///
/// The two halves are split here: the reader is async (database reads) while
/// the writer takes the `&mut dyn Write` buffer, and a `&mut dyn Write` held
/// across an await makes the future non-Send (the command futures are
/// `Send`-bounded). `Ok(None)` is the Python `return False` (nothing
/// translatable); `Ok(Some(rows))` are the rows `TranslationFileWriter`
/// writes.
async fn trans_export(
    lang: Option<Vec<String>>,
    modules: &[String],
    env: &Environment,
) -> OdooResult<Option<Vec<odoo_modules::translate_io::ExportRow>>> {
    // reader = TranslationModuleReader(env.cr, modules=modules, lang=lang)
    let lang = lang.as_ref().and_then(|codes| codes.first()).map(String::as_str);
    let reader = odoo_modules::translate_io::export::TranslationModuleReader::new(
        env.cr().clone(),
        Some(modules),
        lang,
    )
    .await?;
    // if not reader: return False
    if !reader.is_truthy() {
        return Ok(None);
    }
    let rows = reader.rows();
    Ok(Some(rows))
}

/// The `writer = TranslationFileWriter(buffer, fileformat=format, lang=lang);
/// writer.write_rows(reader)` half of `trans_export`.
fn trans_export_write(
    rows: &[odoo_modules::translate_io::ExportRow],
    buffer: &mut dyn std::io::Write,
    format: &str,
    lang: Option<Vec<String>>,
) -> OdooResult<()> {
    let lang = lang.as_ref().and_then(|codes| codes.first()).map(String::as_str);
    let mut writer = odoo_modules::translate_io::TranslationFileWriter::new(buffer, format, lang)?;
    writer.write_rows(rows)?;
    Ok(())
}

/// `tools.translate.load_language(cr, lang)` (translate.py:2415).
async fn load_language(cr: &odoo::sql_db::Cursor, lang: &str) -> OdooResult<()> {
    odoo_modules::translate_io::load_language(cr, lang).await
}

/// `I18n._loadlang(parsed_args)`: load the given languages into the database.
async fn loadlang(db_name: &str, languages: Option<&[String]>) -> OdooResult<i32> {
    // with Registry(parsed_args.db_name).cursor() as cr:
    let registry = Registry::get_or_new(db_name)?;
    let cr = registry.cursor(false).await?;
    let env = Environment::new(cr.clone(), odoo::init::SUPERUSER_ID, Object::new(), true, registry.clone())?;
    let Some(languages) = languages else {
        // `iso_code in None` finds no language: the loop of the Python source
        // does nothing.
        return Ok(0);
    };
    // for language in self._get_languages(env, parsed_args.languages, active_test=False):
    //     load_language(env.cr, language.code)
    for language in get_languages(&env, languages, false).await?.iter() {
        let code = language.get("code").await?.to_string();
        load_language(env.cr(), &code).await?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn temp_dir_unique(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("odoo_cli_i18n_test_{name}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_the_import_subcommand() {
        // odoo-bin i18n import -d base -l fr -w a.po b.po
        let parsed = parse_i18n_args(&args(&["import", "-d", "base", "-l", "fr", "-w", "a.po", "b.po"])).unwrap();
        let Parsed::Import { config, db_name, files, overwrite, language } = parsed else {
            panic!("expected an import")
        };
        assert_eq!(config, None);
        assert_eq!(db_name.as_deref(), Some("base"));
        assert_eq!(files, vec![PathBuf::from("a.po"), PathBuf::from("b.po")]);
        assert!(overwrite);
        assert_eq!(language, "fr");

        // the files may come before the options, too
        let parsed = parse_i18n_args(&args(&["import", "a.po", "-l", "fr"])).unwrap();
        let Parsed::Import { files, .. } = parsed else { panic!("expected an import") };
        assert_eq!(files, vec![PathBuf::from("a.po")]);

        // -l is a single value: the extra non-option goes to files
        let parsed = parse_i18n_args(&args(&["import", "-l", "fr", "a.po", "b.po"])).unwrap();
        let Parsed::Import { files, .. } = parsed else { panic!("expected an import") };
        assert_eq!(files, vec![PathBuf::from("a.po"), PathBuf::from("b.po")]);
    }

    #[test]
    fn import_reports_the_argparse_errors() {
        // no subcommand at all
        let err = parse_i18n_args(&args(&[])).unwrap_err();
        assert_eq!(err, "the following arguments are required: subcommand");

        // an unknown subcommand
        let err = parse_i18n_args(&args(&["wrong"])).unwrap_err();
        assert_eq!(
            err,
            "argument subcommand: invalid choice: 'wrong' (choose from 'import', 'export', 'loadlang')"
        );

        // no file
        let err = parse_i18n_args(&args(&["import", "-l", "fr"])).unwrap_err();
        assert_eq!(err, "the following arguments are required: files");

        // no language
        let err = parse_i18n_args(&args(&["import", "a.po"])).unwrap_err();
        assert_eq!(err, "the following arguments are required: -l/--language");

        // both missing, reported together like argparse does
        let err = parse_i18n_args(&args(&["import"])).unwrap_err();
        assert_eq!(err, "the following arguments are required: files, -l/--language");

        // an unknown option
        let err = parse_i18n_args(&args(&["import", "-l", "fr", "a.po", "--nope"])).unwrap_err();
        assert_eq!(err, "unrecognized arguments: --nope");
    }

    #[test]
    fn parses_the_export_subcommand() {
        // the languages default to ['pot']
        let parsed = parse_i18n_args(&args(&["export", "base"])).unwrap();
        let Parsed::Export { languages, modules, output, .. } = parsed else {
            panic!("expected an export")
        };
        assert!(languages.is_empty()); // default ['pot'], added by export()
        assert_eq!(modules, vec!["base"]);
        assert_eq!(output, None);

        // nargs='+' on -l: the following values are all languages
        let parsed = parse_i18n_args(&args(&["export", "-l", "fr", "en", "-o", "out.po", "base", "sale"])).unwrap();
        let Parsed::Export { languages, modules, output, .. } = parsed else {
            panic!("expected an export")
        };
        assert_eq!(languages, vec!["fr", "en"]);
        assert_eq!(modules, vec!["base", "sale"]);
        assert_eq!(output.as_deref(), Some("out.po"));
    }

    #[test]
    fn parses_the_loadlang_subcommand() {
        let parsed = parse_i18n_args(&args(&["loadlang", "-l", "sr@latin"])).unwrap();
        let Parsed::Loadlang { languages, .. } = parsed else { panic!("expected a loadlang") };
        assert_eq!(languages.as_deref(), Some(&["sr@latin".to_string()][..]));

        // several codes after -l
        let parsed = parse_i18n_args(&args(&["loadlang", "-l", "en", "es_AR"])).unwrap();
        let Parsed::Loadlang { languages, .. } = parsed else { panic!("expected a loadlang") };
        assert_eq!(languages.as_deref(), Some(&["en".to_string(), "es_AR".to_string()][..]));

        // without -l the languages are absent (argparse gives None)
        let parsed = parse_i18n_args(&args(&["loadlang"])).unwrap();
        let Parsed::Loadlang { languages, .. } = parsed else { panic!("expected a loadlang") };
        assert_eq!(languages, None);
    }

    #[test]
    fn suffixes_and_extensions() {
        assert_eq!(suffix(Path::new("a.po")), ".po");
        assert_eq!(suffix(Path::new("dir/a.pot")), ".pot");
        assert_eq!(suffix(Path::new("a")), "");
        assert_eq!(suffix(Path::new(".po")), "");
        assert!(IMPORT_EXTENSIONS.contains(&suffix(Path::new("x.csv")).as_str()));
        assert!(!IMPORT_EXTENSIONS.contains(&suffix(Path::new("x.pot")).as_str()));
        assert!(EXPORT_EXTENSIONS.contains(&suffix(Path::new("x.tgz")).as_str()));
    }

    #[test]
    fn filters_the_import_paths() {
        let root = temp_dir_unique("paths");
        let valid = root.join("valid.po");
        std::fs::write(&valid, "").unwrap();
        let wrong_extension = root.join("wrong.pot");
        std::fs::write(&wrong_extension, "").unwrap();
        let missing = root.join("missing.po");

        let (paths, invalid) = filter_paths(&[valid.clone(), wrong_extension.clone(), missing.clone(), valid.clone()]);
        // the valid path survives once (OrderedSet), the others are reported;
        // the second occurrence of the valid path was de-duplicated away
        assert_eq!(paths.iter().cloned().collect::<Vec<_>>(), vec![valid.clone()]);
        assert_eq!(invalid, vec![wrong_extension, missing]);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn empty_paths_are_a_parser_error() {
        // `if not paths: self.import_parser.error("No valid path was provided")`
        let (paths, _) = filter_paths(&[PathBuf::from("missing.po")]);
        assert!(paths.is_empty());
    }

    #[test]
    fn validates_the_output_option() {
        assert!(validate_output("out.po", &["fr".to_string()], false).is_none());
        assert!(validate_output("-", &["fr".to_string()], true).is_none());

        // two languages with --output
        assert_eq!(
            validate_output("out.po", &["fr".to_string(), "en".to_string()], false).as_deref(),
            Some("When --output is specified, one single --language must be supplied")
        );
        // a foreign extension
        assert_eq!(
            validate_output("out.exe", &["fr".to_string()], false).as_deref(),
            Some("Extensions allowed for --output are .po, .pot, .tgz, .csv")
        );
        // a template in csv
        assert_eq!(
            validate_output("out.csv", &["pot".to_string()], true).as_deref(),
            Some("Cannot export template in .csv format, please specify a language.")
        );
    }

    #[test]
    fn assembles_the_config_arguments() {
        // config_args = ['--no-http'] (+ '-c', config) (+ '-d', db_name)
        assert_eq!(config_args(None, None), vec!["--no-http".to_string()]);
        assert_eq!(
            config_args(Some("odoo.conf"), Some("base")),
            args(&["--no-http", "-c", "odoo.conf", "-d", "base"])
        );
        // an empty string is falsy, like Python's `if parsed_args.config:`
        assert_eq!(config_args(Some(""), Some("")), vec!["--no-http".to_string()]);
    }

    #[test]
    fn help_is_printed_for_dash_h() {
        // odoo-bin i18n -h
        let help = help_requested(&args(&["-h"])).unwrap();
        assert!(help.contains("usage:"), "{help}");
        assert!(help.contains("import"), "{help}");
        assert!(help.contains("Language codes must follow the XPG (POSIX) locale format."), "{help}");

        // odoo-bin i18n export --help
        let help = help_requested(&args(&["export", "--help"])).unwrap();
        assert!(help.contains("Exports language files into the i18n folder of each module"), "{help}");
        assert!(help.contains("-o OUTPUT, --output OUTPUT"), "{help}");

        assert_eq!(help_requested(&args(&["import", "-l", "fr"])), None);
    }

    #[test]
    fn nargs_plus_expands_the_repeated_flags() {
        // `-l fr en -o out.po base` â€” the languages take both values, the rest
        // stays in place
        assert_eq!(
            expand_nargs_plus(&args(&["-l", "fr", "en", "-o", "out.po", "base"]), &["-l", "--languages"]),
            args(&["-l", "fr", "-l", "en", "-o", "out.po", "base"])
        );
        // an inline value is left alone
        assert_eq!(
            expand_nargs_plus(&args(&["--languages=fr", "base"]), &["-l", "--languages"]),
            args(&["--languages=fr", "base"])
        );
    }

    #[test]
    fn languages_are_searched_by_iso_code_or_code() {
        // The domain of _get_languages, as the legacy list the ORM consumes:
        // OR of (iso_code in codes) and (code in codes).
        let codes = vec!["fr".to_string(), "sr@latin".to_string()];
        let domain = Domain::or_all([
            Domain::condition(
                "iso_code",
                "in",
                CondValue::from_value(Value::from_vec(codes.iter().map(|c| Value::from(c.as_str())).collect::<Vec<_>>())),
            ),
            Domain::condition(
                "code",
                "in",
                CondValue::from_value(Value::from_vec(codes.iter().map(|c| Value::from(c.as_str())).collect::<Vec<_>>())),
            ),
        ]);
        let legacy = domain.iter_legacy();
        // '|', ('iso_code', 'in', [...]), ('code', 'in', [...])
        assert_eq!(legacy.len(), 3, "{legacy:?}");
        assert_eq!(legacy[0], Value::from("|"));
        assert_eq!(
            legacy[1],
            Value::from_vec([v!("iso_code"), v!("in"), v!(["fr", "sr@latin"])])
        );
        assert_eq!(
            legacy[2],
            Value::from_vec([v!("code"), v!("in"), v!(["fr", "sr@latin"])])
        );
    }
}
