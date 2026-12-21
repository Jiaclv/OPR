//! Port of `odoo/tools/js_transpiler.py` (unit: tools-g).
//!
//! This is what lets us use ES6-style modules in odoo. Classic Odoo modules
//! are composed of a top-level `odoo.define(name, dependencies, body)`
//! call. This processor takes files starting with an `@odoo-module`
//! annotation (in a comment) and converts them to classic modules, on the
//! fly, changing only imports and exports.
//!
//! Caveat (from the Python source): this is done without a full parser, only
//! using regex.
//!
//! The Python patterns use `(?P=quote)` backreferences, which the `regex`
//! crate does not support: the quoted-path groups are written as three
//! alternatives (one per quote character) sharing the same semantics. The
//! `convert_relative_require` substitution uses a plain string replacement
//! (the Python one rebuilds a regex from the path without escaping it).
//! `OrderedSet` is `indexmap::IndexSet` (the same insertion-ordered set; the
//! integrator may switch to `misc.collections.OrderedSet`).

use indexmap::IndexSet;
use once_cell::sync::Lazy;
use regex::{Captures, Regex};

use odoo::prelude::*;

/// Python `repr()` of a module path or dependency list element (single
/// quotes; the paths of the sources never contain quotes).
fn py_repr(s: &str) -> String {
    crate::speedscope::py_repr_str(s)
}

/// `transpile_javascript(url, content)`: transpile the code from native JS
/// modules to custom odoo modules.
pub fn transpile_javascript(url: &str, content: &str) -> OdooResult<String> {
    let module_path = url_to_module_path(url)?;
    let legacy_odoo_define = get_aliased_odoo_define_content(&module_path, content);
    let mut dependencies: IndexSet<String> = IndexSet::new();
    let mut content = content.to_string();
    // The order of the operations does sometimes matter.
    content = convert_legacy_default_import(&content);
    content = convert_basic_import(&content);
    content = convert_default_and_named_import(&content);
    content = convert_default_and_star_import(&content);
    content = convert_default_import(&content);
    content = convert_star_import(&content);
    content = convert_unnamed_relative_import(&content);
    content = convert_from_export(&content);
    content = convert_star_from_export(&content);
    content = remove_index(&content);
    content = convert_relative_require(url, &mut dependencies, &content)?;
    content = convert_export_function(&content);
    content = convert_export_class(&content);
    content = convert_variable_export(&content);
    content = convert_object_export(&content);
    content = convert_default_export(&content);
    content = wrap_with_odoo_define(&module_path, &dependencies, &content);
    content = convert_t(url, &content)?;
    if let Some(define) = legacy_odoo_define {
        content.push_str(&define);
    }
    Ok(content)
}

static URL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^/?(?P<module>\S+)/([\S/]*/)?static/(?P<type>src|tests|lib)(?P<url>/[\S/]*)").unwrap());

/// `url_to_module_path(url)`: the url of the file in the project mapped to
/// the `@<module-name>/...` path used to define and require it.
///
/// in: web/static/src/one/two/three.js
/// out: @web/one/two/three.js
pub fn url_to_module_path(url: &str) -> OdooResult<String> {
    let Some(captures) = URL_RE.captures(url) else {
        return Err(OdooError::internal(format!(
            "The js file {} must be in the folder '/static/src' or '/static/lib' or '/static/test'",
            Value::from(url).py_repr()
        )));
    };
    let mut url = captures["url"].to_string();
    if url.ends_with("/index.js") || url.ends_with("/index") {
        url = url.rsplit_once('/').map(|(head, _)| head.to_string()).unwrap_or(url);
    }
    if url.ends_with(".js") {
        url.truncate(url.len() - 3);
    }
    match &captures["type"] {
        "src" => Ok(format!("@{}{}", &captures["module"], url)),
        "lib" => Ok(format!("@{}/../lib{}", &captures["module"], url)),
        _ => Ok(format!("@{}/../tests{}", &captures["module"], url)),
    }
}

/// `wrap_with_odoo_define(module_path, dependencies, content)`: wrap the
/// current content (source code) with the odoo.define call.
pub fn wrap_with_odoo_define(module_path: &str, dependencies: &IndexSet<String>, content: &str) -> String {
    let deps: Vec<String> = dependencies.iter().map(|d| py_repr(d)).collect();
    format!(
        "odoo.define({}, [{}], function (require) {{\n'use strict';\nlet __exports = {{}};\n{content}\nreturn __exports;\n}});\n",
        py_repr(module_path),
        deps.join(", "),
    )
}

