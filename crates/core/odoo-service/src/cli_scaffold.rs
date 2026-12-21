//! Port of `odoo/cli/scaffold.py` (unit: cli-db).
//!
//! The Python `Scaffold` command renders one of the module templates of
//! `odoo/cli/templates/` (a Jinja2 environment with the `snake`/`pascal`
//! filters) into a new module directory. The templates are copied into the
//! repository (`src/cli_scaffold/templates/`) and embedded with
//! `include_bytes!`: the Python source tree is read-only and not shipped.
//! The rendering goes through `odoo_tools::rendering_tools`, whose
//! inline-template renderer covers the `{{ expression }}` subset only — the
//! `{%- set -%}` / `{% for %}` statements and the `|snake`, `|pascal` and
//! `|format` filters that five of the built-in templates use fail loudly
//! ([`render_template_string`]; see the status file for the exact list).

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

// Nothing of the prelude is used by this command; the glob import is the
// file header convention of the port.
#[allow(unused_imports)]
use odoo::prelude::*;

use crate::cli_command::{format_help, parse_args, prog_for, ArgSpec};

/// The `description` of the Python `Scaffold` command (`cleandoc(__doc__)`).
const DESCRIPTION: &str = "Generates an Odoo module skeleton.";

/// The extensions that get rendered (`render_to`: `if ext not in
/// ('.py', '.xml', '.csv', '.js', '.rst', '.html', '.template')` — the
/// rendered files, everything else is copied verbatim).
const RENDER_EXTENSIONS: &[&str] = &[".py", ".xml", ".csv", ".js", ".rst", ".html", ".template"];

// ---------------------------------------------------------------------------
// The built-in templates (`builtins()` in the Python source: the templates
// directory of odoo/cli/, copied into src/cli_scaffold/templates/)
// ---------------------------------------------------------------------------

/// The embedded files of the `default` builtin template, in walk order
/// (sorted; `os.walk` has no defined order).
static DEFAULT_TEMPLATE: &[(&str, &[u8])] = &[
    ("__init__.py.template", include_bytes!("cli_scaffold/templates/default/__init__.py.template")),
    ("__manifest__.py.template", include_bytes!("cli_scaffold/templates/default/__manifest__.py.template")),
    (
        "controllers/__init__.py.template",
        include_bytes!("cli_scaffold/templates/default/controllers/__init__.py.template"),
    ),
    (
        "controllers/controllers.py.template",
        include_bytes!("cli_scaffold/templates/default/controllers/controllers.py.template"),
    ),
    ("demo/demo.xml.template", include_bytes!("cli_scaffold/templates/default/demo/demo.xml.template")),
    (
        "models/__init__.py.template",
        include_bytes!("cli_scaffold/templates/default/models/__init__.py.template"),
    ),
    (
        "models/models.py.template",
        include_bytes!("cli_scaffold/templates/default/models/models.py.template"),
    ),
    (
        "security/ir.model.access.csv.template",
        include_bytes!("cli_scaffold/templates/default/security/ir.model.access.csv.template"),
    ),
    (
        "views/templates.xml.template",
        include_bytes!("cli_scaffold/templates/default/views/templates.xml.template"),
    ),
    (
        "views/views.xml.template",
        include_bytes!("cli_scaffold/templates/default/views/views.xml.template"),
    ),
];

/// The embedded files of the `theme` builtin template.
static THEME_TEMPLATE: &[(&str, &[u8])] = &[
    ("__init__.py.template", include_bytes!("cli_scaffold/templates/theme/__init__.py.template")),
    ("__manifest__.py.template", include_bytes!("cli_scaffold/templates/theme/__manifest__.py.template")),
    ("demo/pages.xml.template", include_bytes!("cli_scaffold/templates/theme/demo/pages.xml.template")),
    (
        "static/src/scss/custom.scss.template",
        include_bytes!("cli_scaffold/templates/theme/static/src/scss/custom.scss.template"),
    ),
    ("views/options.xml.template", include_bytes!("cli_scaffold/templates/theme/views/options.xml.template")),
    ("views/snippets.xml.template", include_bytes!("cli_scaffold/templates/theme/views/snippets.xml.template")),
];

