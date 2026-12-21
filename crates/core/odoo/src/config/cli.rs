//! Port of the command-line parsing of `odoo/tools/config.py`: enough of
//! Python's `optparse` for the option table of `_build_cli` — long options
//! with `--name=value` or `--name value`, short options (bundling like
//! `-p8069`), `store_true`/`store_false`/`append`/`append_const` actions,
//! unique-prefix abbreviation of long options (`--st` -> `--stop`), the bare
//! `--` separator, and `parser.error` on anything unknown.

use indexmap::IndexMap;

use super::options::{self, Action, OptionDef};
use crate::exceptions::{OdooError, OdooResult};

/// A parsed option value, already converted by the option's type checker
/// (the typed attribute of optparse's `Values`).
#[derive(Debug, Clone, PartialEq)]
pub enum CliVal {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<String>),
}

/// `configmanager._parse_config`'s first step: preprocess the args to add
/// support for `nargs='?'` — a bare `--without-demo` at the end of the command
/// line (or followed by another option) becomes `--without-demo=<const>`.
pub fn preprocess_optional_args(args: &[String]) -> Vec<String> {
    let mut args: Vec<String> = args.to_vec();
    let optional: Vec<(&str, &OptionDef)> = options::optional_options().collect();
    for arg_no in 0..args.len() {
        let Some((_, option)) = optional.iter().find(|(key, _)| *key == args[arg_no]) else {
            continue;
        };
        let is_last = arg_no == args.len() - 1;
        let next_is_option = !is_last && args[arg_no + 1].starts_with('-');
        if is_last || next_is_option {
            let const_str = option.optional_const.unwrap_or("");
            // self.format(option.dest, option.const) — with_demo's type.
            let formatted = options::format_with(option, &crate::value::Value::Bool(true));
            args[arg_no] = format!("{}={}", args[arg_no], if formatted.is_empty() { const_str.to_string() } else { formatted });
        }
    }
    args
}

/// `parser.parse_args(args)`: returns the typed values of the options given
/// on the command line. Errors carry the message `parser.error` would print
/// (Python prints usage and exits 2; here the caller returns the error).
pub fn parse_cli(args: &[String]) -> OdooResult<IndexMap<&'static str, CliVal>> {
    let mut values: IndexMap<&'static str, CliVal> = IndexMap::new();
    let mut largs: Vec<String> = Vec::new();
    let mut rargs: std::collections::VecDeque<String> = args.iter().cloned().collect();

    while let Some(arg) = rargs.front().cloned() {
        // `-h`, `--help` and `--version` are real optparse actions that print
        // and exit; printing them is the job of the odoo.cli unit, so they
        // are accepted and ignored here.
        if arg == "-h" || arg == "--help" || arg == "--version" {
            rargs.pop_front();
            continue;
        }
        if arg == "--" {
            rargs.pop_front();
            // Everything after `--` is positional.
            largs.extend(rargs.drain(..));
            break;
        } else if arg.starts_with("--") {
            process_long_opt(&mut rargs, &mut values)?;
        } else if arg.starts_with('-') && arg.len() > 1 {
            process_short_opts(&mut rargs, &mut values)?;
        } else {
            // allow_interspersed_args (the optparse default).
            largs.push(arg);
            rargs.pop_front();
        }
    }

    if !largs.is_empty() {
        return Err(OdooError::internal(format!(
            "unrecognized parameters: {}",
            largs.join(" ")
        )));
    }
    Ok(values)
}

fn parse_error(message: impl Into<String>) -> OdooError {
    OdooError::internal(message.into())
}

fn process_long_opt(
    rargs: &mut std::collections::VecDeque<String>,
    values: &mut IndexMap<&'static str, CliVal>,
) -> OdooResult<()> {
    let arg = rargs.pop_front().unwrap();
    // Value explicitly attached? Pretend it's the next argument.
    let (opt_str, had_explicit_value) = match arg.split_once('=') {
        Some((opt, value)) => {
            rargs.push_front(value.to_string());
            (opt.to_string(), true)
        }
        None => (arg.clone(), false),
    };

    let (matched, option) =
        options::match_long_opt(&opt_str).map_err(parse_error)?;
    process_option(rargs, values, option, &matched, had_explicit_value)
}

