//! Port of `odoo/cli/duplicate.py` (unit: cli-base).

use std::sync::Arc;

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo_orm::environments::Environment;

use crate::cli_command::{ArgSpec, parse_config, parse_known_args};

pub const DEFAULT_FACTOR: &str = "10000";
pub const DEFAULT_SEPARATOR: &str = "_";
pub const DEFAULT_MODELS: &str =
    "res.partner,product.template,account.move,sale.order,crm.lead,stock.picking,project.task";

/// The options of the "Duplicate Configuration" OptionGroup (added to the
/// shared config parser in the Python source).
fn duplicate_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::opt(
            "factors",
            None,
            "--factors",
            "Comma separated list of factors for each model, or just a single factor.\
             (Ex: a factor of 3 means the given model will be copied 3 times, reaching 4x it's original size)\
             The last factor is propagated to the remaining models without a factor.",
        )
        .with_default(DEFAULT_FACTOR),
        ArgSpec::opt("models_to_populate", None, "--models", "Comma separated list of models")
            .with_default(DEFAULT_MODELS),
        ArgSpec::opt("separator", None, "--sep", "Single character separator for char/text fields.")
            .with_default(DEFAULT_SEPARATOR),
    ]
}

/// `ord(opt.separator)`: the code point of a single-character string
/// (`ord` raises `TypeError` on anything else).
fn single_char_code(separator: &str) -> Option<i64> {
    let mut chars = separator.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(first as i64)
}

/// `opt_factors` and the `model_factors` dict of `Duplicate.run`: parse
/// `--factors`/`--models` (a comma separated list of models, the last factor
/// is propagated to the remaining models without one).
fn model_factors(models_to_populate: &str, factors: &str) -> OdooResult<IndexMap<String, i64>> {
    // opt_factors = [int(f) for f in opt.factors.split(',')]
    let mut opt_factors = Vec::new();
    for factor in factors.split(',') {
        match factor.trim().parse::<i64>() {
            Ok(factor) => opt_factors.push(factor),
            Err(_) => {
                return Err(OdooError::internal(format!(
                    "invalid literal for int() with base 10: '{factor}'"
                )));
            }
        }
    }
    // deduplicate models if necessary, and keep the last corresponding
    // factor for each model
    let mut model_factors = IndexMap::new();
    for (index, model_name) in models_to_populate.split(',').enumerate() {
        let factor = if index < opt_factors.len() {
            opt_factors[index]
        } else {
            opt_factors.last().copied().unwrap_or_default()
        };
        model_factors.insert(model_name.to_string(), factor);
    }
    Ok(model_factors)
}

/// `Duplicate.duplicate(env, modelname_factors, separator_code)` (the
/// classmethod of the Python source): drop the unknown, transient and
/// abstract models, then run `odoo_tools::duplicate::duplicate_models` and
/// flush.
// unreachable_code: the duplicate_models todo below is terminal until the
// ORM provides the DuplicateEnv adapter; the flush mirrors the Python tail.
#[allow(unreachable_code)]
async fn duplicate(env: &Environment, modelname_factors: &IndexMap<String, i64>, separator_code: i64) -> OdooResult<()> {
    // model_factors = {model: factor for model_name, factor in ...items()
    //                  if (model := env.get(model_name)) is not None
    //                  and not (model._transient or model._abstract)}
    let mut model_factors = IndexMap::new();
    for (model_name, factor) in modelname_factors {
        let Ok(model) = env.try_model(model_name) else {
            continue; // env.get(model_name) is None
        };
        let class = model.class();
        if class.is_transient() || class.is_abstract() {
            continue;
        }
        model_factors.insert(model_name.clone(), *factor);
    }
    log::info!("Populating models {:?}", model_factors.keys().collect::<Vec<_>>());
    // t0 = time.time() — the elapsed log line below the todo is unreachable
    // until the duplicate_models call is wired
    let _t0 = std::time::Instant::now();
    // duplicate_models(model_factors, separator_code) — the Python source
    // reads the env back from the thread attributes; the port passes cr/env
    // explicitly, but odoo-tools' `duplicate_models` wants a
    // `DuplicateEnv`/`DuplicateModel` adapter the ORM does not provide yet
    // (the trait mirrors `_fields`/`_table`/... on the registry classes)
    let _ = separator_code;
    todo!(
        "TODO(port): duplicate.py:72 uses tools.duplicate.duplicate_models: needs a \
         DuplicateEnv/DuplicateField adapter over odoo_orm::Environment / ModelClass \
         (unit odoo-orm, see the status file)"
    );
    env.flush_all().await?;
    let model_time = _t0.elapsed().as_secs_f64();
    log::info!("Populated models {:?} (total: {model_time}s)", model_factors.keys().collect::<Vec<_>>());
    Ok(())
}