/// The builtin templates (`os.listdir(builtins())`; the `base` directory the
/// epilog excludes does not exist in Odoo 20 either).
static BUILTIN_TEMPLATES: &[(&str, &[(&str, &[u8])])] =
    &[("default", DEFAULT_TEMPLATE), ("theme", THEME_TEMPLATE)];

/// The names for the epilog ("Built-in templates available are: ...").
pub fn builtin_template_names() -> Vec<&'static str> {
    BUILTIN_TEMPLATES.iter().map(|(name, _)| *name).collect()
}

// ---------------------------------------------------------------------------
// snake / pascal — the jinja2 filters of the module env
// ---------------------------------------------------------------------------

/// Python's `\w`: a word character (the `\B` of the snake regex).
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `snake(s)`: snake cases `s` — insert a space before each uppercase
/// character preceded by a non-uppercase word character
/// (`re.sub(r'(?<=[^A-Z])\B([A-Z])', r' \1', s)`; the `regex` crate has no
/// lookbehind, the rule is spelled out), then lowercase everything, split on
/// whitespace and join with `'_'`.
pub fn snake(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut spaced = String::with_capacity(s.len() + 8);
    for (i, &ch) in chars.iter().enumerate() {
        if i > 0 && ch.is_ascii_uppercase() && is_word(chars[i - 1]) && !chars[i - 1].is_ascii_uppercase() {
            spaced.push(' ');
        }
        spaced.push(ch);
    }
    spaced.to_lowercase().split_whitespace().collect::<Vec<_>>().join("_")
}

/// `str::capitalize`: the first character upper, the rest lower.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str().to_lowercase().as_str(),
        None => String::new(),
    }
}

/// `pascal(s)`: every `[_\s]+` run becomes a word separator, each word is
/// capitalized and all of them are joined.
pub fn pascal(s: &str) -> String {
    s.split(|c: char| c == '_' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(capitalize)
        .collect()
}

// ---------------------------------------------------------------------------
// directory()
// ---------------------------------------------------------------------------

/// `os.path.expanduser`: a leading `~` becomes the home directory (`HOME`,
/// then `USERPROFILE`).
fn expanduser(p: &str) -> String {
    if p == "~" || p.starts_with("~/") || p.starts_with("~\\") {
        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            return format!("{home}{}", &p[1..]);
        }
    }
    p.to_string()
}

/// `os.path.expandvars`: `%VAR%` occurrences are replaced by the environment
/// variable, missing variables are kept as they are (the Windows form; on
/// POSIX `$VAR`/`${VAR}`).
#[cfg(windows)]
fn expandvars(p: &str) -> String {
    let mut result = String::with_capacity(p.len());
    let mut rest = p;
    while let Some((before, after)) = rest.split_once('%') {
        result.push_str(before);
        match after.split_once('%') {
            Some((name, after)) => {
                match std::env::var(name) {
                    Ok(value) => result.push_str(&value),
                    // an unfinished reference is kept, like Python does
                    Err(_) => result.push_str(&format!("%{name}%")),
                }
                rest = after;
            }
            None => {
                result.push('%');
                rest = after;
            }
        }
    }
    result.push_str(rest);
    result
}

