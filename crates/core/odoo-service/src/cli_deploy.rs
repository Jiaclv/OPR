//! Port of `odoo/cli/deploy.py` (unit: cli-base).

use std::path::{Path, PathBuf};

use odoo::prelude::*;

use crate::cli_command::{ArgSpec, format_help, parse_args, prog_for};

/// The `requests.session()` of `Deploy.__init__`: one client for the calls
/// that follow redirects (the `POST`) and one that does not (the `GET`,
/// which only sets the db in the session cookie). The TLS check policy of
/// `session.verify` is fixed when reqwest builds its clients, so it is a
/// constructor argument here instead of an assignment in `run()`.
pub struct Deploy {
    session: reqwest::Client,
    session_no_redirect: reqwest::Client,
}

impl Default for Deploy {
    fn default() -> Self {
        Self::with_verify_ssl(true)
    }
}

impl Deploy {
    /// `Deploy()` — with `session.verify = True` (the requests default).
    pub fn new() -> Self {
        Self::with_verify_ssl(true)
    }

    /// `Deploy()` with `session.verify` set from `--verify-ssl`.
    pub fn with_verify_ssl(verify: bool) -> Self {
        let build = |redirect: reqwest::redirect::Policy| -> reqwest::Client {
            reqwest::Client::builder()
                .redirect(redirect)
                .danger_accept_invalid_certs(!verify)
                .build()
                .unwrap_or_default()
        };
        Deploy {
            session: build(reqwest::redirect::Policy::default()),
            session_no_redirect: build(reqwest::redirect::Policy::none()),
        }
    }

    /// `deploy_module(module_path, url, login, password, db='', force=False)`.
    pub async fn deploy_module(
        &self,
        module_path: &str,
        url: &str,
        login: &str,
        password: &str,
        db: &str,
        force: bool,
    ) -> OdooResult<String> {
        // url = url.rstrip('/')
        let url = url.trim_end_matches('/').to_string();
        let module_file = self.zip_module(module_path)?;
        // try: ... finally: os.remove(module_file)
        let result = self
            .login_upload_module(&module_file, &url, login, password, db, force)
            .await;
        let _ = std::fs::remove_file(&module_file);
        result
    }

    /// `login_upload_module(module_file, url, login, password, db,
    /// force=False)`.
    pub async fn login_upload_module(
        &self,
        module_file: &str,
        url: &str,
        login: &str,
        password: &str,
        db: &str,
        force: bool,
    ) -> OdooResult<String> {
        println!("Uploading module file...");
        // this set the db in the session
        self.session_no_redirect
            .get(format!("{url}/web/login?db={db}"))
            .send()
            .await
            .map_err(|err| OdooError::internal(err.to_string()))?;
        let endpoint = format!("{url}/base_import_module/login_upload");
        // post_data = {'login': ..., 'password': ..., 'db': ..., 'force': ...}
        // files={'mod_file': f}
        let form = reqwest::multipart::Form::new()
            .text("login", login.to_string())
            .text("password", password.to_string())
            .text("db", db.to_string())
            .text("force", if force { "1".to_string() } else { String::new() })
            .part(
                "mod_file",
                // Python streams the open file; reqwest's multipart Part has
                // no reader constructor in this configuration, the zipped
                // module is read into memory (a module zip is small).
                reqwest::multipart::Part::bytes(
                    std::fs::read(module_file).map_err(|err| OdooError::internal(err.to_string()))?,
                )
                .file_name(module_file.to_string()),
            );
        let res = self
            .session
            .post(&endpoint)
            .multipart(form)
            .send()
            .await
            .map_err(|err| OdooError::internal(err.to_string()))?;

        let status = res.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(OdooError::internal(format!(
                "The server '{url}' does not have the 'base_import_module' installed or is not up-to-date."
            )));
        }
        // res.raise_for_status()
        if status.is_client_error() || status.is_server_error() {
            return Err(OdooError::internal(format!("{status} Error for url: {endpoint}")));
        }
        res.text().await.map_err(|err| OdooError::internal(err.to_string()))
    }

    /// `zip_module(path)`: zip the module directory, return the temp file.
    pub fn zip_module(&self, path: &str) -> OdooResult<String> {
        // os.path.abspath(path)
        let path = PathBuf::from(crate::cli_command::abspath(path));
        if !path.is_dir() {
            return Err(OdooError::internal(format!(
                "Could not find module directory '{}'",
                path.display()
            )));
        }
        let container = path.parent().unwrap_or_else(|| Path::new(""));
        let temp = temp_zip_file();
        println!("Zipping module directory...");
        let file = std::fs::File::create(&temp).map_err(|err| OdooError::internal(err.to_string()))?;
        let mut zfile = zip::ZipWriter::new(file);
        // for root, _dirs, files in os.walk(path):
        //     for file in files:
        //         zfile.write(file_path, file_path.split(container).pop())
        for file_path in collect_files(&path)? {
            let relative = file_path.strip_prefix(container).unwrap_or(&file_path);
            let name = relative.to_string_lossy().replace('\\', "/");
            zfile
                .start_file(&name, zip::write::SimpleFileOptions::default())
                .map_err(|err| OdooError::internal(err.to_string()))?;
            let mut file = std::fs::File::open(&file_path).map_err(|err| OdooError::internal(err.to_string()))?;
            std::io::copy(&mut file, &mut zfile).map_err(|err| OdooError::internal(err.to_string()))?;
        }
        zfile.finish().map_err(|err| OdooError::internal(err.to_string()))?;
        Ok(temp.to_string_lossy().to_string())
    }
}

