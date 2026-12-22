//! Port of `odoo/addons/base/models/ir_module.py` -- the module-level helpers
//! (unit base-ir-module).
//!
//! The unit also ports, one submodule per Python file:
//! - `ir_module.py` classes: [`category::IrModuleCategory`],
//!   [`module::IrModuleModule`], [`dependency::IrModuleModuleDependency`] and
//!   [`dependency::IrModuleModuleExclusion`];
//! - `wizard/base_module_update.py` → [`base_module_update`];
//! - `wizard/base_module_upgrade.py` → [`base_module_upgrade`];
//! - `wizard/base_module_uninstall.py` → [`base_module_uninstall`];
//! - `report/report_base_report_irmodulereference.py` →
//!   [`report_irmodulereference`].

#[path = "ir_module/base_module_update.rs"]
pub mod base_module_update;
#[path = "ir_module/base_module_upgrade.rs"]
pub mod base_module_upgrade;
#[path = "ir_module/base_module_uninstall.rs"]
pub mod base_module_uninstall;
#[path = "ir_module/category.rs"]
pub mod category;
#[path = "ir_module/dependency.rs"]
pub mod dependency;
#[path = "ir_module/module.rs"]
pub mod module;
#[path = "ir_module/report_irmodulereference.rs"]
pub mod report_irmodulereference;

use std::path::Path;
use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::prelude::*;

/// `_logger = logging.getLogger(__name__)` -- the target every log call of the
/// unit uses.
pub const LOGGER: &str = "odoo.addons.base.models.ir_module";

/// `ACTION_DICT` (ir_module.py:38): the action dictionary returned by the
/// install / upgrade / uninstall buttons, extended with `name` by each caller.
pub fn action_dict() -> Object {
    vals! {
        "view_mode": "form",
        "res_model": "base.module.upgrade",
        "target": "new",
        "type": "ir.actions.act_window",
    }
}

/// `backup(path, raise_exception=True)` (ir_module.py:46): move ``path`` to
/// ``path~N`` (the first name that does not exist yet) and return the new
/// name. `None` when the path does not exist and ``raise_exception`` is
/// false; `OSError` when it does not exist and the flag is true.
pub fn backup(path: &str, raise_exception: bool) -> OdooResult<Option<String>> {
    let path = normpath(path);
    if !Path::new(&path).exists() {
        if !raise_exception {
            return Ok(None);
        }
        return Err(OdooError::internal("path does not exists"));
    }
    let mut cnt = 1;
    loop {
        let bck = format!("{path}~{cnt}");
        if !Path::new(&bck).exists() {
            // shutil.move(path, bck)
            std::fs::rename(&path, &bck).map_err(|e| {
                OdooError::internal(format!("cannot move {path} to {bck}: {e}"))
            })?;
            return Ok(Some(bck));
        }
        cnt += 1;
    }
}