/// `os.path.expandvars`: `$VAR` and `${VAR}` occurrences (the POSIX form).
#[cfg(unix)]
fn expandvars(p: &str) -> String {
    let mut result = String::with_capacity(p.len());
    let mut rest = p;
    'outer: while let Some((before, after)) = rest.split_once('$') {
        result.push_str(before);
        if let Some(braced) = after.strip_prefix('{') {
            if let Some((name, after)) = braced.split_once('}') {
                if let Ok(value) = std::env::var(name) {
                    result.push_str(&value);
                    rest = after;
                    continue;
                }
                rest = &after[1 + name.len() + 1..];
                continue;
            }
        }
        let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if name.is_empty() {
            result.push('$');
            rest = after;
            continue 'outer;
        }
        if let Ok(value) = std::env::var(&name) {
            result.push_str(&value);
        } else {
            result.push_str(&name);
        }
        rest = &after[name.len()..];
    }
    result.push_str(rest);
    result
}

/// `directory(p, create=False)`: expanduser + expandvars + abspath; the
/// directory is created when `create`; a non-directory is the
/// `sys.exit("%s is not a directory" % p)` error (printed on stderr,
/// exit code 1).
pub fn directory(p: &str, create: bool) -> OdooResult<String> {
    let expanded = crate::cli_command::abspath(&expandvars(&expanduser(p)));
    if create && !Path::new(&expanded).exists() {
        // os.makedirs(expanded) — all the missing parents
        std::fs::create_dir_all(&expanded)?;
    }
    if !Path::new(&expanded).is_dir() {
        return Err(OdooError::internal(format!("{p} is not a directory")));
    }
    Ok(expanded)
}

// ---------------------------------------------------------------------------
// template — the jinja2 rendering
// ---------------------------------------------------------------------------

/// `env.from_string(source).render(params)`: the `jinja2.Environment` of the
/// Python module, with the [`snake`]/[`pascal`] filters. The Rust renderer
/// (`odoo_tools::rendering_tools`) covers the `{{ expression }}` subset only;
/// the built-in templates that use the jinja2 *statements* (`{%- set -%}`,
/// `{% for %}`) or the `|snake` / `|pascal` / `|format` filters fail loudly
/// here (the `models.py`, `controllers.py`, `demo.xml`, `ir.model.access.csv`
/// and `views.xml` templates of the `default` template; see the status file).
fn render_template_string(source: &str, params: &mut Object) -> OdooResult<String> {
    if source.contains("{%") {
        todo!(
            "TODO(port): scaffold.py:73 jinja2 statement blocks ({{%- set -%}}, {{% for %}}) \
             — odoo_tools::rendering_tools covers the {{{{ expression }}}} subset only"
        )
    }
    let instructions = odoo_tools::rendering_tools::parse_inline_template(source);
    for (_, expression, _) in &instructions {
        if expression.contains('|') {
            todo!(
                "TODO(port): scaffold.py:74 jinja2 filters (|snake, |pascal, |format) — \
                 odoo_tools::rendering_tools evaluates bare expressions only"
            )
        }
    }
    odoo_tools::rendering_tools::render_inline_template(&instructions, params)
}

/// `os.path.splitext` on the last path component (a leading dot is not a
/// separator).
fn splitext(path: &str) -> (&str, &str) {
    let basename_start = path.rfind(['/', '\\']).map_or(0, |index| index + 1);
    let basename = &path[basename_start..];
    match basename.rfind('.') {
        Some(index) if index > 0 => {
            let offset = basename_start + index;
            (&path[..offset], &path[offset..])
        }
        _ => (path, ""),
    }
}

/// `os.path.relpath(path, start)`: the route from `start` to `path`, with
/// `..` segments when `path` is outside `start`. Like the Python function,
/// both paths are anchored to the current directory first (a relative
/// `path` and an absolute `start` would otherwise never share a prefix).
fn relpath(path: &Path, start: &Path) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    let path = if path.is_absolute() { path.to_path_buf() } else { cwd.join(path) };
    let start = if start.is_absolute() { start.to_path_buf() } else { cwd.join(start) };
    let path_components: Vec<_> = path.components().collect();
    let start_components: Vec<_> = start.components().collect();
    let mut common = 0usize;
    while common < path_components.len()
        && common < start_components.len()
        && path_components[common] == start_components[common]
    {
        common += 1;
    }
    let mut result = PathBuf::new();
    for _ in common..start_components.len() {
        result.push("..");
    }
    for component in &path_components[common..] {
        result.push(component.as_os_str());
    }
    if result.as_os_str().is_empty() {
        ".".to_string()
    } else {
        result.to_string_lossy().to_string()
    }
}

