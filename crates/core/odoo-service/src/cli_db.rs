//! Port of `odoo/cli/db.py` (unit: cli-db).
//!
//! The Python `Db` command builds one argparse parser with global options and
//! an `add_subparsers` group (init, load, dump, duplicate, rename, drop). The
//! minimal argparse of [`crate::cli_command`] has no subparser machinery, so
//! the command line is split at the first positional token
//! ([`split_subcommand`]) and each subcommand parses the rest with its own
//! [`ArgSpec`] table. Every database operation goes through
//! `odoo.modules.db` (unit modules-db): those call sites are `todo!()` until
//! the integrator adds the odoo-modules dependency.

use std::path::Path;

// Nothing of the prelude is used by this command; the glob import is the
// file header convention of the port.
#[allow(unused_imports)]
use odoo::prelude::*;

use crate::cli_command::{
    format_help, parse_args, parse_config, parse_known_args, prog_for, ArgSpec, Namespace,
};

/// `_db_exist_error_message`: the `sys.exit` message of [`_exit_if_exists`]
/// (`{db_name}` is substituted here, not by `format`).
const _DB_EXIST_ERROR_MESSAGE: &str = "\
Target database {db_name} exists, aborting.

\tuse `--force` to delete the existing database anyway.";

/// The `description` of the Python `Db` command (`cleandoc(description)`).
const DESCRIPTION: &str = "\
Command-line version of the database manager.

Commands are all filestore-aware.";

/// The subcommands (`subs.add_parser(...)`): the name and the `help=` text
/// shown by the main help and by the invalid-choice error.
const SUBCOMMANDS: &[(&str, &str)] = &[
    ("init", "Create and initialize a database"),
    ("load", "Load a dump file."),
    ("dump", "Create a dump with filestore."),
    ("duplicate", "Duplicate a database including filestore."),
    ("rename", "Rename a database including filestore."),
    ("drop", "Delete a database including filestore"),
];

/// The description of each subparser (`add_parser(description=...)`).
fn subcommand_description(name: &str) -> &'static str {
    match name {
        "init" => "Create an empty database and install the minimum required modules",
        "load" => "Loads a dump file into odoo, dump file can be a URL. If `database` is \
                   provided, uses that as the database name. Otherwise uses the dump file \
                   name without extension.",
        "dump" => "Creates a dump file. The dump is always in zip format (with filestore), \
                   to get pg_dump format, use dump_format argument.",
        _ => "",
    }
}

/// The epilog of the `init` subparser (`init.epilog`, textwrap.dedent'ed).
const INIT_EPILOG: &str = "\nDatabase initialization will install the minimum required modules.\
                           \nTo install more modules, use the `module install` command.\
                           \nFor more info:\
                           \n\n$ odoo-bin module install --help\n";

/// Whether the token is an option, not a value (the rule of the minimal
/// parser's `option_value`: a `-`-prefixed token that is not a number).
fn is_option_like(token: &str) -> bool {
    token.starts_with('-') && token.len() > 1 && token.parse::<f64>().is_err()
}

/// The spec matching one option token (`--db_host`, `--db_port=5432`, `-w`,
/// `-wfoo`): `None` for anything else.
fn option_spec<'a>(specs: &'a [ArgSpec], token: &str) -> Option<&'a ArgSpec> {
    if let Some(long) = token.strip_prefix("--") {
        let name = long.split_once('=').map_or(long, |(name, _)| name);
        let with_dashes = format!("--{name}");
        return specs.iter().find(|spec| spec.long == Some(with_dashes.as_str()));
    }
    if let Some(rest) = token.strip_prefix('-') {
        let short = rest.chars().next()?;
        return specs.iter().find(|spec| spec.short == Some(short));
    }
    None
}

/// Split the command line at the first positional token (the subcommand):
/// the main-parser tokens (`before`), the subcommand name and the tokens the
/// subparser parses (`subargs`). A value option consumes the token that
/// follows it (the subcommand can never be the value of an option).
fn split_subcommand(specs: &[ArgSpec], args: &[String]) -> Option<(Vec<String>, String, Vec<String>)> {
    let mut index = 0usize;
    let mut only_positionals = false;
    while index < args.len() {
        let arg = args[index].as_str();
        if only_positionals || !is_option_like(arg) {
            return Some((args[..index].to_vec(), arg.to_string(), args[index + 1..].to_vec()));
        }
        if arg == "--" {
            only_positionals = true;
            index += 1;
            continue;
        }
        // Does the option consume the next token? `--db_host h` does,
        // `--db_host=h` and the bundled short form `-rfoo` do not.
        let takes_next = match option_spec(specs, arg) {
            Some(spec) if spec.takes_value() => {
                if arg.starts_with("--") {
                    !arg.contains('=')
                } else {
                    arg.chars().skip(1).count() <= 1
                }
            }
            _ => false,
        };
        let next_is_value = args
            .get(index + 1)
            .map_or(false, |next| !is_option_like(next));
        if takes_next && next_is_value {
            index += 2;
            continue;
        }
        index += 1;
    }
    None
}