static EXPORT_FCT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)export\s+(?P<type>(async\s+)?function)\s+(?P<identifier>[\w$]+)").unwrap());

/// `convert_export_function(content)`: transpile functions that are being
/// exported. `export function name` → `__exports.name = name; function name`.
pub fn convert_export_function(content: &str) -> String {
    EXPORT_FCT_RE
        .replace_all(content, |caps: &Captures| {
            format!(
                "{}__exports.{} = {}; {} {}",
                &caps["space"], &caps["identifier"], &caps["identifier"], &caps["type"], &caps["identifier"]
            )
        })
        .into_owned()
}

static EXPORT_CLASS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)export\s+(?P<type>class)\s+(?P<identifier>[\w$]+)").unwrap());

/// `convert_export_class(content)`: transpile classes that are being
/// exported. `export class name` → `const name = __exports.name = class name`.
pub fn convert_export_class(content: &str) -> String {
    EXPORT_CLASS_RE
        .replace_all(content, |caps: &Captures| {
            format!("{}const {} = __exports.{} = {} {}", &caps["space"], &caps["identifier"], &caps["identifier"], &caps["type"], &caps["identifier"])
        })
        .into_owned()
}

static EXPORT_FCT_DEFAULT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)export\s+default\s+(?P<type>(async\s+)?function)\s+(?P<identifier>[\w$]+)").unwrap());

/// `convert_export_function_default(content)`: transpile functions that are
/// being exported as default value.
/// `export default function name` → `__exports[Symbol.for("default")] = name; function name`.
pub fn convert_export_function_default(content: &str) -> String {
    EXPORT_FCT_DEFAULT_RE
        .replace_all(content, |caps: &Captures| {
            format!(
                "{}__exports[Symbol.for(\"default\")] = {}; {} {}",
                &caps["space"], &caps["identifier"], &caps["type"], &caps["identifier"]
            )
        })
        .into_owned()
}

static EXPORT_CLASS_DEFAULT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)export\s+default\s+(?P<type>class)\s+(?P<identifier>[\w$]+)").unwrap());

/// `convert_export_class_default(content)`: transpile classes that are being
/// exported as default value.
/// `export default class name` → `const name = __exports[Symbol.for("default")] = class name`.
pub fn convert_export_class_default(content: &str) -> String {
    EXPORT_CLASS_DEFAULT_RE
        .replace_all(content, |caps: &Captures| {
            format!(
                "{}const {} = __exports[Symbol.for(\"default\")] = {} {}",
                &caps["space"], &caps["identifier"], &caps["type"], &caps["identifier"]
            )
        })
        .into_owned()
}

static GETTEXT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?m)^\s*const\s*\{(?:\s*\w*\s*,)*\s*(_t)\s*(?:,\s*\w*\s*)*,?\s*\}\s*=\s*require\("@web/core/l10n/translation"\);$"#).unwrap()
});

static T_FN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?m)^\s*const\s*\{(?:\s*\w*\s*,)*\s*(appTranslateFn)\s*(?:,\s*\w*\s*)*,?\s*\}\s*=\s*require\("@web/core/l10n/translation"\);$"#).unwrap()
});

/// `convert_t(url, content)`: rename the `_t` import to `appTranslateFn` (or
/// to a name that does not exist when the file imports `appTranslateFn`
/// itself) and bind `_t` as a closure over the module name.
pub fn convert_t(url: &str, content: &str) -> OdooResult<String> {
    if url.ends_with(".test.js") {
        return Ok(content.to_string());
    }
    let captures = URL_RE.captures(url).ok_or_else(|| OdooError::internal(format!("no module for url {url}")))?;
    let module_name = &captures["module"];
    #[allow(non_snake_case)]
    let has_import_of_appTranslateFn = T_FN_RE.is_match(content);
    Ok(GETTEXT_RE
        .replace_all(content, |caps: &Captures| {
            let renamed_import = if has_import_of_appTranslateFn {
                caps[0].replace("_t", "__not_defined__")
            } else {
                caps[0].replace("_t", "appTranslateFn")
            };
            format!(r#"{renamed_import}const _t = (str, ...args) => appTranslateFn(str, "{module_name}", ...args);"#)
        })
        .into_owned())
}

static EXPORT_VAR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)export\s+(?P<type>let|const|var)\s+(?P<identifier>[\w$]+)").unwrap());