/// `class template` — a builtin template name or the path to a template
/// directory.
#[derive(Debug)]
pub struct Template {
    /// The `id`: the identifier the template was built with.
    pub id: String,
    /// The directory of a custom (on-disk) template; `None` for the embedded
    /// builtins (the Python `builtins()` directory is replaced by the
    /// embedded files).
    pub path: Option<PathBuf>,
}

impl fmt::Display for Template {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // __str__: self.id
        write!(f, "{}", self.id)
    }
}

impl Template {
    /// `template(identifier)`: is identifier a builtin? a directory? —
    /// anything else is the `sys.exit(f"{identifier} is not a valid module
    /// template")` error (printed on stderr, exit code 1).
    pub fn new(identifier: &str) -> OdooResult<Template> {
        if BUILTIN_TEMPLATES.iter().any(|(name, _)| *name == identifier) {
            return Ok(Template { id: identifier.to_string(), path: None });
        }
        let path = PathBuf::from(identifier);
        if path.is_dir() {
            return Ok(Template { id: identifier.to_string(), path: Some(path) });
        }
        Err(OdooError::internal(format!(
            "{identifier} is not a valid module template"
        )))
    }

    /// `files()`: lists the (local) path and content of all files in the
    /// template. The Python `os.walk` order is not defined; the port walks
    /// sorted for determinism.
    pub fn files(&self) -> OdooResult<Vec<(String, Vec<u8>)>> {
        match &self.path {
            None => Ok(BUILTIN_TEMPLATES
                .iter()
                .find(|(name, _)| *name == self.id)
                .map(|(_, files)| {
                    files
                        .iter()
                        .map(|(path, content)| (path.to_string(), content.to_vec()))
                        .collect()
                })
                .unwrap_or_default()),
            Some(path) => {
                let mut files = Vec::new();
                walk(path, &mut files)?;
                Ok(files)
            }
        }
    }

    /// `render_to(modname, directory, params=None)`: render this module
    /// template to `directory` with the provided rendering parameters.
    pub fn render_to(&self, modname: &str, directory: &Path, params: &Object) -> OdooResult<()> {
        // render_inline_template needs a mutable params (safe_eval writes the
        // names the template defines back into it)
        let mut params = params.clone();
        // overwrite with local: for path, content in self.files():
        for (path, content) in self.files()? {
            // path = env.from_string(path).render(params)
            let rendered_path = render_template_string(&path, &mut params)?;
            // local = os.path.relpath(path, self.path) — the builtin files
            // are already relative to the (virtual) template root
            let local = match &self.path {
                None => rendered_path,
                Some(root) => relpath(Path::new(&rendered_path), root),
            };
            // root, ext = os.path.splitext(local); strip .template extension
            let (root, ext) = splitext(&local);
            let ext = ext.to_string();
            let local = if ext == ".template" { root.to_string() } else { local };
            // dest = os.path.join(directory, modname, local)
            let dest = directory.join(modname).join(&local);
            // destdir = os.path.dirname(dest); if not os.path.exists(destdir):
            //     os.makedirs(destdir)
            if let Some(destdir) = dest.parent() {
                std::fs::create_dir_all(destdir)?;
            }
            let mut file = std::fs::File::create(&dest)?;
            if !RENDER_EXTENSIONS.contains(&ext.as_str()) {
                file.write_all(&content)?;
            } else {
                // env.from_string(content.decode('utf-8')).stream(params or
                // {}).dump(f, encoding='utf-8'); f.write(b'\n')
                let source = std::str::from_utf8(&content)
                    .map_err(|err| OdooError::internal(format!("invalid utf-8: {err}")))?;
                file.write_all(render_template_string(source, &mut params)?.as_bytes())?;
                file.write_all(b"\n")?;
            }
        }
        Ok(())
    }
}