fn process_short_opts(
    rargs: &mut std::collections::VecDeque<String>,
    values: &mut IndexMap<&'static str, CliVal>,
) -> OdooResult<()> {
    let arg = rargs.pop_front().unwrap();
    let mut stop = false;
    let chars: Vec<char> = arg.chars().skip(1).collect();
    let mut consumed = 1usize; // the leading '-'
    for ch in &chars {
        let opt = format!("-{ch}");
        consumed += ch.len_utf8();
        let Some(option) = options::match_short_opt(&opt) else {
            return Err(parse_error(format!("no such option: {opt}")));
        };
        if option.takes_value() {
            // Any characters left in arg? Pretend they're the next arg.
            let rest: String = arg.chars().skip(consumed).collect();
            if !rest.is_empty() {
                rargs.push_front(rest);
                stop = true;
            }
            process_option(rargs, values, option, &opt, false)?;
            if stop {
                break;
            }
        } else {
            process_option(rargs, values, option, &opt, false)?;
        }
    }
    Ok(())
}

/// `option.process(opt, value, values, parser)` — type conversion plus action.
fn process_option(
    rargs: &mut std::collections::VecDeque<String>,
    values: &mut IndexMap<&'static str, CliVal>,
    option: &'static OptionDef,
    opt: &str,
    had_explicit_value: bool,
) -> OdooResult<()> {
    if !option.cli_loadable() {
        // PosixOnlyOption on Windows: the option string is unknown.
        return Err(parse_error(format!("no such option: {opt}")));
    }
    let value = if option.takes_value() {
        if rargs.is_empty() {
            return Err(parse_error(format!("option {opt} requires an argument")));
        }
        Some(rargs.pop_front().unwrap())
    } else {
        if had_explicit_value {
            return Err(parse_error(format!("option {opt} does not take a value")));
        }
        None
    };

    match option.action {
        Action::Store => {
            let raw = value.unwrap_or_default();
            let typed = options::parse_with(option, opt, &raw)?;
            store_typed(values, option, typed);
        }
        Action::Append => {
            let raw = value.unwrap_or_default();
            // The comma type yields a list; append concatenates the lists.
            let typed = options::parse_with(option, opt, &raw)?;
            let entry = match typed {
                crate::value::Value::Array(items) => items
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect::<Vec<_>>(),
                crate::value::Value::Str(s) => vec![s],
                _ => Vec::new(),
            };
            match values.entry(option.dest) {
                indexmap::map::Entry::Occupied(mut e) => {
                    if let CliVal::List(list) = e.get_mut() {
                        list.extend(entry);
                    }
                }
                indexmap::map::Entry::Vacant(e) => {
                    e.insert(CliVal::List(entry));
                }
            }
        }
        Action::StoreTrue => {
            values.insert(option.dest, CliVal::Bool(true));
        }
        Action::StoreFalse => {
            values.insert(option.dest, CliVal::Bool(false));
        }
        Action::AppendConst(const_str) => match values.entry(option.dest) {
            indexmap::map::Entry::Occupied(mut e) => {
                if let CliVal::List(list) = e.get_mut() {
                    list.push(const_str.to_string());
                }
            }
            indexmap::map::Entry::Vacant(e) => {
                e.insert(CliVal::List(vec![const_str.to_string()]));
            }
        },
    }
    Ok(())
}

