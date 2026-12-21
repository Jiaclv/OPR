//! Port of `odoo/tools/i18n.py` (unit: tools-b).
//!
//! `py_to_js_locale` is pure logic and fully ported. `format_list` needs the
//! Babel list patterns (Unicode CLDR data) plus `misc.babel_locale_parse` /
//! `misc.get_lang`; no Rust crate in the dependency list provides CLDR list
//! patterns, so it is a `todo!()`.

use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

/// `XPG_LOCALE_RE`: XPG syntax (Python)
/// `language[_territory][.codeset][@modifier]`; no support for `.codeset`
/// (Odoo does not use it).
static XPG_LOCALE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([a-z]+)(_[A-Z\d]+)?(@.+)?$").unwrap());

/// Format the items in `lst` as a list in a locale-dependent manner with the
/// chosen style.
///
/// The available styles are defined by babel according to the Unicode
/// Technical Standard #35:
/// - `standard`: A typical 'and' list for arbitrary placeholders.
///   e.g. "January, February, and March"
/// - `standard-short`: A short version of an 'and' list, suitable for use
///   with short or abbreviated placeholder values.
///   e.g. "Jan., Feb., and Mar."
/// - `standard-narrow`: A yet shorter version of a short 'and' list (where
///   possible). e.g. "Jan., Feb., Mar."
/// - `or`: A typical 'or' list for arbitrary placeholders.
///   e.g. "January, February, or March"
/// - `or-short`: A short version of an 'or' list.
///   e.g. "Jan., Feb., or Mar."
/// - `or-narrow`: A yet shorter version of a short 'or' list (where possible).
///   e.g. "Jan., Feb., or Mar."
/// - `unit`: A list suitable for wide units.
///   e.g. "3 feet, 7 inches"
/// - `unit-short`: A list suitable for short units.
///   e.g. "3 ft, 7 in"
/// - `unit-narrow`: A list suitable for narrow units, where space on the
///   screen is very limited.
///   e.g. "3′ 7″"
///
/// See <https://www.unicode.org/reports/tr35/tr35-general.html#ListPatterns>
/// for more details.
///
/// # Parameters
///
/// - `env`: the current environment (the ORM `Environment`; `Value` is the
///   placeholder type here — this body is a `todo!()`, the integrator adapts
///   the signature).
/// - `lst`: the items to format into a list.
/// - `style`: the style to format the list with.
/// - `lang_code`: the locale (i.e. `en_US`).
///
/// # Errors
///
/// Returns the formatted list in Python; the Rust port is a `todo!()`
/// (see below).
pub fn format_list(env: &Value, lst: &[Value], style: &str, lang_code: Option<&str>) -> OdooResult<String> {
    let _ = (env, lst, style, lang_code);
    todo!(
        "TODO(port): i18n.py:71 uses babel.locale data (CLDR list patterns) and \
         misc.babel_locale_parse / misc.get_lang (unit tools-a); no Rust crate in the \
         dependency list provides CLDR list patterns"
    )
}

/// Converts a locale from Python to JavaScript format.
///
/// Most of the time the conversion is simply to replace _ with -.
/// Example: fr_BE → fr-BE
///
/// Exception: Serbian can be written in both Latin and Cyrillic scripts
/// interchangeably, therefore its locale includes a special modifier
/// to indicate which script to use.
/// Example: sr@latin → sr-Latn
///
/// BCP 47 (JS):
///     language[-extlang][-script][-region][-variant][-extension][-privateuse]
///     <https://www.ietf.org/rfc/rfc5646.txt>
/// XPG syntax (Python):
///     language[_territory][.codeset][@modifier]
///     <https://www.gnu.org/software/libc/manual/html_node/Locale-Names.html>
///
/// # Parameters
///
/// `locale`: The locale formatted for use on the Python-side.
///
/// Returns the locale formatted for the JavaScript-side.
pub fn py_to_js_locale(locale: &str) -> String {
    let Some(match_) = XPG_LOCALE_RE.captures(locale) else {
        return locale.to_string();
    };
    let language = &match_[1];
    let territory = match_.get(2).map(|t| t.as_str());
    let modifier = match_.get(3).map(|m| m.as_str());
    let mut subtags = vec![language.to_string()];
    match modifier {
        Some("@Cyrl") => subtags.push("Cyrl".to_string()),
        Some("@latin") => subtags.push("Latn".to_string()),
        _ => {}
    }
    if let Some(territory) = territory {
        subtags.push(territory.strip_prefix('_').unwrap_or(territory).to_string());
    }
    subtags.join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_py_to_js_locale() {
        assert_eq!(py_to_js_locale("fr_BE"), "fr-BE");
        assert_eq!(py_to_js_locale("en_US"), "en-US");
        assert_eq!(py_to_js_locale("sr@latin"), "sr-Latn");
        assert_eq!(py_to_js_locale("sr@Cyrl"), "sr-Cyrl");
        assert_eq!(py_to_js_locale("sr_RS@latin"), "sr-Latn-RS");
    }

    #[test]
    fn test_py_to_js_locale_unmatched() {
        // codeset not supported: returned unchanged
        assert_eq!(py_to_js_locale("fr_FR.utf8"), "fr_FR.utf8");
        // uppercase language: not matched
        assert_eq!(py_to_js_locale("C"), "C");
        assert_eq!(py_to_js_locale("not a locale"), "not a locale");
        assert_eq!(py_to_js_locale("fr_FR@modifier"), "fr-FR");
    }
}
