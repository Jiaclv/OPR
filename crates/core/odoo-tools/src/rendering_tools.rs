//! Port of `odoo/tools/rendering_tools.py` (unit: tools-f).
//!
//! The inline-template syntax used in mail templates: `{{ expression |||
//! default }}` occurrences are parsed out of a text, can be converted to QWeb
//! `<t t-out="...">` directives, and rendered by evaluating the expressions.
//!
//! Gaps (see `porting/status/tools-f.md`):
//! - `render_inline_template` evaluates the expressions with
//!   `safe_eval.safe_eval` (unit tools-c, in progress): `todo!()` at that
//!   call;
//! - `relativedelta_proxy` builds a `dateutil.relativedelta` — the
//!   `RelativeDelta` of `crate::date_utils` (unit tools-d, not part of this
//!   unit's scratch crate): `todo!()`, `Value` stands in for the return type;
//! - `template_env_globals` is the globals dict handed to the (not ported)
//!   jinja2 environment; kept as a names constant for documentation.
//!
//! Deviation: Python escapes the pieces with markupsafe (`&#34;`/`&#39;` for
//! the quotes); this uses the `html-escape` crate (`&quot;`/`&#x27;`) — same
//! semantics, different named entities.

use odoo::prelude::*;

use once_cell::sync::Lazy;
use regex::Regex;

/// `INLINE_TEMPLATE_REGEX = re.compile(r"\{\{(.+?)(\|\|\|\s*(.*?))?\}\}")`.
static INLINE_TEMPLATE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\{\{(.+?)(\|\|\|\s*(.*?))?\}\}").unwrap());

/// The names of `template_env_globals` — the builtins exposed to the jinja2
/// environment that renders the inline templates. The environment itself is
/// not ported (Python-side jinja2); the list documents what expressions may
/// reference.
pub static TEMPLATE_ENV_GLOBALS: &[&str] = &[
    "str",
    "quote",
    "urlencode",
    "datetime",
    "len",
    "abs",
    "min",
    "max",
    "sum",
    "filter",
    "reduce",
    "map",
    "relativedelta",
    "round",
    "hasattr",
];

/// `relativedelta_proxy(*args, **kwargs)`: `dateutil.relativedelta` is an
/// old-style class and cannot be directly instantiated within a jinja2
/// expression, so a lambda "proxy" is needed, apparently.
///
/// Builds the `RelativeDelta` of `crate::date_utils` (unit tools-d); that
/// type is not visible in this unit's scratch crate, so `Value` stands in for
/// the return type until the units are integrated.
pub fn relativedelta_proxy(_kwargs: &[(String, Value)]) -> Value {
    todo!(
        "TODO(port): rendering_tools.py:19 uses dateutil.relativedelta \
         (crate::date_utils::RelativeDelta, unit tools-d)"
    )
}

/// One `(literal, expression, default)` group of `parse_inline_template`.
pub type InlineTemplateInstruction = (String, String, String);

/// Split `text` into `(literal, expression.strip(), default or '')` groups.
///
/// The literal before the first `{{...}}` has an empty expression and
/// default; the string past the last match, if any, is appended as a final
/// literal group.
pub fn parse_inline_template(text: &str) -> Vec<InlineTemplateInstruction> {
    let mut groups = Vec::new();
    let mut current_literal_index = 0usize;
    for captures in INLINE_TEMPLATE_REGEX.captures_iter(text) {
        let whole = captures.get(0).expect("group 0 always matches");
        let literal = &text[current_literal_index..whole.start()];
        let expression = captures.get(1).map(|m| m.as_str()).unwrap_or_default();
        let default = captures.get(3).map(|m| m.as_str()).unwrap_or_default();
        groups.push((literal.to_string(), expression.trim().to_string(), default.to_string()));
        current_literal_index = whole.end();
    }

    // string past last regex match
    let literal = &text[current_literal_index..];
    if !literal.is_empty() {
        groups.push((literal.to_string(), String::new(), String::new()));
    }

    groups
}

/// Escape a piece like markupsafe does when interpolating plain strings into
/// a `Markup` (the arguments of `Markup.format` / `Markup.join` are escaped).
fn markup_escape(text: &str) -> String {
    html_escape::encode_quoted_attribute(text).into_owned()
}

/// Convert an inline template to its QWeb preview markup
/// (`Markup('{}<t t-out="{}">{}</t>').format(...)` + `Markup('').join`).
///
/// The plain-string pieces are HTML-escaped; the `<t ...>` skeleton is
/// trusted markup.
pub fn convert_inline_template_to_qweb(template: Option<&str>) -> String {
    let template_instructions = parse_inline_template(template.unwrap_or(""));
    let mut preview_markup = String::new();
    for (string, expression, default) in template_instructions {
        if !expression.is_empty() {
            preview_markup.push_str(&format!(
                "{}<t t-out=\"{}\">{}</t>",
                markup_escape(&string),
                markup_escape(&expression),
                markup_escape(&default),
            ));
        } else {
            preview_markup.push_str(&markup_escape(&string));
        }
    }
    preview_markup
}