/// `convert_variable_export(content)`: transpile variables that are being
/// exported. `export let name` → `let name = __exports.name`.
pub fn convert_variable_export(content: &str) -> String {
    EXPORT_VAR_RE
        .replace_all(content, |caps: &Captures| {
            format!("{}{} {} = __exports.{}", &caps["space"], &caps["type"], &caps["identifier"], &caps["identifier"])
        })
        .into_owned()
}

static EXPORT_DEFAULT_VAR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)export\s+default\s+(?P<type>let|const|var)\s+(?P<identifier>[\w$]+)\s*").unwrap());

/// `convert_variable_export_default(content)`: transpile the variables that
/// are exported as default values.
/// `export default let name` → `let name = __exports[Symbol.for("default")]`.
pub fn convert_variable_export_default(content: &str) -> String {
    EXPORT_DEFAULT_VAR_RE
        .replace_all(content, |caps: &Captures| {
            format!(
                "{}{} {} = __exports[Symbol.for(\"default\")]",
                &caps["space"], &caps["type"], &caps["identifier"]
            )
        })
        .into_owned()
}

static EXPORT_OBJECT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)export\s*(?P<object>\{[\w$\s,]+\})").unwrap());

/// `convert_object_export(content)`: transpile exports of multiple elements.
/// `export { a, b, c as x }` → `Object.assign(__exports, { a, b, x: c })`.
pub fn convert_object_export(content: &str) -> String {
    EXPORT_OBJECT_RE
        .replace_all(content, |caps: &Captures| {
            let object = &caps["object"];
            let object_process = object[1..object.len() - 1]
                .split(',')
                .map(convert_as)
                .collect::<Vec<_>>()
                .join(", ");
            format!("{}Object.assign(__exports, {{{}}})", &caps["space"], object_process)
        })
        .into_owned()
}

static EXPORT_FROM_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?m)^(?P<space>\s*)export\s*(?P<object>\{[\w$\s,]+\})\s*from\s*(?:"([^"'`]*)"|'([^"'`]*)'|`([^"`]*)`)"#).unwrap()
});

/// `convert_from_export(content)`: transpile exports coming from another
/// source. `export { a, b, c as x } from "some/path.js"` →
/// `{const {a, b, c} = require("some/path.js");Object.assign(__exports, { a, b, x: c});}`.
pub fn convert_from_export(content: &str) -> String {
    EXPORT_FROM_RE
        .replace_all(content, |caps: &Captures| {
            let (quote, path) = capture_quoted_path(caps, [3, 4, 5]);
            let object = &caps["object"];
            let object_clean = format!("{{{}}}", object[1..object.len() - 1].split(',').map(remove_as).collect::<Vec<_>>().join(","));
            let object_process = format!(
                "{{{}}}",
                object[1..object.len() - 1].split(',').map(convert_as).collect::<Vec<_>>().join(", ")
            );
            format!(
                "{}{{const {object_clean} = require({quote}{path}{quote});Object.assign(__exports, {object_process})}}",
                &caps["space"]
            )
        })
        .into_owned()
}

static EXPORT_STAR_FROM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?m)^(?P<space>\s*)export\s*\*\s*from\s*(?:"([^"'`]*)"|'([^"'`]*)'|`([^"`]*)`)"#).unwrap());

/// `convert_star_from_export(content)`: transpile exports star coming from
/// another source. `export * from "some/path.js"` →
/// `Object.assign(__exports, require("some/path.js"))`.
pub fn convert_star_from_export(content: &str) -> String {
    EXPORT_STAR_FROM_RE
        .replace_all(content, |caps: &Captures| {
            let (quote, path) = capture_quoted_path(caps, [2, 3, 4]);
            format!("{}Object.assign(__exports, require({quote}{path}{quote}))", &caps["space"])
        })
        .into_owned()
}

static EXPORT_DEFAULT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)export\s+default(\s+[\w$]+\s*=)?").unwrap());

/// `convert_default_export(content)`: handle the default exports, by calling
/// the specific operations first and doing a simple replacement for what is
/// left. `export default` → `__exports[Symbol.for("default")] =`.
pub fn convert_default_export(content: &str) -> String {
    let new_content = convert_export_function_default(content);
    let new_content = convert_export_class_default(&new_content);
    let new_content = convert_variable_export_default(&new_content);
    EXPORT_DEFAULT_RE
        .replace_all(&new_content, |caps: &Captures| {
            format!("{}__exports[Symbol.for(\"default\")] =", &caps["space"])
        })
        .into_owned()
}

static IMPORT_BASIC_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?m)^(?P<space>\s*)import\s+(?P<object>\{[\s\w$,]+\})\s*from\s*(?:"([^"'`]*)"|'([^"'`]*)'|`([^"`]*)`)"#).unwrap()
});

