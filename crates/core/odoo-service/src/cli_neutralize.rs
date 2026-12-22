//! Port of `odoo/cli/neutralize.py` (unit: cli-base).

use odoo::prelude::*;

use crate::cli_command::{ArgSpec, parse_config, parse_known_args};

/// The "--stdout" option of the "Neutralize" OptionGroup (added to the
/// shared config parser in the Python source).
fn neutralize_arg_specs() -> Vec<ArgSpec> {
    vec![ArgSpec::flag(
        "to_stdout",
        None,
        "--stdout",
        "Output the neutralization SQL instead of applying it",
    )]
}

/// The `-d` checks of `Neutralize.run`: the exit code when the database
/// selection is invalid (`sys.exit(1)`), `None` to go on.
fn check_dbnames(dbnames: &[String]) -> Option<i32> {
    if dbnames.is_empty() {
        // _logger.error('Neutralize command needs a database name. Use "-d" argument')
        log::error!("Neutralize command needs a database name. Use \"-d\" argument");
        return Some(1);
    }
    if dbnames.len() > 1 {
        eprintln!("-d/--database/db_name has multiple database, please provide a single one");
        return Some(1);
    }
    None
}

/// The `with odoo.sql_db.db_connect(dbname).cursor() as cursor:` body — the
/// `with` block commits on success and closes either way.
async fn neutralize(dbname: &str, to_stdout: bool) -> OdooResult<()> {
    let connection = odoo::sql_db::db_connect(dbname, false, false)?;
    let cursor = connection.cursor(None).await?;
    let result: OdooResult<()> = async {
        if to_stdout {
            // installed_modules = odoo.modules.neutralize.get_installed_modules(cursor)
            let installed_modules = odoo_modules::neutralize::get_installed_modules(&cursor).await?;
            // queries = odoo.modules.neutralize.get_neutralization_queries(installed_modules)
            // print('BEGIN;')
            // for query in queries: print(query.rstrip(";") + ";")
            // print("COMMIT;")
            println!("BEGIN;");
            for query in odoo_modules::neutralize::get_neutralization_queries(&installed_modules) {
                println!("{};", query?.trim_end_matches(';'));
            }
            println!("COMMIT;");
        } else {
            // odoo.modules.neutralize.neutralize_database(cursor)
            odoo_modules::neutralize::neutralize_database(&cursor).await?;
        }
        Ok(())
    }
    .await;
    if result.is_ok() {
        cursor.commit().await?;
    } else {
        let _ = cursor.rollback().await;
    }
    let _ = cursor.close().await;
    result
}

/// `Neutralize.run(args)`: neutralize a production database for testing: no
/// emails sent, etc.
pub async fn run(args: Vec<String>) -> i32 {
    let specs = neutralize_arg_specs();
    // The --stdout option is not part of the shared config parser; it is
    // pre-parsed here, and `unknown` is args without it.
    let opt = match parse_known_args(&specs, &args) {
        Ok(opt) => opt,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    // opt = odoo.tools.config.parse_config(args, setup_logging=True)
    if let Err(err) = parse_config(&opt.unknown) {
        eprintln!("{err}");
        return 2;
    }

    let dbnames = odoo::config::config().db_name.clone().unwrap_or_default();
    if let Some(code) = check_dbnames(&dbnames) {
        return code;
    }
    let dbname = &dbnames[0];

    let to_stdout = opt.flag("to_stdout");
    if !to_stdout {
        log::info!("Starting {dbname} database neutralization");
    }

    match neutralize(dbname, to_stdout).await {
        Ok(()) => 0,
        // except Exception:
        //     _logger.critical("An error occurred during the neutralization.
        //                       THE DATABASE IS NOT NEUTRALIZED!")
        Err(_err) => {
            log::error!("An error occurred during the neutralization. THE DATABASE IS NOT NEUTRALIZED!");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_selection_checks() {
        assert_eq!(check_dbnames(&[]), Some(1));
        assert_eq!(
            check_dbnames(&["a".to_string(), "b".to_string()]),
            Some(1)
        );
        assert_eq!(check_dbnames(&["base".to_string()]), None);
    }

    #[test]
    fn stdout_option_is_parsed_and_stripped() {
        let specs = neutralize_arg_specs();
        // The pre-parse: --stdout is consumed, the config options pass
        // through in order.
        let opt = parse_known_args(
            &specs,
            &["-d", "base", "--stdout", "--stop-after-init"]
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(opt.flag("to_stdout"));
        assert_eq!(
            opt.unknown,
            vec![
                "-d".to_string(),
                "base".to_string(),
                "--stop-after-init".to_string()
            ]
        );

        let opt = parse_known_args(&specs, &Vec::new()).unwrap();
        assert!(!opt.flag("to_stdout"));
        assert!(opt.unknown.is_empty());
    }
}