// ---------------------------------------------------------------------------
// The parsers
// ---------------------------------------------------------------------------

/// The options of `Db.run`'s parser (added to the parser in the Python
/// source; they are forwarded to `config.parse_config`).
fn db_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::opt("config", Some('c'), "--config", ""),
        ArgSpec::opt("data_dir", Some('D'), "--data-dir", ""),
        ArgSpec::opt("addons_path", None, "--addons-path", ""),
        ArgSpec::opt("db_user", Some('r'), "--db_user", ""),
        ArgSpec::opt("db_password", Some('w'), "--db_password", ""),
        ArgSpec::opt("pg_path", None, "--pg_path", ""),
        ArgSpec::opt("db_host", None, "--db_host", ""),
        ArgSpec::opt("db_port", None, "--db_port", ""),
        ArgSpec::opt("db_sslmode", None, "--db_sslmode", ""),
    ]
}

/// The specs of one subcommand (dispatched by name).
fn subcommand_arg_specs(name: &str) -> Vec<ArgSpec> {
    match name {
        "init" => init_arg_specs(),
        "load" => load_arg_specs(),
        "dump" => dump_arg_specs(),
        "duplicate" => duplicate_arg_specs(),
        "rename" => rename_arg_specs(),
        "drop" => drop_arg_specs(),
        _ => Vec::new(),
    }
}

/// The `config.parse_config([...])` arguments of `Db.run`: the values of the
/// main-parser options that were given, mapped back to their flags
/// (`--data-dir` if `k == 'data_dir'` else `--addons-path` if ... else
/// `--{k}`).
fn config_args_from(ns: &Namespace) -> Vec<String> {
    let mut config_args = Vec::new();
    for (dest, flag) in [
        ("config", "--config"),
        ("data_dir", "--data-dir"),
        ("addons_path", "--addons-path"),
        ("db_user", "--db_user"),
        ("db_password", "--db_password"),
        ("pg_path", "--pg_path"),
        ("db_host", "--db_host"),
        ("db_port", "--db_port"),
        ("db_sslmode", "--db_sslmode"),
    ] {
        if let Some(value) = ns.str(dest) {
            config_args.push(flag.to_string());
            config_args.push(value.to_string());
        }
    }
    config_args
}

/// The `format_help` of the `db` parser: the option help, with the
/// subparser placeholder in the usage line and the `subcommands:` section
/// appended.
fn main_help(specs: &[ArgSpec]) -> String {
    let mut help = format_help(specs, &prog_for("db"), DESCRIPTION);
    let choices = SUBCOMMANDS.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(",");
    if let Some(position) = help.find("\n\n") {
        help.insert_str(position, &format!(" {{{choices}}} ..."));
    }
    help.push('\n');
    help.push_str("subcommands:\n");
    for (name, sub_help) in SUBCOMMANDS {
        help.push_str(&format!("  {name:<12}{sub_help}\n"));
    }
    help
}

/// The `format_help` of a subparser (`prog` is the `db` prog + the
/// subcommand name), plus the `init` epilog.
fn subcommand_help(name: &str, specs: &[ArgSpec]) -> String {
    let mut help = format_help(
        specs,
        &format!("{} {}", prog_for("db"), name),
        subcommand_description(name),
    );
    if name == "init" {
        help.push('\n');
        help.push_str(INIT_EPILOG);
    }
    help
}

// ---------------------------------------------------------------------------
// The parsed arguments of each subcommand. The Python subparsers share the
// argparse namespace; here each subcommand gets a small struct (the `load`
// `nargs='?'`/required ordering of the positionals is reconstructed in
// [`parse_load_args`], which the shared `Namespace` cannot express).
// ---------------------------------------------------------------------------

/// The arguments of `db init`.
// The fields are read by the `odoo.modules.db` call sites below (todo until
// the integrator wires modules-db).
#[allow(dead_code)]
#[derive(Debug)]
struct InitArgs {
    database: String,
    with_demo: bool,
    force: bool,
    language: String,
    username: String,
    password: String,
    country: Option<String>,
}

fn init_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::positional("database", "database to create"),
        ArgSpec::flag("with_demo", None, "--with-demo", "install demo data in the new database"),
        ArgSpec::flag("force", None, "--force", "delete database if exists"),
        ArgSpec::opt(
            "language",
            None,
            "--language",
            "default language for the instance, default 'en_US'",
        )
        .with_default("en_US"),
        ArgSpec::opt("username", None, "--username", "admin username, default 'admin'").with_default("admin"),
        ArgSpec::opt("password", None, "--password", "admin password, default 'admin'").with_default("admin"),
        ArgSpec::opt("country", None, "--country", "country to be set on the main company"),
    ]
}

fn parse_init_args(subargs: &[String]) -> OdooResult<InitArgs> {
    let specs = init_arg_specs();
    let ns = parse_args(&specs, subargs)?;
    Ok(InitArgs {
        database: ns.str("database").unwrap_or_default().to_string(),
        with_demo: ns.flag("with_demo"),
        force: ns.flag("force"),
        language: ns.str("language").unwrap_or("en_US").to_string(),
        username: ns.str("username").unwrap_or("admin").to_string(),
        password: ns.str("password").unwrap_or("admin").to_string(),
        country: ns.str("country").map(str::to_string),
    })
}