/// `convert_basic_import(content)`: transpile the simpler import call.
/// `import { a, b, c as x } from "some/path"` →
/// `const {a, b, c: x} = require("some/path")`.
pub fn convert_basic_import(content: &str) -> String {
    IMPORT_BASIC_RE
        .replace_all(content, |caps: &Captures| {
            let (quote, path) = capture_quoted_path(caps, [3, 4, 5]);
            let new_object = caps["object"].replace(" as ", ": ");
            format!("{}const {} = require({quote}{path}{quote})", &caps["space"], new_object)
        })
        .into_owned()
}

static IMPORT_LEGACY_DEFAULT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?m)^(?P<space>\s*)import\s+(?P<identifier>[\w$]+)\s*from\s*(?:"([^@"'`][^"'`]*)"|'([^@"'`][^"'`]*)'|`([^@"'`][^"`]*)`)"#).unwrap()
});

/// `convert_legacy_default_import(content)`: transpile legacy imports (that
/// were used as they were default import). Legacy imports means that their
/// name is not a path but a `<addon_name>.<module_name>`.
/// `import module_name from "addon.module_name"` →
/// `const module_name = require("addon.module_name")`.
pub fn convert_legacy_default_import(content: &str) -> String {
    IMPORT_LEGACY_DEFAULT_RE
        .replace_all(content, |caps: &Captures| {
            let (quote, path) = capture_quoted_path(caps, [3, 4, 5]);
            format!("{}const {} = require({quote}{path}{quote})", &caps["space"], &caps["identifier"])
        })
        .into_owned()
}

static IMPORT_DEFAULT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?m)^(?P<space>\s*)import\s+(?P<identifier>[\w$]+)\s*from\s*(?:"([^"'`]*)"|'([^"'`]*)'|`([^"`]*)`)"#).unwrap()
});

/// `convert_default_import(content)`: transpile the default import call.
/// `import something from "some/path"` →
/// `const something = require("some/path")[Symbol.for("default")]`.
pub fn convert_default_import(content: &str) -> String {
    IMPORT_DEFAULT_RE
        .replace_all(content, |caps: &Captures| {
            let (quote, path) = capture_quoted_path(caps, [3, 4, 5]);
            format!(
                "{}const {} = require({quote}{path}{quote})[Symbol.for(\"default\")]",
                &caps["space"], &caps["identifier"]
            )
        })
        .into_owned()
}

/// `IS_PATH_LEGACY_RE.match(path)`: is the quoted path a legacy module name
/// (`"addon_name.module_name"`), i.e. not starting with `@` or `.`?
fn is_path_legacy(path: &str) -> bool {
    let chars: Vec<char> = path.chars().collect();
    match chars.first() {
        Some(quote @ ('"' | '\'' | '`')) => {
            chars.len() >= 3
                && !matches!(chars[1], '@' | '.' | '"' | '\'' | '`')
                && chars[1..chars.len() - 1].iter().all(|c| !matches!(c, '"' | '\'' | '`'))
                && chars[chars.len() - 1] == *quote
        }
        _ => false,
    }
}

static IMPORT_DEFAULT_AND_NAMED_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?m)^(?P<space>\s*)import\s+(?P<default_export>[\w$]+)\s*,\s*(?P<named_exports>\{[\s\w$,]+\})\s*from\s*(?:"([^"'`]*)"|'([^"'`]*)'|`([^"`]*)`)"#).unwrap()
});