/// Store a converted value for the option's destination (the equivalent of
/// `setattr(values, dest, value)`); the caller applies it to the `Config`
/// fields afterwards.
fn store_typed(
    values: &mut IndexMap<&'static str, CliVal>,
    option: &OptionDef,
    typed: crate::value::Value,
) {
    let val = match typed {
        crate::value::Value::Bool(b) => CliVal::Bool(b),
        crate::value::Value::Int(i) => CliVal::Int(i),
        crate::value::Value::Float(f) => CliVal::Float(f),
        crate::value::Value::Str(s) => CliVal::Str(s),
        crate::value::Value::Array(items) => CliVal::List(
            items.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect(),
        ),
        crate::value::Value::Null => CliVal::Str(String::new()),
        other => CliVal::Str(other.to_string()),
    };
    values.insert(option.dest, val);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn long_options_with_and_without_value() {
        let values = parse_cli(&args(&["--db_host=localhost"])).unwrap();
        assert_eq!(values.get("db_host"), Some(&CliVal::Str("localhost".to_string())));

        let values = parse_cli(&args(&["--db_host", "localhost"])).unwrap();
        assert_eq!(values.get("db_host"), Some(&CliVal::Str("localhost".to_string())));

        let values = parse_cli(&args(&["--http-port=8071"])).unwrap();
        assert_eq!(values.get("http_port"), Some(&CliVal::Int(8071)));

        let values = parse_cli(&args(&["--save"])).unwrap();
        assert_eq!(values.get("save"), Some(&CliVal::Bool(true)));

        // store_false options: --no-http / --no-database-list
        let values = parse_cli(&args(&["--no-http", "--no-database-list"])).unwrap();
        assert_eq!(values.get("http_enable"), Some(&CliVal::Bool(false)));
        assert_eq!(values.get("list_db"), Some(&CliVal::Bool(false)));

        // A store_true option must not take a value.
        let err = parse_cli(&args(&["--save=yes"])).unwrap_err().to_string();
        assert!(err.contains("does not take a value"), "{err}");

        // The long options of the database group keep their Python names:
        // `--db-host` (with a dash) does not exist.
        let err = parse_cli(&args(&["--db-host", "x"])).unwrap_err().to_string();
        assert_eq!(err, "no such option: --db-host");
    }

    #[test]
    fn short_options() {
        let values = parse_cli(&args(&["-p", "8070"])).unwrap();
        assert_eq!(values.get("http_port"), Some(&CliVal::Int(8070)));

        let values = parse_cli(&args(&["-p8070"])).unwrap();
        assert_eq!(values.get("http_port"), Some(&CliVal::Int(8070)));

        // Cluster of valueless short options: none exist today, but a short
        // option with a value consumes the rest of the cluster.
        let values = parse_cli(&args(&["-ruser"])).unwrap();
        assert_eq!(values.get("db_user"), Some(&CliVal::Str("user".to_string())));

        let err = parse_cli(&args(&["-z"])).unwrap_err().to_string();
        assert_eq!(err, "no such option: -z");
    }

    #[test]
    fn append_and_append_const() {
        let values = parse_cli(&args(&[
            "--log-handler", "odoo.orm:DEBUG",
            "--log-handler", "werkzeug:CRITICAL,odoo.http:INFO",
            "--log-web",
        ]))
        .unwrap();
        assert_eq!(
            values.get("log_handler"),
            Some(&CliVal::List(vec![
                "odoo.orm:DEBUG".to_string(),
                "werkzeug:CRITICAL".to_string(),
                "odoo.http:INFO".to_string(),
                "odoo.http:DEBUG".to_string(),
            ]))
        );
    }

    #[test]
    fn prefix_and_unknown() {
        // --st matches --stop / --stop-after-init (same option).
        let values = parse_cli(&args(&["--st"])).unwrap();
        assert_eq!(values.get("stop_after_init"), Some(&CliVal::Bool(true)));

        let err = parse_cli(&args(&["--log"])).unwrap_err().to_string();
        assert!(err.contains("ambiguous option: --log"), "{err}");

        let err = parse_cli(&args(&["--frobnicate"])).unwrap_err().to_string();
        assert_eq!(err, "no such option: --frobnicate");

        let err = parse_cli(&args(&["positional"])).unwrap_err().to_string();
        assert_eq!(err, "unrecognized parameters: positional");

        // After `--` everything is positional.
        let err = parse_cli(&args(&["--", "--save"])).unwrap_err().to_string();
        assert!(err.contains("unrecognized parameters"), "{err}");
    }

    #[test]
    fn value_consumed_even_if_dash_prefixed() {
        // optparse pops the next argument unconditionally for nargs=1.
        let values = parse_cli(&args(&["--db_password", "-weird"])).unwrap();
        assert_eq!(values.get("db_password"), Some(&CliVal::Str("-weird".to_string())));

        let err = parse_cli(&args(&["--db_host"])).unwrap_err().to_string();
        assert!(err.contains("requires an argument"), "{err}");
    }

    #[test]
    fn without_demo_optional_nargs() {
        // Bare --without-demo, preprocessed to --without-demo=True, means
        // "without demo": with_demo becomes False.
        let pre = preprocess_optional_args(&args(&["--without-demo"]));
        let values = parse_cli(&pre).unwrap();
        assert_eq!(values.get("with_demo"), Some(&CliVal::Bool(false)));

        // --without-demo 0 -> _check_without_demo inverts -> with_demo True.
        let values = parse_cli(&args(&["--without-demo", "0"])).unwrap();
        assert_eq!(values.get("with_demo"), Some(&CliVal::Bool(true)));

        // --without-demo followed by an option: preprocessed too.
        let pre = preprocess_optional_args(&args(&["--without-demo", "--save"]));
        assert_eq!(pre[0], "--without-demo=True");

        // --with-demo: with_demo True.
        let values = parse_cli(&args(&["--with-demo"])).unwrap();
        assert_eq!(values.get("with_demo"), Some(&CliVal::Bool(true)));
    }
}
