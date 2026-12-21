//! Port of `odoo/cli/duplicate.py` (unit: cli-base).

use indexmap::IndexMap;
use odoo::prelude::*;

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

/// `Registry(dbnames[0])` + `registry.cursor()` + `api.Environment(cr,
/// SUPERUSER_ID, {'active_test': False})` + `self.duplicate(env,
/// model_factors, separator_code)`.
///
/// The registry (unit modules-loading), the environment and the models
/// (units orm-*) are not available yet; `duplicate_models` itself is already
/// ported in `odoo_tools::duplicate`.
async fn duplicate_environment(
    dbnames: &[String],
    model_factors: IndexMap<String, i64>,
    separator_code: i64,
) -> i32 {
    let _ = (dbnames, model_factors, separator_code);
    todo!("TODO(port): odoo/cli/duplicate.py:58 uses odoo.modules.registry.Registry and odoo.api.Environment (units modules-loading / orm-*)")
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