/// The arguments of `db load`.
// The fields are read by the `odoo.modules.db` call sites below (todo until
// the integrator wires modules-db).
#[allow(dead_code)]
#[derive(Debug)]
struct LoadArgs {
    database: Option<String>,
    dump_file: String,
    force: bool,
    neutralize: bool,
    /// `--move` is `store_const const=False` on the `copy` dest: the flag
    /// clears it.
    copy: bool,
}

fn load_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::flag("force", Some('f'), "--force", "delete `database` database before loading if it exists"),
        ArgSpec::flag("neutralize", Some('n'), "--neutralize", "neutralize the database after restore"),
        ArgSpec::flag(
            "move",
            None,
            "--move",
            "restore as a moved database, keeping its UUID instead of generating a new one",
        ),
        ArgSpec::positional(
            "database",
            "database to create, defaults to dump file's name (without extension)",
        )
        .optional(),
        ArgSpec::positional("dump_file", "zip or pg_dump file to load"),
    ]
}

/// The positional arguments of `load`. argparse gives the *required*
/// `dump_file` its argument first (the `nargs='?'` `database` only gets what
/// is left); the minimal parser fills the declaration order, so a lone value
/// is moved from `database` to `dump_file`.
fn parse_load_args(subargs: &[String]) -> OdooResult<LoadArgs> {
    let specs = load_arg_specs();
    let ns = parse_known_args(&specs, subargs)?;
    // every positional is declared: anything left over is unrecognized
    if !ns.unknown.is_empty() {
        return Err(OdooError::internal(format!(
            "unrecognized arguments: {}",
            ns.unknown.join(" ")
        )));
    }
    let database = ns.str("database").map(str::to_string);
    let dump_file = ns.str("dump_file").map(str::to_string);
    let (database, dump_file) = match (database, dump_file) {
        (None, None) => {
            return Err(OdooError::internal(
                "the following arguments are required: dump_file",
            ))
        }
        (Some(database), None) => (None, database),
        (database, Some(dump_file)) => (database, dump_file),
    };
    Ok(LoadArgs {
        database,
        dump_file,
        force: ns.flag("force"),
        neutralize: ns.flag("neutralize"),
        copy: !ns.flag("move"),
    })
}

/// The arguments of `db dump`.
// The fields are read by the `odoo.modules.db` call sites below (todo until
// the integrator wires modules-db).
#[allow(dead_code)]
#[derive(Debug)]
struct DumpArgs {
    database: String,
    dump_path: String,
    /// `--format`, validated against its `choices=('zip', 'dump')`.
    dump_format: String,
    /// `--no-filestore` is `store_const const=False` on the `filestore` dest.
    filestore: bool,
}

fn dump_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::positional("database", "database to dump"),
        ArgSpec::positional(
            "dump_path",
            "if provided, database is dumped to specified path, otherwise or if `-`, dumped to stdout",
        )
        .optional()
        .with_default("-"),
        ArgSpec::opt(
            "dump_format",
            None,
            "--format",
            "if provided, database is dumped used the specified format, otherwise defaults \
             to `zip`.\nSupported formats are `zip`, `dump` (pg_dump format) ",
        )
        .with_default("zip"),
        ArgSpec::flag(
            "no_filestore",
            None,
            "--no-filestore",
            "if passed, zip database is dumped without filestore (default: false)",
        ),
    ]
}

fn parse_dump_args(subargs: &[String]) -> OdooResult<DumpArgs> {
    let specs = dump_arg_specs();
    let ns = parse_args(&specs, subargs)?;
    let dump_format = ns.str("dump_format").unwrap_or("zip").to_string();
    if dump_format != "zip" && dump_format != "dump" {
        // argparse: invalid choice
        return Err(OdooError::internal(format!(
            "argument --format: invalid choice: '{}' (choose from 'zip', 'dump')",
            dump_format
        )));
    }
    Ok(DumpArgs {
        database: ns.str("database").unwrap_or_default().to_string(),
        dump_path: ns.str("dump_path").unwrap_or("-").to_string(),
        dump_format,
        filestore: !ns.flag("no_filestore"),
    })
}

/// The arguments of `db duplicate` and `db rename`.
// The fields are read by the `odoo.modules.db` call sites below (todo until
// the integrator wires modules-db).
#[allow(dead_code)]
#[derive(Debug)]
struct CopyArgs {
    force: bool,
    neutralize: bool,
    source: String,
    target: String,
}

fn duplicate_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::flag(
            "force",
            Some('f'),
            "--force",
            "delete `target` database before copying if it exists",
        ),
        ArgSpec::flag(
            "neutralize",
            Some('n'),
            "--neutralize",
            "neutralize the target database after duplicate",
        ),
        ArgSpec::positional("source", ""),
        ArgSpec::positional(
            "target",
            "database to copy `source` to, must not exist unless `-f` is specified in which \
             case it will be dropped first",
        ),
    ]
}