/// Render the parsed instructions by evaluating each expression with
/// `safe_eval` over `variables`; a falsy result falls back to the default.
///
/// Needs `safe_eval.safe_eval` (unit tools-c): `todo!()` at the evaluation
/// call.
pub fn render_inline_template(
    template_instructions: &[InlineTemplateInstruction],
    _variables: &Object,
) -> OdooResult<String> {
    let mut results: Vec<String> = Vec::new();
    for (string, expression, _default) in template_instructions {
        results.push(string.clone());

        if !expression.is_empty() {
            // Python: result = safe_eval.safe_eval(expression, variables) or default
            let result: Value = todo!(
                "TODO(port): rendering_tools.py:72 uses safe_eval.safe_eval (unit tools-c)"
            );
            #[allow(unreachable_code)]
            {
                let result =
                    if result.is_truthy() { result } else { Value::from(_default.clone()) };
                if result.is_truthy() {
                    // Python: results.append(str(result))
                    results.push(result.to_string());
                }
            }
        }
    }

    Ok(results.join(""))
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_inline_template_literal_only() {
        assert_eq!(
            parse_inline_template("Hello World"),
            vec![("Hello World".to_string(), "".to_string(), "".to_string())]
        );
    }

    #[test]
    fn test_parse_inline_template_with_default() {
        // one group per match: (literal before, expression, default); the
        // lazy default keeps the space before the closing braces
        let groups = parse_inline_template("Hello {{ object.name ||| world }}!");
        assert_eq!(
            groups,
            vec![
                ("Hello ".to_string(), "object.name".to_string(), "world ".to_string()),
                ("!".to_string(), "".to_string(), "".to_string()),
            ]
        );
    }

    #[test]
    fn test_parse_inline_template_without_default() {
        assert_eq!(
            parse_inline_template("{{ a }}"),
            vec![("".to_string(), "a".to_string(), "".to_string())]
        );
    }

    #[test]
    fn test_parse_inline_template_strips_expression() {
        let groups = parse_inline_template("{{   spaced.thing   }}");
        assert_eq!(groups[0].1, "spaced.thing");
    }

    #[test]
    fn test_parse_inline_template_default_keeps_inner_spacing() {
        // the greedy \s* after ||| eats the leading spaces; the lazy default
        // keeps everything up to the closing braces
        let groups = parse_inline_template("{{ a |||  two words  }}");
        assert_eq!(groups[0].2, "two words  ");
    }

    #[test]
    fn test_parse_inline_template_multiple() {
        let groups = parse_inline_template("x{{ a }}y{{ b ||| d }}z");
        assert_eq!(
            groups,
            vec![
                ("x".to_string(), "a".to_string(), "".to_string()),
                ("y".to_string(), "b".to_string(), "d ".to_string()),
                ("z".to_string(), "".to_string(), "".to_string()),
            ]
        );
    }

    #[test]
    fn test_parse_inline_template_empty() {
        assert!(parse_inline_template("").is_empty());
        // an unclosed {{ is plain text
        assert_eq!(
            parse_inline_template("{{ open"),
            vec![("{{ open".to_string(), "".to_string(), "".to_string())]
        );
    }

    #[test]
    fn test_convert_inline_template_to_qweb() {
        assert_eq!(
            convert_inline_template_to_qweb(Some("Hello {{ object.name ||| world }}!")),
            "Hello <t t-out=\"object.name\">world </t>!"
        );
        assert_eq!(
            convert_inline_template_to_qweb(Some("{{ a }}")),
            "<t t-out=\"a\"></t>"
        );
    }

    #[test]
    fn test_convert_inline_template_escapes_pieces() {
        let converted =
            convert_inline_template_to_qweb(Some("a<b> & {{ x }} {{ y.s ||| d\"f }}"));
        assert!(converted.starts_with("a&lt;b&gt; &amp; "), "got {converted}");
        assert!(converted.contains("<t t-out=\"x\"></t> "), "got {converted}");
        assert!(converted.contains("t-out=\"y.s\">d&quot;f </t>"), "got {converted}");
    }

    #[test]
    fn test_convert_inline_template_none_or_empty() {
        assert_eq!(convert_inline_template_to_qweb(None), "");
        assert_eq!(convert_inline_template_to_qweb(Some("")), "");
    }

    #[test]
    #[should_panic(expected = "TODO(port): rendering_tools.py:72 uses safe_eval.safe_eval")]
    fn test_render_inline_template_needs_safe_eval() {
        let instructions = parse_inline_template("Hello {{ object.name ||| world }}!");
        let _ = render_inline_template(&instructions, &Object::new());
    }

    #[test]
    #[should_panic(expected = "TODO(port): rendering_tools.py:19 uses dateutil.relativedelta")]
    fn test_relativedelta_proxy_is_todo() {
        let empty: [(String, Value); 0] = [];
        let _ = relativedelta_proxy(&empty);
    }

    #[test]
    fn test_template_env_globals_documented() {
        // the documented builtins, for the future jinja2-compatible renderer
        assert!(TEMPLATE_ENV_GLOBALS.contains(&"relativedelta"));
        assert!(TEMPLATE_ENV_GLOBALS.contains(&"urlencode"));
    }
}