/// The file list of `os.walk(path)`: the files of each directory, then its
/// subdirectories, depth-first (sorted for determinism). Like `os.walk`, the
/// yielded paths start with `dir` as it was given (relative or absolute).
fn walk(dir: &Path, files: &mut Vec<(String, Vec<u8>)>) -> OdooResult<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for entry in entries {
        if entry.is_dir() {
            walk(&entry, files)?;
        } else {
            let content = std::fs::read(&entry)?;
            files.push((entry.to_string_lossy().to_string(), content));
        }
    }
    Ok(())
}

/// `warn(message)`: print "WARNING:", message.
pub fn warn(message: &str) {
    println!("WARNING: {message}");
}

// ---------------------------------------------------------------------------
// Scaffold.run
// ---------------------------------------------------------------------------

/// The options and positionals of `Scaffold.run` (added to the parser in the
/// Python source; `%(default)s` is already substituted).
fn scaffold_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::opt(
            "template",
            Some('t'),
            "--template",
            "Use a custom module template, can be a template name or the path to a \
             module template (default: default)",
        ),
        ArgSpec::positional("name", "Name of the module to create"),
        ArgSpec::positional("dest", "Directory to create the module in (default: .)")
            .optional()
            .with_default("."),
    ]
}

/// The parser help (`--help` / no arguments), with the `epilog`.
fn scaffold_help(specs: &[ArgSpec]) -> String {
    let mut help = format_help(specs, &prog_for("scaffold"), DESCRIPTION);
    help.push('\n');
    // the epilog: "Built-in templates available are: %s" % ', '.join(...)
    help.push_str(&format!(
        "Built-in templates available are: {}\n",
        builtin_template_names().join(", ")
    ));
    help
}