fn rename_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::flag(
            "force",
            Some('f'),
            "--force",
            "delete `target` database before renaming if it exists",
        ),
        ArgSpec::positional("source", ""),
        ArgSpec::positional(
            "target",
            "database to rename `source` to, must not exist unless `-f` is specified, in \
             which case it will be dropped first",
        ),
    ]
}

fn parse_copy_args(specs: &[ArgSpec], subargs: &[String], with_neutralize: bool) -> OdooResult<CopyArgs> {
    let ns = parse_args(specs, subargs)?;
    Ok(CopyArgs {
        force: ns.flag("force"),
        neutralize: with_neutralize && ns.flag("neutralize"),
        source: ns.str("source").unwrap_or_default().to_string(),
        target: ns.str("target").unwrap_or_default().to_string(),
    })
}

/// The arguments of `db drop`.
// The fields are read by the `odoo.modules.db` call sites below (todo until
// the integrator wires modules-db).
#[allow(dead_code)]
#[derive(Debug)]
struct DropArgs {
    database: String,
}

fn drop_arg_specs() -> Vec<ArgSpec> {
    vec![ArgSpec::positional("database", "database to delete")]
}

fn parse_drop_args(subargs: &[String]) -> OdooResult<DropArgs> {
    let specs = drop_arg_specs();
    let ns = parse_args(&specs, subargs)?;
    Ok(DropArgs {
        database: ns.str("database").unwrap_or_default().to_string(),
    })
}

// ---------------------------------------------------------------------------
// The subcommand implementations (`Db.init`, `Db.load`, ...). The
// `odoo.modules.db` calls are `todo!()`: unit modules-db owns them, and the
// integrator adds the odoo-modules dependency to odoo-service.
// ---------------------------------------------------------------------------

/// `report_configuration()` (`odoo/cli/server.py`), called by `Db.run` after
/// the configuration parse. Ported by unit cli-base.
fn report_configuration() {
    todo!(
        "TODO(port): db.py:203 uses server.report_configuration (unit cli-base; the \
         integrator replaces this body with crate::cli_server::report_configuration())"
    )
}

/// `_exit_if_exists(db_name, *, drop_instead)`: `Ok(Some(code))` is the
/// `sys.exit` of the Python source (the message on stderr, code 1);
/// `Ok(None)` means "go on".
#[allow(unreachable_code)] // modules.db.exist / modules.db.drop (unit modules-db)
async fn _exit_if_exists(db_name: &str, drop_instead: bool) -> OdooResult<Option<i32>> {
    // the two arguments are read by the modules.db branches below the todo
    let _ = (db_name, drop_instead);
    // if not db.exist(db_name): pass
    let exists: bool = todo!(
        "TODO(port): db.py:27 uses modules.db.exist (unit modules-db; the integrator adds \
         the odoo-modules dependency)"
    );
    if !exists {
        Ok(None)
    } else if drop_instead {
        // db.drop(db_name)
        todo!(
            "TODO(port): db.py:29 uses modules.db.drop (unit modules-db; the integrator \
             adds the odoo-modules dependency)"
        )
    } else {
        // sys.exit(_db_exist_error_message.format(db_name=db_name))
        eprintln!("{}", _DB_EXIST_ERROR_MESSAGE.replace("{db_name}", db_name));
        Ok(Some(1))
    }
}

/// `Db.init(args)`: create an empty database and install the minimum
/// required modules.
#[allow(unreachable_code)] // modules.db.create (unit modules-db)
async fn init(args: &InitArgs) -> OdooResult<i32> {
    if let Some(code) = _exit_if_exists(&args.database, args.force).await? {
        return Ok(code);
    }
    // db.create(db_name=args.database, demo=args.with_demo, lang=args.language,
    //           user_login=args.username, user_password=args.password,
    //           country_code=args.country, phone=None)
    todo!(
        "TODO(port): db.py:209 uses modules.db.create(db_name, demo, lang, user_login, \
         user_password, country_code, phone) (unit modules-db; the integrator adds the \
         odoo-modules dependency)"
    )
}

/// `zipfile.is_zipfile` on a byte buffer: the End Of Central Directory
/// signature (`PK\x05\x06`) is looked for in the last 64KiB, or at offset 0
/// (an empty archive).
fn bytes_are_zipfile(data: &[u8]) -> bool {
    const END_SIGNATURE: &[u8] = b"PK\x05\x06";
    let window_start = data.len().saturating_sub((1 << 16) + 22);
    let window = &data[window_start..];
    if let Some(start) = window.windows(END_SIGNATURE.len()).rposition(|w| w == END_SIGNATURE) {
        // the 22 shared bytes of the EOCD must fit after the signature
        if start + 22 <= window.len() {
            return true;
        }
    }
    data.starts_with(END_SIGNATURE)
}