/// `tempfile.mktemp(suffix='.zip')`: build a unique file name in the temp
/// directory (Python's mktemp does not create the file either; the ZipWriter
/// creates it right away).
fn temp_zip_file() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("tmp{}{}.zip", std::process::id(), nanos))
}

/// The file list of `os.walk(path)`: the files of each directory first, then
/// its subdirectories, depth-first (sorted for determinism).
fn collect_files(dir: &Path) -> OdooResult<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|err| OdooError::internal(err.to_string()))? {
        let entry = entry.map_err(|err| OdooError::internal(err.to_string()))?;
        let path = entry.path();
        if path.is_dir() {
            dirs.push(path);
        } else {
            files.push(path);
        }
    }
    files.sort();
    dirs.sort();
    let mut all = files;
    for dir in &dirs {
        all.extend(collect_files(dir)?);
    }
    Ok(all)
}

/// The options and positionals of `Deploy.run` (added to the parser in the
/// Python source).
fn deploy_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::positional("path", "Path of the module to deploy"),
        ArgSpec::positional("url", "Url of the server (default=http://localhost:8069)")
            .optional()
            .with_default("http://localhost:8069"),
        ArgSpec::opt("db", None, "--db", "Database to use if server does not use db-filter."),
        ArgSpec::opt("login", None, "--login", "Login (default=admin)").with_default("admin"),
        ArgSpec::opt("password", None, "--password", "Password (default=admin)").with_default("admin"),
        ArgSpec::flag("verify_ssl", None, "--verify-ssl", "Verify SSL certificate"),
        ArgSpec::flag(
            "force",
            None,
            "--force",
            r#"Force init even if module is already installed. (will update `noupdate="1"` records)"#,
        ),
    ]
}

/// `Deploy.run(cmdargs)`: deploy a module on an Odoo instance.
pub async fn run(cmdargs: Vec<String>) -> i32 {
    let specs = deploy_arg_specs();
    // if not cmdargs: sys.exit(parser.print_help()) — print_help() returns
    // None, so the exit code is 0.
    if cmdargs.is_empty() {
        print!("{}", format_help(&specs, &prog_for("deploy"), ""));
        return 0;
    }
    let args = match parse_args(&specs, &cmdargs) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };

    // if not args.verify_ssl: self.session.verify = False
    let deploy = Deploy::with_verify_ssl(args.flag("verify_ssl"));
    // if not args.url.startswith(('http://', 'https://')): args.url = 'https://%s' % args.url
    let mut url = args.str("url").unwrap_or("http://localhost:8069").to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        url = format!("https://{url}");
    }
    let result = deploy
        .deploy_module(
            args.str("path").unwrap_or_default(),
            &url,
            args.str("login").unwrap_or("admin"),
            args.str("password").unwrap_or("admin"),
            args.str("db").unwrap_or(""),
            args.flag("force"),
        )
        .await;
    match result {
        Ok(result) => {
            println!("{result}");
            0
        }
        // except Exception as e: sys.exit("ERROR: %s" % e)
        Err(err) => {
            eprintln!("ERROR: {err}");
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
    fn run_without_arguments_prints_the_help() {
        let code = futures::executor::block_on(run(Vec::new()));
        assert_eq!(code, 0);
    }

    #[test]
    fn deploy_arguments_are_strict() {
        let specs = deploy_arg_specs();
        // the positional and the defaults
        let parsed = parse_args(&specs, &args(&["mymodule"])).unwrap();
        assert_eq!(parsed.str("path"), Some("mymodule"));
        assert_eq!(parsed.str("url"), Some("http://localhost:8069"));
        assert_eq!(parsed.str("login"), Some("admin"));
        assert_eq!(parsed.str("password"), Some("admin"));
        assert_eq!(parsed.str("db"), None);
        assert!(!parsed.flag("force"));
        assert!(!parsed.flag("verify_ssl"));

        let parsed = parse_args(
            &specs,
            &args(&["mymodule", "prod.example.com", "--db", "base", "--login", "bob", "--force"]),
        )
        .unwrap();
        assert_eq!(parsed.str("url"), Some("prod.example.com"));
        assert_eq!(parsed.str("db"), Some("base"));
        assert_eq!(parsed.str("login"), Some("bob"));
        assert!(parsed.flag("force"));

        // parse_args exits 2 on anything unknown
        let err = parse_args(&specs, &args(&["--nope"])).unwrap_err().to_string();
        assert_eq!(err, "unrecognized arguments: --nope");
    }

    #[test]
    fn zip_module_zips_the_module_directory() {
        let root = std::env::temp_dir().join(format!(
            "odoo_cli_deploy_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let module = root.join("mymodule");
        std::fs::create_dir_all(module.join("models")).unwrap();
        std::fs::write(module.join("__init__.py"), "from . import models\n").unwrap();
        std::fs::write(module.join("models").join("m.py"), "x = 1\n").unwrap();

        let deploy = Deploy::new();
        let zip_path = deploy.zip_module(module.to_string_lossy().as_ref()).unwrap();
        // the zip holds the two files, relative to the module's parent
        let file = std::fs::File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert_eq!(names, vec!["mymodule/__init__.py", "mymodule/models/m.py"]);
        std::fs::remove_file(&zip_path).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        // a missing directory is an error
        let err = deploy
            .zip_module(Path::new(&root).join("no_such_module").to_string_lossy().as_ref())
            .unwrap_err();
        assert!(err.to_string().contains("Could not find module directory"), "{err}");
    }
}