/// `os.path.normpath` for the paths `backup` works on (no network paths
/// involved; forward slashes normalized to the platform separator, `..` and
/// `.` segments resolved like the Python function does).
fn normpath(path: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    let mut parts: Vec<&str> = Vec::new();
    let mut absolute = false;
    for segment in path.split(['/', '\\']) {
        match segment {
            "" => absolute = parts.is_empty(),
            "." => {}
            ".." => {
                if !parts.is_empty() && *parts.last().expect("parts checked") != ".." {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join(&sep.to_string());
    if absolute {
        format!("{sep}{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/// The body of the `assert_log_admin_access` decorator (ir_module.py:61):
/// check that the calling user is an administrator and log the call. Raises
/// an AccessDenied error if the user does not have administrator privileges,
/// according to `user._is_admin()`.
pub async fn check_admin_access(recs: &Records, method_name: &str) -> OdooResult<()> {
    let user = recs.env().user();
    // Python: `origin = request.httprequest.remote_addr if request else 'n/a'`
    let origin = match odoo_http::root::request_opt() {
        Some(request) => request.remote_addr().unwrap_or_else(|| "n/a".to_string()),
        None => "n/a".to_string(),
    };
    let display_names: Vec<String> = recs
        .sudo(true)
        .mapped("display_name")
        .await?
        .iter()
        .map(Value::py_repr)
        .collect();
    let login = user.get("login").await?;
    let log_data = (
        method_name,
        format!("[{}]", display_names.join(", ")),
        login.to_string(),
        recs.env().uid(),
        origin,
    );
    if !recs.env().is_admin().await? {
        log::warn!(
            target: LOGGER,
            "DENY access to module.{} on {} to user {} ID #{} via {}",
            log_data.0,
            log_data.1,
            log_data.2,
            log_data.3,
            log_data.4,
        );
        return Err(OdooError::access_denied());
    }
    log::info!(
        target: LOGGER,
        "ALLOW access to module.{} on {} to user {} #{} via {}",
        log_data.0,
        log_data.1,
        log_data.2,
        log_data.3,
        log_data.4,
    );
    Ok(())
}

/// `assert_log_admin_access(method)` (ir_module.py:61): decorator checking
/// that the calling user is an administrator, and logging the call.
///
/// Python wraps a bound method; the port generates the per-method wrapper
/// function with this macro (a `MethodFn` is a plain fn pointer and cannot
/// capture, so a closure over `method_name` / `method` cannot coerce).
/// The access check runs before the wrapped method, `super()` walks through
/// it untouched because the wrapper is only applied at registration time.
macro_rules! assert_log_admin_access {
    ($method_name:literal, $func:ident, $wrapper:ident) => {
        fn $wrapper<'a>(
            recs: &'a Records,
            args: &'a [Value],
            kwargs: &'a Object,
            cx: &'a mut MethodCtx,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<Ret>> + Send + 'a>> {
            Box::pin(async move {
                check_admin_access(recs, $method_name).await?;
                $func(recs, args, kwargs, cx).await
            })
        }
    };
}
pub(crate) use assert_log_admin_access;

/// `STATES` (ir_module.py:144): the states of a module.
pub fn states() -> Vec<(String, String)> {
    vec![
        ("uninstallable".to_string(), "Uninstallable".to_string()),
        ("uninstalled".to_string(), "Not Installed".to_string()),
        ("installed".to_string(), "Installed".to_string()),
        ("to upgrade".to_string(), "To be upgraded".to_string()),
        ("to remove".to_string(), "To be removed".to_string()),
        ("to install".to_string(), "To be installed".to_string()),
    ]
}

/// `XML_DECLARATION` (ir_module.py:154): the `<?xml version=` prologue in the
/// three encodings the module description file may use.
pub const XML_DECLARATION: [&[u8]; 3] = [
    b"<?xml version=",      // .encode('utf-8')
    b"\x00<\x00?\x00x\x00m\x00l\x00 \x00v\x00e\x00r\x00s\x00i\x00o\x00n\x00=",  // utf-16-be
    b"<\x00?\x00x\x00m\x00l\x00 \x00v\x00e\x00r\x00s\x00i\x00o\x00n\x00=\x00",  // utf-16-le
];

/// `DEP_STATES = STATES + [('unknown', 'Unknown')]` (ir_module.py:1044).
pub fn dep_states() -> Vec<(String, String)> {
    let mut states = states();
    states.push(("unknown".to_string(), "Unknown".to_string()));
    states
}

// ---------------------------------------------------------------------------
// textwrap.dedent, used by `get_values_from_terp` (the Python file imports it
// from the standard library; the port carries the exact semantics here so the
// terp mapping can be tested without a database).
// ---------------------------------------------------------------------------

/// `textwrap.dedent(text)`: remove any common leading whitespace from every
/// line in the text (the Python 3.13 implementation: the indents are read
/// from every non-blank line -- the whitespace-only lines are emptied first,
/// and do not contribute to the margin), then the margin is stripped from
/// every line that starts with it.
pub fn dedent(text: &str) -> String {
    // `_whitespace_only_re.sub('', text)` -- a line of spaces/tabs becomes
    // empty, so it neither contributes to nor breaks the margin
    let text: String = text
        .split('\n')
        .map(|line| if is_space_tab_only(line) { "" } else { line })
        .collect::<Vec<_>>()
        .join("\n");
    // `_leading_whitespace_re.findall(text)` -- the `^[ \t]*` of every line
    // that has a non-whitespace character (blank lines do not match)
    let mut margin: Option<String> = None;
    for line in text.split('\n') {
        let stripped = line.trim_start_matches([' ', '\t']);
        if stripped.is_empty() {
            continue;
        }
        let indent = &line[..line.len() - stripped.len()];
        match &margin {
            None => margin = Some(indent.to_string()),
            Some(m) if indent.starts_with(m.as_str()) => {}
            Some(m) if m.as_str().starts_with(indent) => margin = Some(indent.to_string()),
            Some(m) => {
                // the longest common prefix of the margin and the indent
                let common = m
                    .char_indices()
                    .zip(indent.chars())
                    .take_while(|((_, x), y)| x == y)
                    .count();
                margin = Some(m[..common].to_string());
            }
        }
    }
    let Some(margin) = margin.filter(|m| !m.is_empty()) else {
        return text;
    };
    // `re.sub(r'(?m)^' + margin, '', text)` -- the margin is literal spaces
    // and tabs, so a prefix strip per line is the same substitution
    text.split('\n')
        .map(|line| line.strip_prefix(margin.as_str()).unwrap_or(line).to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `^[ \t]+$`: whether the line consists solely of spaces and tabs.
fn is_space_tab_only(line: &str) -> bool {
    !line.is_empty() && line.chars().all(|c| c == ' ' || c == '\t')
}

/// The `html.escape` of the `<pre><code>` fallback in `_get_desc` (the
/// `markupsafe.Markup('%s') % raw_description` interpolation escapes the
/// substituted text).
pub(crate) fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The model classes of this unit, in the order of the Python files:
/// `ir_module.py` (category, module, dependency, exclusion), then the three
/// wizards, then the report.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(category::IrModuleCategory),
        Arc::new(module::IrModuleModule),
        Arc::new(dependency::IrModuleModuleDependency),
        Arc::new(dependency::IrModuleModuleExclusion),
        Arc::new(base_module_update::BaseModuleUpdate),
        Arc::new(base_module_upgrade::BaseModuleUpgrade),
        Arc::new(base_module_uninstall::BaseModuleUninstall),
        Arc::new(report_irmodulereference::ReportBaseReportIrmodulereference),
    ]
}

// ---------------------------------------------------------------------------
// The `Ret` as a `Value` helper, shared by the submodules (dynamic calls
// return a `Ret`; the Python call sites expect the payload).
// ---------------------------------------------------------------------------

/// The `Ret` as a `Value` (an `internal` error for the other shapes).
pub(crate) trait RetExt {
    fn into_value(self) -> OdooResult<Value>;
}

impl RetExt for Ret {
    fn into_value(self) -> OdooResult<Value> {
        match self {
            Ret::Value(value) => Ok(value),
            Ret::None => Ok(null),
            Ret::Records(_) => Err(OdooError::internal("expected a value, got a recordset")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    
    // -----------------------------------------------------------------------
    // `backup` (ir_module.py:46-58).
    // -----------------------------------------------------------------------

    #[test]
    fn test_backup() {
        let dir = std::env::temp_dir().join(format!("odoo_ir_module_backup_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("module.py");
        std::fs::write(&path, b"one").expect("write");

        // a missing path returns None without the flag and raises with it
        let missing = dir.join("missing.py");
        assert_eq!(backup(missing.to_str().expect("utf8"), false).unwrap(), None);
        let err = backup(missing.to_str().expect("utf8"), true).unwrap_err();
        assert!(err.to_string().contains("path does not exists"), "{err}");

        // the file is moved to path~1
        let moved = backup(path.to_str().expect("utf8"), true).unwrap().expect("moved");
        assert!(moved.ends_with("module.py~1"), "{moved}");
        assert!(!path.exists());
        assert_eq!(std::fs::read(&moved).expect("read"), b"one");

        // a second backup takes ~2, then ~3
        std::fs::write(&path, b"two").expect("write again");
        assert!(backup(path.to_str().expect("utf8"), true).unwrap().expect("moved").ends_with("module.py~2"));

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    // -----------------------------------------------------------------------
    // `dedent` -- the textwrap.dedent semantics (the Python doctests of
    // textwrap apply: leading whitespace removed up to the common margin,
    // whitespace-only lines ignored for the margin).
    // -----------------------------------------------------------------------

    #[test]
    fn test_dedent() {
        // the expectations are the outputs of textwrap.dedent (Python 3.13)
        assert_eq!(dedent("    hello\n    world"), "hello\nworld");
        // the deeper indent of the second line wins over the first line's
        assert_eq!(dedent("  hello\n    world"), "hello\n  world");
        // whitespace-only lines are emptied and ignored for the margin
        assert_eq!(dedent("hello\n    \n  \tworld\n    "), "hello\n\n  \tworld\n");
        // mixed indents take the longest common prefix
        assert_eq!(dedent("    a\n  b"), "  a\nb");
        // no common margin (tabs and spaces share nothing): unchanged
        assert_eq!(dedent("\t\ta\n        b"), "\t\ta\n        b");
        // no margin at all: unchanged
        assert_eq!(dedent("a\nb"), "a\nb");
        // an empty string stays empty
        assert_eq!(dedent(""), "");
    }

    // -----------------------------------------------------------------------
    // `html_escape` (the Markup fallback of `_get_desc`).
    // -----------------------------------------------------------------------

    #[test]
    fn test_html_escape() {
        assert_eq!(html_escape("a < b & c > d"), "a &lt; b &amp; c &gt; d");
        assert_eq!(html_escape("<pre>x</pre>"), "&lt;pre&gt;x&lt;/pre&gt;");
    }

    // -----------------------------------------------------------------------
    // The constants of the file (the STATES / DEP_STATES tuples and the
    // ACTION_DICT values).
    // -----------------------------------------------------------------------

    #[test]
    fn test_states_constants() {
        let states = states();
        assert_eq!(
            states.iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>(),
            vec!["uninstallable", "uninstalled", "installed", "to upgrade", "to remove", "to install"],
        );
        assert_eq!(states[1].1, "Not Installed");
        // DEP_STATES = STATES + [('unknown', 'Unknown')]
        let dep = dep_states();
        assert_eq!(dep.len(), states.len() + 1);
        assert_eq!(dep.last().expect("non-empty"), &("unknown".to_string(), "Unknown".to_string()));
        // ACTION_DICT
        let action = action_dict();
        assert_eq!(action.get("view_mode").and_then(Value::as_str), Some("form"));
        assert_eq!(action.get("res_model").and_then(Value::as_str), Some("base.module.upgrade"));
        assert_eq!(action.get("target").and_then(Value::as_str), Some("new"));
        assert_eq!(action.get("type").and_then(Value::as_str), Some("ir.actions.act_window"));
        assert_eq!(XML_DECLARATION[0], b"<?xml version=");
    }

    /// `defs()` lists the eight model classes of the unit, in the order of the
    /// Python files.
    #[test]
    fn test_defs_order() {
        let defs = defs();
        assert_eq!(defs.len(), 8);
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name).collect();
        assert_eq!(
            names,
            vec![
                Some("ir.module.category".to_string()),
                Some("ir.module.module".to_string()),
                Some("ir.module.module.dependency".to_string()),
                Some("ir.module.module.exclusion".to_string()),
                Some("base.module.update".to_string()),
                Some("base.module.upgrade".to_string()),
                Some("base.module.uninstall".to_string()),
                Some("report.base.report_irmodulereference".to_string()),
            ]
        );
    }

    /// A registry with the models of this unit, built from the `ModelDef`s --
    /// the fixture the method-level tests use (no database involved). A stub
    /// `res.users` (the model of `env.user()`) and a `display_name` field on
    /// every class stand for the BaseModel machinery.
    pub(crate) fn test_registry() -> Arc<odoo_orm::environments::Environment> {
        use std::collections::BTreeMap;
        let mut registry = odoo_orm::registry::Registry::init("test_db_ir_module", Vec::new());
        for def in defs() {
            let meta = def.meta();
            let name = meta.name.clone().expect("defining ModelDef");
            let mut class = odoo_orm::model_class::ModelClass::new(name.clone(), meta);
            class.fields.insert("id".into(), FieldDef::id());
            for field in def.fields() {
                let mut field = field;
                field.setup_attrs(&name, &field.name.clone());
                class.fields.insert(field.name.clone(), field);
            }
            // the display_name the admin-access wrapper logs
            class.fields.insert("display_name".into(), FieldDef::char("display_name"));
            // group the methods by name, then build one chain per name (this
            // unit defines every model once, so each chain holds one method)
            let mut by_name: BTreeMap<&'static str, Vec<Method>> = BTreeMap::new();
            for method in def.methods() {
                by_name.entry(method.name).or_default().push(method);
            }
            for (name, mut methods) in by_name {
                let derived_first: Vec<Method> = methods.drain(..).rev().collect();
                class.methods.insert(
                    name.to_string(),
                    Arc::new(odoo_orm::model_class::MethodChain::from_methods(derived_first)),
                );
            }
            registry.set_model(&name, Arc::new(class));
        }
        // the model of env.user(), with the login the wrapper logs
        let mut users = odoo_orm::model_class::ModelClass::new(
            "res.users",
            ModelMeta::new("res.users").description("User"),
        );
        users.fields.insert("id".into(), FieldDef::id());
        users.fields.insert("login".into(), FieldDef::char("login"));
        registry.set_model("res.users", Arc::new(users));
        // an `ir.default` whose `_get_model_defaults` returns an empty dict --
        // the cache writes consult it (the same stub the ORM tests use)
        let mut ir_default = odoo_orm::model_class::ModelClass::new(
            "ir.default",
            ModelMeta::new("ir.default").description("Default"),
        );
        ir_default.methods.insert(
            "_get_model_defaults".to_string(),
            Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(
                "_get_model_defaults",
                ir_default_get_model_defaults,
            )])),
        );
        registry.set_model("ir.default", Arc::new(ir_default));
        Arc::new(odoo_orm::environments::Environment::detached(Arc::new(registry)))
    }

    /// `_get_model_defaults` of the fixture `ir.default`: no defaults.
    #[cfg(test)]
    fn ir_default_get_model_defaults<'a>(
        _recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<Ret>> + Send + 'a>> {
        Box::pin(async { Ok(Ret::Value(Value::Object(Object::new()))) })
    }

    /// `_state_update` refuses to recurse below level 1
    /// (ir_module.py:378-379) -- the recursion guard that backs the dependency
    /// cycle check.
    #[tokio::test]
    async fn test_state_update_recursion_guard() {
        let env = test_registry();
        let recs = env.model("ir.module.module");
        let (func, chain) = module::state_update_fn();
        let mut cx = MethodCtx::new(chain, 0);
        let err = func(&recs, &[v!("to install"), v!([v!(["uninstalled"])])], &vals! {"level": 0}, &mut cx)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Recursion error in modules dependencies!"), "{err}");
        // an empty recordset at a healthy level does nothing and succeeds
        let ret = func(&recs, &[v!("to install"), v!([v!(["uninstalled"])])], &vals! {"level": 100}, &mut cx)
            .await
            .unwrap();
        assert!(matches!(ret, Ret::None));
    }
}