/// `zipfile.is_zipfile` on a file: only the tail is read.
fn file_is_zipfile(path: &Path) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let filesize = file.seek(SeekFrom::End(0))?;
    let start = filesize.saturating_sub((1 << 16) + 22);
    file.seek(SeekFrom::Start(start))?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    Ok(bytes_are_zipfile(&data))
}

/// `urllib.parse.urlparse(...).scheme`: the lowercase text before the first
/// `:` when it is a scheme (`[a-zA-Z][a-zA-Z0-9+.-]*`); a single letter is a
/// Windows drive, not a scheme.
fn urlparse_scheme(url: &str) -> String {
    let Some((candidate, _)) = url.split_once(':') else {
        return String::new();
    };
    let is_scheme = !candidate.is_empty()
        && candidate.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '.' || c == '-');
    if !is_scheme || candidate.len() == 1 {
        return String::new();
    }
    candidate.to_ascii_lowercase()
}

/// `zipfile.is_zipfile` check of `Db.load`, shared by the URL and the file
/// branch: print the `exit(...)` message and return its exit code.
fn not_a_zipped_dump() -> i32 {
    eprintln!(
        "Not a zipped dump file, use `pg_restore` to restore raw dumps, and `psql` to \
         execute sql dumps or scripts."
    );
    1
}

/// `Db.load(args)`: load a dump file (local path or URL) into a database.
#[allow(unreachable_code)] // modules.db.restore (unit modules-db)
async fn load(args: &LoadArgs) -> OdooResult<i32> {
    // db_name = args.database or Path(args.dump_file).stem
    let db_name = match &args.database {
        Some(database) => database.clone(),
        None => Path::new(&args.dump_file)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| args.dump_file.clone()),
    };
    if let Some(code) = _exit_if_exists(&db_name, args.force).await? {
        return Ok(code);
    }

    // url = urllib.parse.urlparse(args.dump_file); if url.scheme:
    if !urlparse_scheme(&args.dump_file).is_empty() {
        eprint!("Fetching {}...", args.dump_file);
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        let response = client
            .get(&args.dump_file)
            .send()
            .await
            .map_err(|err| OdooError::internal(err.to_string()))?;
        // if not r.ok: exit(f" unable to fetch {args.dump_file}: {r.reason}")
        if !response.status().is_success() {
            let reason = response.status().canonical_reason().unwrap_or("");
            eprintln!(" unable to fetch {}: {}", args.dump_file, reason);
            return Ok(1);
        }
        eprintln!(" done");
        // dump_file = io.BytesIO(r.content)
        let content = response
            .bytes()
            .await
            .map_err(|err| OdooError::internal(err.to_string()))?;
        if !bytes_are_zipfile(&content) {
            return Ok(not_a_zipped_dump());
        }
        // db.restore(db_name, dump_file, copy=args.copy, neutralize_database=args.neutralize)
        todo!(
            "TODO(port): db.py:240 uses modules.db.restore(db_name, dump_file, copy, \
             neutralize_database) (unit modules-db; the integrator adds the odoo-modules \
             dependency). The fetched dump is a byte buffer while \
             odoo-modules::db::restore takes a dump path: write it to a temporary file first."
        )
    } else {
        eprintln!("Restoring {}...", args.dump_file);
        if !file_is_zipfile(Path::new(&args.dump_file))
            .map_err(|err| OdooError::internal(err.to_string()))?
        {
            return Ok(not_a_zipped_dump());
        }
        // db.restore(db_name, dump_file, copy=args.copy, neutralize_database=args.neutralize)
        todo!(
            "TODO(port): db.py:240 uses modules.db.restore(db_name, dump_file, copy, \
             neutralize_database) (unit modules-db; the integrator adds the odoo-modules \
             dependency)"
        )
    }
}

/// `Db.dump(args)`: create a dump with filestore.
#[allow(unreachable_code)] // modules.db.dump (unit modules-db)
async fn dump(args: &DumpArgs) -> OdooResult<i32> {
    if args.dump_path == "-" {
        // db.dump(args.database, sys.stdout.buffer)
        let _stdout = std::io::stdout();
        todo!(
            "TODO(port): db.py:249 uses modules.db.dump(database, sys.stdout.buffer, \
             backup_format='zip', with_filestore=True) (unit modules-db; the integrator \
             adds the odoo-modules dependency)"
        )
    } else {
        // with open(args.dump_path, 'wb') as dump_file:
        //     db.dump(args.database, dump_file, backup_format=args.dump_format,
        //             with_filestore=args.filestore)
        let _dump_file = std::fs::File::create(&args.dump_path)
            .map_err(|err| OdooError::internal(err.to_string()))?;
        todo!(
            "TODO(port): db.py:252 uses modules.db.dump(database, dump_file, \
             backup_format=args.dump_format, with_filestore=args.filestore) (unit \
             modules-db; the integrator adds the odoo-modules dependency)"
        )
    }
}