/// `Registry(dbnames[0])` + `registry.cursor()` + `api.Environment(cr,
/// SUPERUSER_ID, {'active_test': False})` + `self.duplicate(env,
/// model_factors, separator_code)` — the `with registry.cursor() as cr:`
/// block commits on success and closes either way.
async fn duplicate_environment(
    dbnames: &[String],
    model_factors: IndexMap<String, i64>,
    separator_code: i64,
) -> i32 {
    // dbnames was checked non-empty before
    let Some(dbname) = dbnames.first() else {
        return 0;
    };
    let result: OdooResult<()> = async {
        let registry = odoo_orm::registry::Registry::get_or_new(dbname)?;
        let cr = registry.cursor(false).await?;
        let result: OdooResult<()> = async {
            // api.Environment(cr, api.SUPERUSER_ID, {'active_test': False})
            let mut context = Object::new();
            context.insert("active_test".to_string(), Value::from(false));
            let env = odoo_orm::environments::Environment::new(
                cr.clone(),
                odoo::init::SUPERUSER_ID,
                context,
                false,
                Arc::clone(&registry),
            )?;
            duplicate(&env, &model_factors, separator_code).await
        }
        .await;
        // Cursor.__exit__: commit on success, close either way
        if result.is_ok() {
            cr.commit().await?;
        } else {
            let _ = cr.rollback().await;
        }
        let _ = cr.close().await;
        result
    }
    .await;
    match result {
        Ok(()) => 0,
        // the Python source has no except: an uncaught exception ends in a
        // traceback, exit code 1
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

/// `Duplicate.run(cmdargs)`: populate database via duplication of existing
/// data for testing/demo purposes.
pub async fn run(cmdargs: Vec<String>) -> i32 {
    let specs = duplicate_arg_specs();
    // The duplicate options are not part of the shared config parser; they
    // are pre-parsed here, and `unknown` is cmdargs without them.
    let opt = match parse_known_args(&specs, &cmdargs) {
        Ok(opt) => opt,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    // opt = config.parse_config(cmdargs + ['--no-http'], setup_logging=True)
    let mut parse_args = opt.unknown.clone();
    parse_args.push("--no-http".to_string());
    if let Err(err) = parse_config(&parse_args) {
        eprintln!("{err}");
        return 2;
    }

    let models_to_populate = opt.str("models_to_populate").unwrap_or(DEFAULT_MODELS).to_string();
    let factors = opt.str("factors").unwrap_or(DEFAULT_FACTOR).to_string();
    let model_factors = match model_factors(&models_to_populate, &factors) {
        Ok(model_factors) => model_factors,
        Err(err) => {
            // int(f) raises ValueError, which exits with 1.
            eprintln!("{err}");
            return 1;
        }
    };

    // separator_code = ord(opt.separator)
    let separator = opt.str("separator").unwrap_or(DEFAULT_SEPARATOR);
    let Some(separator_code) = single_char_code(separator) else {
        eprintln!("Separator must be a single Unicode character.");
        return 1;
    };

    let dbnames = odoo::config::config().db_name.clone().unwrap_or_default();
    if dbnames.len() > 1 {
        eprintln!("-d/--database/db_name has multiple database, please provide a single one");
        return 1;
    }
    duplicate_environment(&dbnames, model_factors, separator_code).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factors_propagate_to_the_models_without_one() {
        let mut factors = model_factors("a,b,c", "3").unwrap();
        assert_eq!(
            factors,
            IndexMap::from([("a".to_string(), 3), ("b".to_string(), 3), ("c".to_string(), 3)])
        );

        factors = model_factors("a,b,c", "1,5").unwrap();
        assert_eq!(
            factors,
            IndexMap::from([("a".to_string(), 1), ("b".to_string(), 5), ("c".to_string(), 5)])
        );

        // the default: one factor for all the default models
        factors = model_factors(DEFAULT_MODELS, DEFAULT_FACTOR).unwrap();
        assert_eq!(factors.len(), 7);
        assert!(factors.values().all(|&factor| factor == 10000));

        // a repeated model keeps its position and gets the last factor
        factors = model_factors("a,a,b", "2,7").unwrap();
        assert_eq!(
            factors,
            IndexMap::from([("a".to_string(), 7), ("b".to_string(), 7)])
        );
    }

    #[test]
    fn factors_reject_non_integers() {
        let err = model_factors("a", "many").unwrap_err();
        assert_eq!(err.to_string(), "invalid literal for int() with base 10: 'many'");
    }

    #[test]
    fn separator_must_be_one_character() {
        assert_eq!(single_char_code("_"), Some('_' as i64));
        assert_eq!(single_char_code("é"), Some('é' as i64));
        assert_eq!(single_char_code(""), None);
        assert_eq!(single_char_code("ab"), None);
    }
}