/// `convert_default_and_named_import(content)`: transpile default and named
/// import on one line.
/// `import something, { a } from "some/path"` →
/// `const { [Symbol.for("default")]: something, a } = require("some/path")`.
pub fn convert_default_and_named_import(content: &str) -> String {
    IMPORT_DEFAULT_AND_NAMED_RE
        .replace_all(content, |caps: &Captures| {
            let (quote, path) = capture_quoted_path(caps, [4, 5, 6]);
            let named_exports = &caps["named_exports"];
            let new_object = named_exports.replace(" as ", ": ");
            if is_path_legacy(&format!("{quote}{path}{quote}")) {
                format!(
                    "{}const {} = require({quote}{path}{quote});\n{}const {} = {}",
                    &caps["space"], &caps["default_export"], &caps["space"], new_object, &caps["default_export"]
                )
            } else {
                let new_object = format!("{{ [Symbol.for(\"default\")]: {},{}", &caps["default_export"], &new_object[1..]);
                format!("{}const {} = require({quote}{path}{quote})", &caps["space"], new_object)
            }
        })
        .into_owned()
}

static RELATIVE_REQUIRE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?m)^[^/*\n]*require\((?:"([^"'`]+)"|'([^"'`]+)'|`([^"`]+)`)\)"#).unwrap()
});

/// `convert_relative_require(url, dependencies, content)`: convert the
/// relative path contained in a `require()` to the new path system
/// (`@module/path`) and add all the module paths to the dependencies.
pub fn convert_relative_require(url: &str, dependencies: &mut IndexSet<String>, content: &str) -> OdooResult<String> {
    let mut new_content = content.to_string();
    // the match list is taken on the original content, like the Python
    // `findall` on `new_content`
    let matches: Vec<(char, String)> = RELATIVE_REQUIRE_RE
        .captures_iter(content)
        .map(|caps| capture_quoted_path(&caps, [1, 2, 3]))
        .collect();
    for (quote, path) in matches {
        let mut module_path = path.clone();
        if path.starts_with('.') && path.contains('/') {
            module_path = relative_path_to_module_path(url, &path)?;
            let from = format!("require({quote}{path}{quote})");
            let to = format!("require(\"{module_path}\")");
            new_content = new_content.replace(&from, &to);
        }
        dependencies.insert(module_path);
    }
    Ok(new_content)
}

static IMPORT_STAR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)import\s+\*\s+as\s+(?P<identifier>[\w$]+)\s*from\s*(?P<path>[^;\n]+)").unwrap());

/// `convert_star_import(content)`: transpile import star.
/// `import * as name from "some/path"` → `const name = require("some/path")`.
pub fn convert_star_import(content: &str) -> String {
    IMPORT_STAR_RE
        .replace_all(content, |caps: &Captures| {
            format!("{}const {} = require({})", &caps["space"], &caps["identifier"], &caps["path"])
        })
        .into_owned()
}

static IMPORT_DEFAULT_AND_STAR_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?m)^(?P<space>\s*)import\s+(?P<default_export>[\w$]+)\s*,\s*\*\s+as\s+(?P<named_exports_alias>[\w$]+)\s*from\s*(?P<path>[^;\n]+)",
    )
    .unwrap()
});

/// `convert_default_and_star_import(content)`: transpile `import something,
/// * as name from "some/path"` →
/// `const name = require("some/path"); const something = name[Symbol.for("default")]`.
pub fn convert_default_and_star_import(content: &str) -> String {
    IMPORT_DEFAULT_AND_STAR_RE
        .replace_all(content, |caps: &Captures| {
            format!(
                "{}const {} = require({});\n{}const {} = {}[Symbol.for(\"default\")]",
                &caps["space"], &caps["named_exports_alias"], &caps["path"], &caps["space"], &caps["default_export"], &caps["named_exports_alias"]
            )
        })
        .into_owned()
}

static IMPORT_UNNAMED_RELATIVE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^(?P<space>\s*)import\s+(?P<path>[^;\n]+)").unwrap());

/// `convert_unnamed_relative_import(content)`: transpile relative "direct"
/// imports (not stored in a variable). `import "some/path"` → `require("some/path")`.
pub fn convert_unnamed_relative_import(content: &str) -> String {
    IMPORT_UNNAMED_RELATIVE_RE
        .replace_all(content, |caps: &Captures| format!("{}require({})", &caps["space"], &caps["path"]))
        .into_owned()
}

static URL_INDEX_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"require\s*\(\s*(?:"([^"'`]*/index/?)"|'([^"'`]*/index/?)'|`([^"`]*/index/?)`)\s*\)"#).unwrap());

/// `remove_index(content)`: remove `/index.js` in the require paths, so a
/// module can be imported just through its directory name.
pub fn remove_index(content: &str) -> String {
    URL_INDEX_RE
        .replace_all(content, |caps: &Captures| {
            let (quote, inner) = capture_quoted_path(caps, [1, 2, 3]);
            // `path[: path.rfind("/index")] + path[0]`: the content before the
            // last `/index`, closed with the opening quote
            let path_full = format!("{quote}{inner}{quote}");
            let new_path = match path_full.rfind("/index") {
                Some(pos) => format!("{}{quote}", &path_full[..pos]),
                None => path_full.clone(),
            };
            format!("require({new_path})")
        })
        .into_owned()
}

/// `relative_path_to_module_path(url, path_rel)`: convert the relative path
/// into a module path, which is more generic and fancy.
pub fn relative_path_to_module_path(url: &str, path_rel: &str) -> OdooResult<String> {
    let url_split: Vec<&str> = url.split('/').collect();
    let path_rel_split: Vec<&str> = path_rel.split('/').collect();
    let nb_back = path_rel_split.iter().filter(|v| **v == "..").count() + 1;
    let mut result: Vec<&str> = url_split[..url_split.len().saturating_sub(nb_back)].to_vec();
    result.extend(path_rel_split.iter().filter(|v| **v != ".." && **v != ".").copied());
    url_to_module_path(&result.join("/"))
}

static ODOO_MODULE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^\s*/(?:\*|/).*@odoo-module(?P<ignore>\s+ignore)?(?:\s+alias=(?P<alias>[^\s*]+))?(?:\s+default=(?P<default>[\w$]+))?",
    )
    .unwrap()
});

/// `is_odoo_module(url, content)`: detect if the file is a native odoo
/// module, by looking for a comment containing `@odoo-module`.
pub fn is_odoo_module(url: &str, content: &str) -> bool {
    let result = ODOO_MODULE_RE.captures(content);
    if result.as_ref().and_then(|c| c.name("ignore")).is_some() {
        return false;
    }
    let addon = url.split('/').nth(1).unwrap_or("");
    if url.starts_with(&format!("/{addon}/static/src")) || url.starts_with(&format!("/{addon}/static/tests")) {
        return true;
    }
    result.is_some()
}

/// `get_aliased_odoo_define_content(module_path, content)`: the alias module
/// to append to the source code, to allow smooth transition between the new
/// system and the legacy one.
pub fn get_aliased_odoo_define_content(module_path: &str, content: &str) -> Option<String> {
    let matchobj = ODOO_MODULE_RE.captures(content)?;
    let alias = matchobj.name("alias")?.as_str();
    Some(if matchobj.name("default").is_some() {
        format!(
            "\nodoo.define(`{alias}`, ['{module_path}'], function (require) {{\n                        return require('{module_path}');\n                        }});\n"
        )
    } else {
        format!(
            "\nodoo.define(`{alias}`, ['{module_path}'], function (require) {{\n                        return require('{module_path}')[Symbol.for(\"default\")];\n                        }});\n"
        )
    })
}

/// `convert_as(val)`: `" b as y "` → `" y :  b"` (the spaces of the source
/// are kept, exactly like the Python `str.split(" as ")`).
pub fn convert_as(val: &str) -> String {
    let parts: Vec<&str> = val.split(" as ").collect();
    if parts.len() < 2 {
        val.to_string()
    } else {
        let mut reversed = parts.clone();
        reversed.reverse();
        format!("{}: {}", reversed[0], reversed[1])
    }
}

/// `remove_as(val)`: `" b as y "` → `" b"`.
pub fn remove_as(val: &str) -> String {
    let parts: Vec<&str> = val.split(" as ").collect();
    if parts.len() < 2 {
        val.to_string()
    } else {
        parts[0].to_string()
    }
}

/// The quoted path of a capture built from three alternatives (one per quote
/// character), `groups` being the indices of the inner path groups.
fn capture_quoted_path(caps: &Captures, groups: [usize; 3]) -> (char, String) {
    for (quote, index) in [('"', groups[0]), ('\'', groups[1]), ('`', groups[2])] {
        if let Some(m) = caps.get(index) {
            return (quote, m.as_str().to_string());
        }
    }
    unreachable!("a quoted path alternative always matches one inner group")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value as Json;

    /// Expectations generated with the Python implementation.
    #[test]
    fn url_to_module_path_matches_python() {
        for (url, want) in [
            ("/web/static/src/core/utils.js", Some("@web/core/utils")),
            ("/web/static/lib/libfile.js", Some("@web/../lib/libfile")),
            ("/web/static/tests/a/b.test.js", Some("@web/../tests/a/b.test")),
            ("/web/static/src/core/views/index.js", Some("@web/core/views")),
            ("/web/static/src/a/index", Some("@web/a")),
            ("/bad/url.js", None),
        ] {
            let got = url_to_module_path(url).ok();
            assert_eq!(got.as_deref(), want, "url {url:?}");
        }
    }

    /// Full transpilation outputs generated with the Python implementation.
    #[test]
    fn transpile_javascript_matches_python() {
        let cases: Vec<(&str, &str, Json)> = vec![
            ("/web/static/src/core/utils.js", "import { clamp } from \"./numbers\";\nimport { format } from \"./strings\";\nexport function someFunction(a) {\n    return format(clamp(a));\n}\nexport class SomeClass {}\nexport const CONST = 3;\nexport let mutable = \"x\";\n", serde_json::json!("odoo.define('@web/core/utils', ['@web/core/numbers', '@web/core/strings'], function (require) {\n'use strict';\nlet __exports = {};\nconst { clamp } = require(\"@web/core/numbers\");\nconst { format } = require(\"@web/core/strings\");\n__exports.someFunction = someFunction; function someFunction(a) {\n    return format(clamp(a));\n}\nconst SomeClass = __exports.SomeClass = class SomeClass {}\nconst CONST = __exports.CONST = 3;\nlet mutable = __exports.mutable = \"x\";\n\nreturn __exports;\n});\n")),
            ("/web/static/src/core/imports.js", "import Component from \"component_thing\";\nimport { a, b, c as x } from \"some/path\";\nimport something, { d, e } from \"@web/core/utils\";\nimport { _t } from \"@web/core/l10n/translation\";\nimport * as full from \"other/path\";\nimport something2, * as star from \"mod/path\";\nimport \"some/direct/path\";\nexport { a, b as y } from \"path/to.js\";\nexport * from \"star/path.js\";\n", serde_json::json!("odoo.define('@web/core/imports', ['component_thing', 'some/path', '@web/core/utils', '@web/core/l10n/translation', 'other/path', 'mod/path', 'some/direct/path', 'path/to.js', 'star/path.js'], function (require) {\n'use strict';\nlet __exports = {};\nconst Component = require(\"component_thing\");\nconst { a, b, c: x } = require(\"some/path\");\nconst { [Symbol.for(\"default\")]: something, d, e } = require(\"@web/core/utils\");\nconst { appTranslateFn } = require(\"@web/core/l10n/translation\");const _t = (str, ...args) => appTranslateFn(str, \"web\", ...args);\nconst full = require(\"other/path\");\nconst star = require(\"mod/path\");\nconst something2 = star[Symbol.for(\"default\")];\nrequire(\"some/direct/path\");\n{const { a, b} = require(\"path/to.js\");Object.assign(__exports, { a, y :  b})};\nObject.assign(__exports, require(\"star/path.js\"));\n\nreturn __exports;\n});\n")),
            ("/web/static/src/views/complex.js", "import { DefaultExport } from \"./default_source\";\nimport legacy from \"web.Legacy\";\nexport default class Main extends DefaultExport {}\nexport default function helper() {}\n", serde_json::json!("odoo.define('@web/views/complex', ['@web/views/default_source', 'web.Legacy'], function (require) {\n'use strict';\nlet __exports = {};\nconst { DefaultExport } = require(\"@web/views/default_source\");\nconst legacy = require(\"web.Legacy\");\nconst Main = __exports[Symbol.for(\"default\")] = class Main extends DefaultExport {}\n__exports[Symbol.for(\"default\")] = helper; function helper() {}\n\nreturn __exports;\n});\n")),
            ("/web/static/src/model/foo.js", "/** @odoo-module alias=web.Foo **/\nimport { something } from \"./other\";\nexport default something;\n", serde_json::json!("odoo.define('@web/model/foo', ['@web/model/other'], function (require) {\n'use strict';\nlet __exports = {};\n/** @odoo-module alias=web.Foo **/\nconst { something } = require(\"@web/model/other\");\n__exports[Symbol.for(\"default\")] = something;\n\nreturn __exports;\n});\n\nodoo.define(`web.Foo`, ['@web/model/foo'], function (require) {\n                        return require('@web/model/foo')[Symbol.for(\"default\")];\n                        });\n")),
            ("/web/static/src/model/bar.js", "/** @odoo-module alias=web.Bar default=false **/\nexport default { z: 1 };\n", serde_json::json!("odoo.define('@web/model/bar', [], function (require) {\n'use strict';\nlet __exports = {};\n/** @odoo-module alias=web.Bar default=false **/\n__exports[Symbol.for(\"default\")] = { z: 1 };\n\nreturn __exports;\n});\n\nodoo.define(`web.Bar`, ['@web/model/bar'], function (require) {\n                        return require('@web/model/bar');\n                        });\n")),
            ("/web/static/tests/core/utils.test.js", "import { expect } from \"@odoo/hoot\";\nimport { _t } from \"@web/core/l10n/translation\";\ntest(\"x\", () => { expect(_t(\"hi\")).toBe(\"hi\"); });\n", serde_json::json!("odoo.define('@web/../tests/core/utils.test', ['@odoo/hoot', '@web/core/l10n/translation'], function (require) {\n'use strict';\nlet __exports = {};\nconst { expect } = require(\"@odoo/hoot\");\nconst { _t } = require(\"@web/core/l10n/translation\");\ntest(\"x\", () => { expect(_t(\"hi\")).toBe(\"hi\"); });\n\nreturn __exports;\n});\n")),
            ("/web/static/src/core/require_relative.js", "const x = require(\"./deps/index\");\nconst y = require(\"./other\");\nconst z = require(\"absolute\");\n", serde_json::json!("odoo.define('@web/core/require_relative', ['@web/core/deps', '@web/core/other', 'absolute'], function (require) {\n'use strict';\nlet __exports = {};\nconst x = require(\"@web/core/deps\");\nconst y = require(\"@web/core/other\");\nconst z = require(\"absolute\");\n\nreturn __exports;\n});\n")),
            ("/web/static/src/core/t_fn.js", "import { appTranslateFn } from \"@web/core/l10n/translation\";\nconst { _t } = require(\"@web/core/l10n/translation\");\nexport function f(s) { return _t(s); }\n", serde_json::json!("odoo.define('@web/core/t_fn', ['@web/core/l10n/translation'], function (require) {\n'use strict';\nlet __exports = {};\nconst { appTranslateFn } = require(\"@web/core/l10n/translation\");\nconst { __not_defined__ } = require(\"@web/core/l10n/translation\");const _t = (str, ...args) => appTranslateFn(str, \"web\", ...args);\n__exports.f = f; function f(s) { return _t(s); }\n\nreturn __exports;\n});\n")),
        ];
        for (url, content, want) in cases {
            let got = transpile_javascript(url, content).unwrap();
            assert_eq!(Json::from(got.as_str()), want, "url {url:?}");
        }
    }

    /// `is_odoo_module` expectations generated with the Python implementation.
    #[test]
    fn is_odoo_module_matches_python() {
        for (url, content, want) in [
            ("/web/static/src/x.js", "/** @odoo-module **/\nlet a=1;", true),
            ("/somewhere/else.js", "/** @odoo-module **/\nlet a=1;", true),
            ("/web/static/src/y.js", "/** @odoo-module ignore **/\nlet a=1;", false),
            ("/web/static/src/z.js", "/** @odoo-module alias=web.Z default=false **/\nlet a=1;", true),
            ("/web/static/src/w.js", "let a=1;", true),
        ] {
            assert_eq!(is_odoo_module(url, content), want, "url {url:?}");
        }
    }

    #[test]
    fn helpers() {
        assert_eq!(convert_as(" a, b"), " a, b");
        // " b as y ".split(" as ") → [" b", " y "], reversed → "y :  b"
        assert_eq!(convert_as(" b as y "), "y :  b");
        assert_eq!(remove_as(" b as y "), " b");
        assert_eq!(remove_as(" plain "), " plain ");
        assert_eq!(
            wrap_with_odoo_define("@web/x", &IndexSet::from(["a".to_string(), "b".to_string()]), "BODY"),
            "odoo.define('@web/x', ['a', 'b'], function (require) {\n'use strict';\nlet __exports = {};\nBODY\nreturn __exports;\n});\n"
        );
        // relative paths: "../c" goes one folder up from b.js, "./c" stays
        assert_eq!(relative_path_to_module_path("/web/static/src/a/b.js", "../c").unwrap(), "@web/c");
        assert_eq!(relative_path_to_module_path("/web/static/src/a/b.js", "./c").unwrap(), "@web/a/c");
    }
}