/// `Db.duplicate(args)`: duplicate a database including filestore.
#[allow(unreachable_code)] // modules.db.duplicate (unit modules-db)
async fn duplicate(args: &CopyArgs) -> OdooResult<i32> {
    if let Some(code) = _exit_if_exists(&args.target, args.force).await? {
        return Ok(code);
    }
    // db.duplicate(args.source, args.target, neutralize_database=args.neutralize)
    todo!(
        "TODO(port): db.py:261 uses modules.db.duplicate(source, target, \
         neutralize_database) (unit modules-db; the integrator adds the odoo-modules \
         dependency)"
    )
}

/// `Db.rename(args)`: rename a database including filestore.
#[allow(unreachable_code)] // modules.db.rename (unit modules-db)
async fn rename(args: &CopyArgs) -> OdooResult<i32> {
    if let Some(code) = _exit_if_exists(&args.target, args.force).await? {
        return Ok(code);
    }
    // db.rename(args.source, args.target)
    todo!(
        "TODO(port): db.py:269 uses modules.db.rename(source, target) (unit modules-db; \
         the integrator adds the odoo-modules dependency)"
    )
}

/// `Db.drop(args)`: delete a database including filestore.
#[allow(unreachable_code)] // modules.db.drop (unit modules-db)
async fn drop(args: &DropArgs) -> OdooResult<i32> {
    // db.drop(args.database)
    let _ = args;
    todo!(
        "TODO(port): db.py:275 uses modules.db.drop(database) (unit modules-db; the \
         integrator adds the odoo-modules dependency)"
    )
}

// ---------------------------------------------------------------------------
// Db.run
// ---------------------------------------------------------------------------

/// The parsed arguments of the subcommand that was selected.
enum SubArgs {
    Init(InitArgs),
    Load(LoadArgs),
    Dump(DumpArgs),
    Duplicate(CopyArgs),
    Rename(CopyArgs),
    Drop(DropArgs),
}

/// `parser.parse_args` of the subcommand part of the command line.
fn parse_sub_args(subcommand: &str, subargs: &[String]) -> OdooResult<SubArgs> {
    match subcommand {
        "init" => parse_init_args(subargs).map(SubArgs::Init),
        "load" => parse_load_args(subargs).map(SubArgs::Load),
        "dump" => parse_dump_args(subargs).map(SubArgs::Dump),
        "duplicate" => parse_copy_args(&duplicate_arg_specs(), subargs, true).map(SubArgs::Duplicate),
        "rename" => parse_copy_args(&rename_arg_specs(), subargs, false).map(SubArgs::Rename),
        "drop" => parse_drop_args(subargs).map(SubArgs::Drop),
        _ => unreachable!("the subcommand choice was validated before"),
    }
}