/// `Scaffold.run(cmdargs)`.
pub async fn run(cmdargs: Vec<String>) -> i32 {
    let specs = scaffold_arg_specs();
    // if not cmdargs: sys.exit(parser.print_help()) — print_help() returns
    // None: the help on stdout, exit code 0.
    if cmdargs.is_empty() {
        print!("{}", scaffold_help(&specs));
        return 0;
    }
    // `-h/--help`: argparse prints the help on stdout and exits 0
    if cmdargs.iter().any(|arg| arg == "-h" || arg == "--help") {
        print!("{}", scaffold_help(&specs));
        return 0;
    }
    let args = match parse_args(&specs, &cmdargs) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };

    // args.template: `-t/--template`, `type=template`, default
    // `template('default')` — the conversion happens at parse time in Python
    // (an invalid identifier exits 1 there).
    let template = match Template::new(args.str("template").unwrap_or("default")) {
        Ok(template) => template,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };
    let name = args.str("name").unwrap_or_default().to_string();
    let dest = args.str("dest").unwrap_or(".").to_string();

    // args.template.render_to(snake(args.name), directory(args.dest, create=True),
    //                         {'name': args.name})
    let directory = match directory(&dest, true) {
        Ok(directory) => directory,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };
    let mut params = Object::new();
    params.insert("name".to_string(), Value::from(name.as_str()));
    match template.render_to(&snake(&name), Path::new(&directory), &params) {
        Ok(()) => 0,
        // Python: an uncaught exception prints the traceback and exits 1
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

    /// A unique temporary directory (tempfile is not a dependency of the
    /// crate; the tests of the other commands use the same pattern).
    fn tempdir(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "odoo_cli_scaffold_{name}_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn snake_cases_the_name() {
        assert_eq!(snake("FooBar"), "foo_bar");
        assert_eq!(snake("foo"), "foo");
        assert_eq!(snake("my_module"), "my_module");
        // the uppercase run of FOOBar is not split ([^A-Z] before B fails)
        assert_eq!(snake("FOOBar"), "foobar");
        // a digit is a word character: the uppercase letter is split off
        assert_eq!(snake("MyModule2X"), "my_module2_x");
        assert_eq!(snake("My Module"), "my_module");
    }

    #[test]
    fn pascal_cases_the_name() {
        assert_eq!(pascal("my_module"), "MyModule");
        assert_eq!(pascal("foo bar_baz"), "FooBarBaz");
        assert_eq!(pascal("FooBar"), "Foobar"); // capitalize() lowers the rest
        assert_eq!(pascal(""), "");
    }

    #[test]
    fn template_resolution() {
        // the builtins
        assert!(Template::new("default").unwrap().path.is_none());
        assert!(Template::new("theme").unwrap().path.is_none());
        // a directory
        let root = tempdir("template_dir");
        let template = Template::new(root.to_string_lossy().as_ref()).unwrap();
        assert_eq!(template.path.as_deref(), Some(root.as_path()));
        // anything else
        let err = Template::new("nope")
            .unwrap_err()
            .to_string();
        assert_eq!(err, "nope is not a valid module template");
        let err = Template::new(root.join("missing").to_string_lossy().as_ref())
            .unwrap_err()
            .to_string();
        assert!(err.contains("is not a valid module template"), "{err}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn builtin_files_are_listed_in_walk_order() {
        let files = Template::new("default").unwrap().files().unwrap();
        assert_eq!(
            files.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(),
            [
                "__init__.py.template",
                "__manifest__.py.template",
                "controllers/__init__.py.template",
                "controllers/controllers.py.template",
                "demo/demo.xml.template",
                "models/__init__.py.template",
                "models/models.py.template",
                "security/ir.model.access.csv.template",
                "views/templates.xml.template",
                "views/views.xml.template",
            ]
        );
        // the manifest template keeps its content
        let manifest = &files[1].1;
        assert!(std::str::from_utf8(manifest).unwrap().contains("'name': \"{{ name }}\""));
        assert_eq!(Template::new("theme").unwrap().files().unwrap().len(), 6);
    }

    #[test]
    fn splitext_like_os_path() {
        assert_eq!(splitext("models.py.template"), ("models.py", ".template"));
        assert_eq!(splitext("views/views.xml.template"), ("views/views.xml", ".template"));
        assert_eq!(splitext("ir.model.access.csv"), ("ir.model.access", ".csv"));
        assert_eq!(splitext(".hidden"), (".hidden", ""));
        assert_eq!(splitext("no_ext"), ("no_ext", ""));
    }

    #[test]
    fn relpath_walks_up() {
        #[cfg(windows)]
        {
            assert_eq!(relpath(Path::new("C:\\a\\b\\c.py"), Path::new("C:\\a")), "b\\c.py");
            assert_eq!(relpath(Path::new("C:\\x\\y.py"), Path::new("C:\\a")), "..\\x\\y.py");
            assert_eq!(relpath(Path::new("C:\\a"), Path::new("C:\\a")), ".");
        }
        #[cfg(unix)]
        {
            assert_eq!(relpath(Path::new("/a/b/c.py"), Path::new("/a")), "b/c.py");
            assert_eq!(relpath(Path::new("/x/y.py"), Path::new("/a")), "../x/y.py");
            assert_eq!(relpath(Path::new("/a"), Path::new("/a")), ".");
        }
    }

    #[test]
    fn render_the_expressions_of_the_manifest() {
        let mut params = Object::new();
        params.insert("name".to_string(), Value::from("My Module"));
        // `{{ name }}` — the only construct of the manifest template
        let rendered = render_template_string("    'name': \"{{ name }}\",\n", &mut params).unwrap();
        assert_eq!(rendered, "    'name': \"My Module\",\n");
        // the inline renderer keeps the literal parts around the expressions
        let rendered = render_template_string("a {{ name }} b", &mut params).unwrap();
        assert_eq!(rendered, "a My Module b");
    }

    #[test]
    fn the_statement_templates_fail_loudly() {
        // the built-in templates that use `{%- set -%}` / `{% for %}` or a
        // filter are explicit todos (see the status file)
        let message = panic_message(|| {
            let mut params = Object::new();
            params.insert("name".to_string(), Value::from("m"));
            let _ = render_template_string("{%- set mod = name|snake -%}\nx", &mut params);
        });
        assert!(message.contains("statement blocks"), "{message}");

        let message = panic_message(|| {
            let mut params = Object::new();
            params.insert("name".to_string(), Value::from("m"));
            let _ = render_template_string("# class {{ name|snake }}(models.Model):", &mut params);
        });
        assert!(message.contains("jinja2 filters"), "{message}");
    }

    /// The message of a `todo!()` panic (a `&'static str` payload for a
    /// literal-only message, `String` otherwise).
    fn panic_message(body: impl FnOnce() + std::panic::UnwindSafe) -> String {
        let payload = std::panic::catch_unwind(body).unwrap_err();
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    }

    #[test]
    fn render_to_builds_the_theme_skeleton() {
        // the `theme` template only uses `{{ name }}` and plain files: it
        // renders completely
        let root = tempdir("theme");
        let template = Template::new("theme").unwrap();
        let mut params = Object::new();
        params.insert("name".to_string(), Value::from("My Theme"));
        template
            .render_to(&snake("My Theme"), &root, &params)
            .unwrap();

        let module = root.join("my_theme");
        // the rendered files get a trailing newline; the empty ones are empty
        // plus the newline
        assert_eq!(
            std::fs::read(module.join("__init__.py")).unwrap(),
            b"# -*- coding: utf-8 -*-\n\n".to_vec()
        );
        let manifest = std::fs::read_to_string(module.join("__manifest__.py")).unwrap();
        assert!(manifest.contains("'name': \"My Theme\""), "{manifest}");
        assert!(manifest.ends_with("}\n\n"), "{manifest}");
        assert_eq!(std::fs::read(module.join("demo").join("pages.xml")).unwrap(), b"\n".to_vec());
        assert_eq!(
            std::fs::read(module.join("static").join("src").join("scss").join("custom.scss"))
                .unwrap(),
            b"\n".to_vec()
        );
        assert_eq!(std::fs::read(module.join("views").join("options.xml")).unwrap(), b"\n".to_vec());
        assert_eq!(std::fs::read(module.join("views").join("snippets.xml")).unwrap(), b"\n".to_vec());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn render_to_of_the_default_template_stops_at_the_todo() {
        // the first files render; `controllers/controllers.py.template` uses
        // `{%- set -%}`: the render fails loudly until the renderer covers
        // the jinja2 statements
        let root = tempdir("default");
        let template = Template::new("default").unwrap();
        let mut params = Object::new();
        params.insert("name".to_string(), Value::from("My Module"));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            template
                .render_to(&snake("My Module"), &root, &params)
                .unwrap()
        }));
        assert!(result.is_err());
        // the files before the panic exist, with their rendered content
        assert_eq!(
            std::fs::read_to_string(root.join("my_module").join("__init__.py")).unwrap(),
            "from . import controllers\nfrom . import models\n\n"
        );
        let manifest = std::fs::read_to_string(root.join("my_module").join("__manifest__.py")).unwrap();
        assert!(manifest.contains("'name': \"My Module\""), "{manifest}");
        assert_eq!(
            std::fs::read_to_string(root.join("my_module").join("controllers").join("__init__.py"))
                .unwrap(),
            "from . import controllers\n\n"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn render_to_accepts_a_custom_directory_template() {
        // a template given as a directory: the files are walked on disk, the
        // ones with a renderable extension are rendered
        let root = tempdir("custom");
        let template_dir = root.join("my_template");
        std::fs::create_dir_all(template_dir.join("models")).unwrap();
        std::fs::write(template_dir.join("__init__.py"), "from . import models\n").unwrap();
        std::fs::write(template_dir.join("__manifest__.py.template"), "{{ name }}\n").unwrap();
        std::fs::write(template_dir.join("logo.svg"), "<svg/>").unwrap(); // copied verbatim

        let template = Template::new(template_dir.to_string_lossy().as_ref()).unwrap();
        let dest = root.join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let mut params = Object::new();
        params.insert("name".to_string(), Value::from("my module"));
        template.render_to(&snake("my module"), &dest, &params).unwrap();

        assert_eq!(
            std::fs::read_to_string(dest.join("my_module").join("__init__.py")).unwrap(),
            "from . import models\n\n" // rendered (`.py`), plus the trailing newline
        );
        assert_eq!(
            std::fs::read_to_string(dest.join("my_module").join("__manifest__.py")).unwrap(),
            "my module\n\n"
        );
        assert_eq!(
            std::fs::read(dest.join("my_module").join("logo.svg")).unwrap(),
            b"<svg/>".to_vec() // not a renderable extension: verbatim
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn directory_creates_and_validates() {
        let root = tempdir("directory");
        let nested = root.join("a").join("b");
        let created = directory(nested.to_string_lossy().as_ref(), true).unwrap();
        assert!(Path::new(&created).is_dir());

        // an existing file is not a directory
        let file = root.join("file.txt");
        std::fs::write(&file, "x").unwrap();
        let err = directory(file.to_string_lossy().as_ref(), false)
            .unwrap_err()
            .to_string();
        assert!(err.contains("is not a directory"), "{err}");

        // create=False does not create anything
        let missing = root.join("missing");
        assert!(directory(missing.to_string_lossy().as_ref(), false).is_err());
        assert!(!missing.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn run_without_arguments_prints_the_help() {
        assert_eq!(futures::executor::block_on(run(Vec::new())), 0);
        // -h/--help: the argparse help, exit 0
        assert_eq!(futures::executor::block_on(run(args(&["-h"]))), 0);
        assert_eq!(futures::executor::block_on(run(args(&["--help"]))), 0);
    }

    #[test]
    fn run_rejects_bad_templates_and_destinations() {
        let root = tempdir("run");
        // an invalid template name: the `sys.exit` of `template()`
        assert_eq!(
            futures::executor::block_on(run(args(&["-t", "nope", "mymod", root.to_string_lossy().as_ref()]))),
            1
        );
        // a file as destination
        let file = root.join("afile.txt");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(
            futures::executor::block_on(run(args(&[
                "-t",
                "theme",
                "mymod",
                file.to_string_lossy().as_ref()
            ]))),
            1
        );
        // an unknown argument: argparse exits 2
        assert_eq!(
            futures::executor::block_on(run(args(&["--nope", "mymod"]))),
            2
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn run_scaffolds_a_theme_module() {
        let root = tempdir("run_theme");
        let code = futures::executor::block_on(run(args(&[
            "-t",
            "theme",
            "My Theme",
            root.to_string_lossy().as_ref(),
        ])));
        assert_eq!(code, 0);
        let module = root.join("my_theme");
        assert!(module.join("__manifest__.py").is_file());
        let manifest = std::fs::read_to_string(module.join("__manifest__.py")).unwrap();
        assert!(manifest.contains("'name': \"My Theme\""), "{manifest}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_help_lists_the_builtins() {
        let help = scaffold_help(&scaffold_arg_specs());
        assert!(help.contains("usage: "), "{help}");
        assert!(help.contains("Generates an Odoo module skeleton"), "{help}");
        assert!(help.contains("Built-in templates available are: default, theme"), "{help}");
        assert_eq!(builtin_template_names(), ["default", "theme"]);
    }
}