/// `Db.run(cmdargs)`.
pub async fn run(args: Vec<String>) -> i32 {
    let specs = db_arg_specs();
    let Some((before, subcommand, subargs)) = split_subcommand(&specs, &args) else {
        // `-h` without a subcommand: argparse prints the main help on stdout
        // and exits 0.
        if args.iter().any(|arg| arg == "-h" || arg == "--help") {
            print!("{}", main_help(&specs));
            return 0;
        }
        // The default func: `exit(parser.format_help())` — SystemExit with a
        // message: the help on stderr and exit code 1.
        eprint!("{}", main_help(&specs));
        return 1;
    };

    // `-h` before the subcommand: the help of the main parser (argparse
    // prints it as soon as it consumes the option).
    if before.iter().any(|arg| arg == "-h" || arg == "--help") {
        print!("{}", main_help(&specs));
        return 0;
    }

    // The subcommand choice is validated before its arguments are parsed.
    if !SUBCOMMANDS.iter().any(|(name, _)| *name == subcommand) {
        let choices = SUBCOMMANDS
            .iter()
            .map(|(name, _)| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!("invalid choice: '{subcommand}' (choose from {choices})");
        return 2;
    }

    // `-h` after the subcommand: the help of the subparser.
    let sub_specs = subcommand_arg_specs(&subcommand);
    if subargs.iter().any(|arg| arg == "-h" || arg == "--help") {
        print!("{}", subcommand_help(&subcommand, &sub_specs));
        return 0;
    }

    // parser.parse_args(cmdargs): the global options first (argparse only
    // accepts them before the subcommand), then the subcommand's own.
    let before_ns = match parse_args(&specs, &before) {
        Ok(ns) => ns,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    let sub_args = match parse_sub_args(&subcommand, &subargs) {
        Ok(sub_args) => sub_args,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };

    // config.parse_config([...], setup_logging=True)
    let config_args = config_args_from(&before_ns);
    if let Err(err) = parse_config(&config_args) {
        eprintln!("{err}");
        return 2;
    }

    // report_configuration()
    report_configuration();

    // args.func(args)
    let outcome = match sub_args {
        SubArgs::Init(sub_args) => init(&sub_args).await,
        SubArgs::Load(sub_args) => load(&sub_args).await,
        SubArgs::Dump(sub_args) => dump(&sub_args).await,
        SubArgs::Duplicate(sub_args) => duplicate(&sub_args).await,
        SubArgs::Rename(sub_args) => rename(&sub_args).await,
        SubArgs::Drop(sub_args) => drop(&sub_args).await,
    };
    match outcome {
        Ok(code) => code,
        // Python: an uncaught exception prints the traceback and exits 1; the
        // port prints the error message.
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn subcommand_split() {
        let specs = db_arg_specs();
        // the subcommand is the first positional token
        let (before, sub, subargs) = split_subcommand(&specs, &args(&["init", "mydb", "--with-demo"])).unwrap();
        assert!(before.is_empty());
        assert_eq!(sub, "init");
        assert_eq!(subargs, args(&["mydb", "--with-demo"]));

        // global options before the subcommand; a value option consumes the
        // token that follows it
        let (before, sub, subargs) =
            split_subcommand(&specs, &args(&["--db_host", "h", "-w", "pw", "drop", "mydb"])).unwrap();
        assert_eq!(before, args(&["--db_host", "h", "-w", "pw"]));
        assert_eq!(sub, "drop");
        assert_eq!(subargs, args(&["mydb"]));

        // a bundled value does not consume the next token
        let (before, sub, _) = split_subcommand(&specs, &args(&["-rfoo", "init", "mydb"])).unwrap();
        assert_eq!(before, args(&["-rfoo"]));
        assert_eq!(sub, "init");

        // an inline value does not consume the next token
        let (_, sub, _) = split_subcommand(&specs, &args(&["--db_host=h", "init", "mydb"])).unwrap();
        assert_eq!(sub, "init");

        // no subcommand at all
        assert!(split_subcommand(&specs, &args(&["--db_host", "h", "-w"])).is_none());
    }

    #[test]
    fn init_arguments_and_defaults() {
        let parsed = parse_init_args(&args(&["mydb", "--with-demo", "--language", "fr_FR", "--country", "BE"]))
            .unwrap();
        assert_eq!(parsed.database, "mydb");
        assert!(parsed.with_demo);
        assert!(!parsed.force);
        assert_eq!(parsed.language, "fr_FR");
        assert_eq!(parsed.username, "admin"); // the default
        assert_eq!(parsed.password, "admin");
        assert_eq!(parsed.country.as_deref(), Some("BE"));

        let parsed = parse_init_args(&args(&["mydb"])).unwrap();
        assert_eq!(parsed.language, "en_US");
        assert_eq!(parsed.country, None);

        // the required positional
        let err = parse_init_args(&args(&["--with-demo"])).unwrap_err().to_string();
        assert_eq!(err, "the following arguments are required: database");
    }

    #[test]
    fn load_positionals_follow_argparse_ordering() {
        // a single token goes to the *required* dump_file, not to the
        // nargs='?' database
        let parsed = parse_load_args(&args(&["dump.zip"])).unwrap();
        assert_eq!(parsed.database, None);
        assert_eq!(parsed.dump_file, "dump.zip");

        let parsed = parse_load_args(&args(&["mydb", "dump.zip"])).unwrap();
        assert_eq!(parsed.database.as_deref(), Some("mydb"));
        assert_eq!(parsed.dump_file, "dump.zip");

        // three positional values: unrecognized
        let err = parse_load_args(&args(&["a", "b", "c"])).unwrap_err().to_string();
        assert_eq!(err, "unrecognized arguments: c");

        let err = parse_load_args(&args(&["-f"])).unwrap_err().to_string();
        assert_eq!(err, "the following arguments are required: dump_file");
    }

    #[test]
    fn load_flags_and_copy() {
        // `--move` (dest=copy, const=False): copy is False only when given
        let parsed = parse_load_args(&args(&["-f", "-n", "dump.zip"])).unwrap();
        assert!(parsed.force);
        assert!(parsed.neutralize);
        assert!(parsed.copy);

        let parsed = parse_load_args(&args(&["--move", "dump.zip"])).unwrap();
        assert!(!parsed.copy);
        assert!(!parsed.force);
    }

    #[test]
    fn dump_arguments() {
        let parsed = parse_dump_args(&args(&["mydb"])).unwrap();
        assert_eq!(parsed.database, "mydb");
        assert_eq!(parsed.dump_path, "-"); // the default: stdout
        assert_eq!(parsed.dump_format, "zip");
        assert!(parsed.filestore);

        let parsed = parse_dump_args(&args(&["mydb", "out.zip", "--format", "dump", "--no-filestore"]))
            .unwrap();
        assert_eq!(parsed.dump_path, "out.zip");
        assert_eq!(parsed.dump_format, "dump");
        assert!(!parsed.filestore);

        // the choices of --format
        let err = parse_dump_args(&args(&["mydb", "--format", "sql"]))
            .unwrap_err()
            .to_string();
        assert_eq!(err, "argument --format: invalid choice: 'sql' (choose from 'zip', 'dump')");
    }

    #[test]
    fn duplicate_rename_and_drop_positionals() {
        let parsed =
            parse_copy_args(&duplicate_arg_specs(), &args(&["-f", "src", "tgt"]), true).unwrap();
        assert!(parsed.force);
        assert!(!parsed.neutralize);
        assert_eq!(parsed.source, "src");
        assert_eq!(parsed.target, "tgt");

        let parsed =
            parse_copy_args(&duplicate_arg_specs(), &args(&["-n", "src", "tgt"]), true).unwrap();
        assert!(parsed.neutralize);

        // rename has no --neutralize; parse_args rejects it
        let err = parse_copy_args(
            &rename_arg_specs(),
            &args(&["--neutralize", "src", "tgt"]),
            false,
        )
        .unwrap_err()
        .to_string();
        assert_eq!(err, "unrecognized arguments: --neutralize");

        let err = parse_copy_args(&rename_arg_specs(), &args(&["only_source"]), false)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "the following arguments are required: target");

        let parsed = parse_drop_args(&args(&["mydb"])).unwrap();
        assert_eq!(parsed.database, "mydb");
        let err = parse_drop_args(&args(&[])).unwrap_err().to_string();
        assert_eq!(err, "the following arguments are required: database");
    }

    #[test]
    fn config_args_are_built_from_the_main_options() {
        let specs = db_arg_specs();
        let (before, _, _) =
            split_subcommand(&specs, &args(&["-c", "odoo.conf", "--db_host", "h", "init", "mydb"]))
                .unwrap();
        let ns = parse_args(&specs, &before).unwrap();
        assert_eq!(
            config_args_from(&ns),
            args(&["--config", "odoo.conf", "--db_host", "h"])
        );

        // options that were not given are skipped (Python: `if v is not None`)
        let ns = parse_args(&specs, &args(&[])).unwrap();
        assert!(config_args_from(&ns).is_empty());
    }

    #[test]
    fn run_without_subcommand_prints_help_on_stderr_and_fails() {
        // `exit(parser.format_help())`: SystemExit with a message — code 1
        assert_eq!(futures::executor::block_on(run(Vec::new())), 1);
    }

    #[test]
    fn run_help_flag_exits_zero() {
        assert_eq!(futures::executor::block_on(run(args(&["-h"]))), 0);
        assert_eq!(futures::executor::block_on(run(args(&["--help"]))), 0);
    }

    #[test]
    fn run_rejects_unknown_subcommands_and_bad_arguments() {
        // invalid choice
        assert_eq!(futures::executor::block_on(run(args(&["foo"]))), 2);
        // a missing required positional of the subparser
        assert_eq!(futures::executor::block_on(run(args(&["init"]))), 2);
        assert_eq!(futures::executor::block_on(run(args(&["drop"]))), 2);
        // an unknown global option
        assert_eq!(futures::executor::block_on(run(args(&["--nope", "drop", "mydb"]))), 2);
    }

    #[test]
    fn urlparse_scheme_matches_urllib() {
        assert_eq!(urlparse_scheme("https://host/dump.zip"), "https");
        assert_eq!(urlparse_scheme("HTTP://host/dump.zip"), "http");
        assert_eq!(urlparse_scheme("ftp://host/dump.zip"), "ftp");
        assert_eq!(urlparse_scheme("dump.zip"), "");
        assert_eq!(urlparse_scheme("/path/dump.zip"), "");
        assert_eq!(urlparse_scheme("C:\\dumps\\dump.zip"), ""); // a Windows drive
        assert_eq!(urlparse_scheme("file:///tmp/dump.zip"), "file");
    }

    #[test]
    fn zipfile_detection() {
        // the EOCD signature at the end (an archive with no entries)
        let empty_zip = [b'P', b'K', 5, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(bytes_are_zipfile(&empty_zip));
        assert!(!bytes_are_zipfile(b"PK\x03\x04 not an archive"));
        assert!(!bytes_are_zipfile(b""));

        // a real archive, built with the zip crate like odoo's dumps
        let buffer = std::io::Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(buffer);
        writer
            .start_file("dump.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut writer, b"{}").unwrap();
        let buffer = writer.finish().unwrap();
        assert!(bytes_are_zipfile(&buffer.into_inner()));

        // the file variant reads only the tail
        let root = std::env::temp_dir().join(format!(
            "odoo_cli_db_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("dump.zip");
        let file = std::fs::File::create(&zip_path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file("dump.sql", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut writer, b"SELECT 1;").unwrap();
        writer.finish().unwrap();
        assert!(file_is_zipfile(&zip_path).unwrap());
        std::fs::write(root.join("raw.sql"), "SELECT 1;").unwrap();
        assert!(!file_is_zipfile(&root.join("raw.sql")).unwrap());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn help_contains_the_subcommands() {
        let help = main_help(&db_arg_specs());
        assert!(help.contains("usage: "), "{help}");
        assert!(help.contains("{init,load,dump,duplicate,rename,drop} ..."), "{help}");
        assert!(help.contains("subcommands:"), "{help}");
        assert!(help.contains("init        Create and initialize a database"), "{help}");
        assert!(help.contains("Command-line version of the database manager."), "{help}");

        let init_help = subcommand_help("init", &init_arg_specs());
        assert!(init_help.contains("Create an empty database and install the minimum required modules"), "{init_help}");
        assert!(init_help.contains("Database initialization will install the minimum required modules."), "{init_help}");
    }
}
