//! Port of `odoo/modules/module.py` — the metadata part (unit: orm-core):
//! the manifest of an addon and the `AddonDef` an addon crate exports, plus
//! the `ModelDef` trait of the contract §4 and the module-loader hook that
//! cuts the registry ↔ module-loader dependency cycle (contract §10).
//!
//! What the Python `Manifest` does not map one-to-one: an addon in the port
//! is a Rust crate exporting `addon() -> AddonDef`; its models are described
//! by [`ModelDef`] implementations and its controllers by [`RouteDef`]
//! values. `RouteDef` is a *placeholder* isomorphic to the future
//! `odoo_http::Route` (docs/HTTP_DESIGN.md §3) with the handler typed with
//! the dynamic values this crate already has; the integration converts
//! between the two (`odoo-http` sits above `odoo-orm` and cannot be a
//! dependency here).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use indexmap::IndexMap;

use odoo::prelude::*;
use odoo::sql_db::Cursor;

use crate::fields::FieldDef;
use crate::method::Method;
use crate::model_class::ModelMeta;
use crate::registry::Registry;

/// The default values of `__manifest__.py` (`_DEFAULT_MANIFEST`,
/// module.py:60). The mandatory keys `author`, `license` and `name` have no
/// default.
pub fn default_manifest() -> Object {
    let mut manifest = Object::new();
    manifest.insert("application".into(), Value::from(false));
    manifest.insert("bootstrap".into(), Value::from(false)); // web
    manifest.insert("assets".into(), Value::object());
    manifest.insert("auto_install".into(), Value::from(false));
    manifest.insert("category".into(), Value::from("Uncategorized"));
    manifest.insert("cloc_exclude".into(), Value::Array(Vec::new()));
    manifest.insert("configurator_snippets".into(), Value::object()); // website themes
    manifest.insert("configurator_snippets_addons".into(), Value::object()); // website themes
    manifest.insert("countries".into(), Value::Array(Vec::new()));
    manifest.insert("data".into(), Value::Array(Vec::new()));
    manifest.insert("demo".into(), Value::Array(Vec::new()));
    manifest.insert("depends".into(), Value::Array(Vec::new()));
    manifest.insert("description".into(), Value::from("")); // defaults to README file
    manifest.insert("external_dependencies".into(), Value::object());
    manifest.insert("iap_paid_service".into(), Value::from(false));
    manifest.insert("installable".into(), Value::from(true));
    manifest.insert("images".into(), Value::Array(Vec::new())); // website
    manifest.insert("kpi_providers".into(), Value::Array(Vec::new()));
    manifest.insert("live_test_url".into(), Value::from("")); // website themes
    manifest.insert("new_page_templates".into(), Value::object()); // website themes
    manifest.insert("other_files".into(), Value::Array(Vec::new()));
    manifest.insert("post_init_hook".into(), Value::from(""));
    manifest.insert("post_load".into(), Value::from(""));
    manifest.insert("pre_init_hook".into(), Value::from(""));
    manifest.insert("sequence".into(), Value::from(100i64));
    manifest.insert("summary".into(), Value::from(""));
    manifest.insert("test".into(), Value::Array(Vec::new()));
    manifest.insert("theme_customizations".into(), Value::object()); // themes
    manifest.insert("uninstall_hook".into(), Value::from(""));
    manifest.insert("version".into(), Value::from("1.0"));
    manifest.insert("web".into(), Value::from(false));
    manifest.insert("website".into(), Value::from(""));
    manifest
}

/// The manifest data of a module (contract §10): the keys of
/// `__manifest__.py` this port uses; every other key is kept in `extra`, as
/// written there.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    /// The technical name of the addon (`name`).
    pub name: String,
    /// The version of the addon (`version`, adapted by `adapt_version`).
    pub version: String,
    /// The addon dependencies (`depends`).
    pub depends: Vec<String>,
    /// The data files to load at installation (`data`).
    pub data: Vec<String>,
    /// The data files to load in demo mode (`demo`).
    pub demo: Vec<String>,
    /// The license (`license`, default `LGPL-3`).
    pub license: Option<String>,
    /// Whether the module is an application (`application`).
    pub application: bool,
    /// Whether the module is installable (`installable`).
    pub installable: bool,
    /// Whether the module is automatically installed (`auto_install`): a
    /// boolean, or the dependency set that triggers it (Python keeps a set;
    /// the port keeps the resolved boolean plus the triggering dependencies).
    pub auto_install: bool,
    /// The auto-install triggering dependencies, when `auto_install` was a
    /// list in the manifest (`auto_install: ['a', 'b']`).
    pub auto_install_requires: Vec<String>,
    /// The category of the module (`category`).
    pub category: Option<String>,
    /// Every other key of `__manifest__.py`, as written there.
    pub extra: Object,
}

impl Default for Manifest {
    /// The defaults of `_DEFAULT_MANIFEST`, with the mandatory keys empty.
    fn default() -> Manifest {
        let defaults = default_manifest();
        Manifest {
            name: String::new(),
            version: defaults.get("version").and_then(Value::as_str).unwrap_or("1.0").to_string(),
            depends: Vec::new(),
            data: Vec::new(),
            demo: Vec::new(),
            license: None,
            application: false,
            installable: true,
            auto_install: false,
            auto_install_requires: Vec::new(),
            category: Some("Uncategorized".to_string()),
            extra: Object::new(),
        }
    }
}

impl Manifest {
    /// `_load_manifest(module, manifest_content)` (module.py:450): normalize
    /// a parsed `__manifest__.py` into a [`Manifest`]. The technical name
    /// comes from the module directory, not from the manifest.
    pub fn from_manifest_dict(name: &str, content: &Object) -> OdooResult<Manifest> {
        // manifest = deepcopy(_DEFAULT_MANIFEST); manifest.update(manifest_content)
        let mut merged = default_manifest();
        for (key, value) in content {
            merged.insert(key.clone(), value.clone());
        }

        // missing `author`: fall back on `contributors` or `maintainer`
        // (module.py:459); the port keeps it in `extra`
        let author = merged.get("author").filter(|v| v.is_truthy());
        if author.is_none() {
            let fallback = merged
                .get("contributors")
                .or_else(|| merged.get("maintainer"))
                .cloned()
                .unwrap_or(Value::from(""));
            log::warn!("Missing `author` key in manifest for {name:?}, defaulting to {}", fallback.to_string());
            merged.insert("author".into(), Value::from(fallback.to_string()));
        }

        // missing `license` defaults to LGPL-3 (module.py:467)
        let mut license = merged.get("license").and_then(Value::as_str).map(str::to_string);
        if license.is_none() {
            log::warn!("Missing `license` key in manifest for {name:?}, defaulting to LGPL-3");
            license = Some("LGPL-3".to_string());
        }

        // no `depends` key -> no dependency; an empty list -> ['base'],
        // except for `base` itself (module.py:471)
        let mut depends = match merged.get("depends") {
            None => Vec::new(),
            Some(depends) => depends
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        };
        if name == "base" {
            depends = Vec::new();
        } else if depends.is_empty() {
            // prevent the hack `'depends': []` except for the base module
            depends = vec!["base".to_string()];
        }

        // `auto_install`: a boolean, or a set of dependencies that trigger
        // the installation (module.py:485)
        let mut auto_install = false;
        let mut auto_install_requires = Vec::new();
        match merged.get("auto_install") {
            Some(Value::Array(items)) if !items.is_empty() => {
                auto_install_requires = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                // it installs itself when all its dependencies are installed
                auto_install = !auto_install_requires.is_empty();
            }
            Some(value) => auto_install = value.is_truthy(),
            None => {}
        }

        let version = merged.get("version").and_then(Value::as_str).unwrap_or("").to_string();
        let version = adapt_version(&version)?;

        let mut extra = Object::new();
        for (key, value) in &merged {
            if !matches!(
                key.as_str(),
                "application" | "auto_install" | "category" | "data" | "demo" | "depends" | "installable"
                    | "license" | "name" | "version"
            ) {
                extra.insert(key.clone(), value.clone());
            }
        }

        Ok(Manifest {
            name: name.to_string(),
            version,
            depends,
            data: merged
                .get("data")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default(),
            demo: merged
                .get("demo")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default(),
            license,
            application: merged.get("application").map(Value::is_truthy).unwrap_or(false),
            installable: merged.get("installable").map(Value::is_truthy).unwrap_or(true),
            auto_install,
            auto_install_requires,
            category: merged.get("category").and_then(Value::as_str).map(str::to_string),
            extra,
        })
    }

    /// `manifest[key]` on the extra keys, for the keys this port does not
    /// model (Python's `Mapping` access).
    pub fn raw_value(&self, key: &str) -> Option<&Value> {
        self.extra.get(key)
    }
}

/// `adapt_version(version)` (module.py:579): reformat the version of the
/// module into a canonical format — prefixed with the server serie when it
/// has at most 3 parts and does not start with the serie
/// (`1.0` -> `20.0.1.0`).
pub fn adapt_version(version: &str) -> OdooResult<String> {
    let mut version_str_parts: Vec<String> = version.split('.').map(str::to_string).collect();
    if !(2..=5).contains(&version_str_parts.len()) {
        return Err(OdooError::internal(format!(
            "Invalid version {version:?}, must have between 2 and 5 parts"
        )));
    }
    let serie = odoo::release::major_version();
    if version.starts_with(serie) && !version_str_parts[0].chars().all(|c| c.is_ascii_digit()) {
        // keep only digits for parsing
        version_str_parts[0] = version_str_parts[0].chars().filter(|c| c.is_ascii_digit()).collect();
    }
    let mut version_parts = Vec::with_capacity(version_str_parts.len());
    for part in &version_str_parts {
        version_parts.push(part.parse::<i64>().map_err(|_| {
            OdooError::internal(format!("Invalid version {version:?}"))
        })?);
    }
    if version_parts.len() <= 3 && !version.starts_with(serie) {
        // prefix the version with serie
        return Ok(format!("{serie}.{version}"));
    }
    Ok(version.to_string())
}

/// The args of a route handler call: the path arguments and the query/form
/// kwargs (docs/HTTP_DESIGN.md §3, `RouteArgs`).
#[derive(Clone, Debug, Default)]
pub struct RouteArgs {
    /// The path arguments, bound by the routing map.
    pub path: Object,
    /// The query/form kwargs.
    pub kwargs: Object,
}

/// The boxed future a route handler resolves to. The real `odoo-http` types
/// (`Request`, `Response`) live above this crate; the placeholder exchanges
/// the dynamic `Value` this crate already has (see the module docs).
pub type BoxedRouteFuture<'a> = Pin<Box<dyn Future<Output = OdooResult<Value>> + Send + 'a>>;

/// The handler of a [`RouteDef`]: the controller method.
pub type RouteHandler = Arc<dyn for<'a> Fn(&'a mut Value, &'a RouteArgs) -> BoxedRouteFuture<'a> + Send + Sync>;

/// A route definition, isomorphic to the future `odoo_http::Route`
/// (docs/HTTP_DESIGN.md §3). `odoo-http` sits above `odoo-orm` and cannot be
/// a dependency of it; the integration converts `RouteDef` into
/// `odoo_http::Route` (see the status file, For the integrator).
#[derive(Clone)]
pub struct RouteDef {
    /// The route path, with the converters of the routing map
    /// (`'/web/dataset/<string:model>/<string:method>'`).
    pub path: &'static str,
    /// The HTTP methods (`GET`, `POST`, ...; default `["GET"]`).
    pub methods: &'static [&'static str],
    /// `type='json'` (jsonrpc) | `http` | `json` (json2).
    pub type_: RouteType,
    /// The authentication (`none`, `public`, `user`, ...).
    pub auth: Auth,
    /// Whether CSRF is enforced (`true` | `false` | `auto`).
    pub csrf: Csrf,
    /// Multilang route.
    pub multilang: bool,
    /// Website-aware route.
    pub website: bool,
    /// Add the route to the sitemap.
    pub sitemap: bool,
    /// The CORS value of the `Access-Control-Allow-Origin` header.
    pub cors: Option<&'static str>,
    /// Whether to save the session (`None` = auto).
    pub save_session: Option<bool>,
    /// Whether the route may run on a readonly cursor.
    pub readonly: bool,
    /// The remaining `**kwargs` of the `http.route` decorator.
    pub routing: IndexMap<String, Value>,
    /// The controller method.
    pub handler: RouteHandler,
}

/// The `type` of a route (`RouteType` of docs/HTTP_DESIGN.md §3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouteType {
    /// `type='json'`: the JSON-RPC dispatcher.
    #[default]
    JsonRpc,
    /// A plain HTTP route.
    Http,
    /// `type='json'` of the newer JSON-2 dispatcher.
    Json2,
}

/// The authentication of a route (`Auth` of docs/HTTP_DESIGN.md §3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Auth {
    /// `auth='none'`: no database, no user.
    #[default]
    None,
    /// `auth='public'`: the public user.
    Public,
    /// `auth='user'`: a logged-in user.
    User,
}

/// The CSRF mode of a route (`Csrf` of docs/HTTP_DESIGN.md §3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Csrf {
    /// CSRF enforced.
    True,
    /// CSRF not enforced.
    False,
    /// `auto`: enforced unless the request carries a bearer token (default).
    #[default]
    Auto,
}

/// The description of one model class (contract §4): what an addon
/// implements for each Python model class — a zero-sized struct carrying no
/// data, only the *description*; the registry composes the descriptions.
///
/// The port rules (docs/ORM_DESIGN.md §4):
/// - a `ModelDef` with `meta.name == Some(x)` *defines* the model `x`;
///   several may do so only if they also list `x` in `inherit`;
/// - a `ModelDef` with `meta.name == None` extends the models in
///   `meta.inherit`;
/// - field order: base fields first, then each class's fields in module load
///   order; a redefinition updates the earlier `FieldDef` parameter by
///   parameter;
/// - `_inherits` is copied down to every extension.
pub trait ModelDef: Send + Sync + 'static {
    /// The addon name, for error messages (`_module`).
    fn module(&self) -> &'static str;

    /// The class attributes (`_name`, `_inherit`, `_inherits`, ...).
    fn meta(&self) -> ModelMeta;

    /// The field definitions of the class (`_field_definitions`).
    fn fields(&self) -> Vec<FieldDef> {
        vec![]
    }

    /// The methods of the class, built with [`crate::method::method!`] and
    /// registered with their decorator metadata.
    fn methods(&self) -> Vec<Method> {
        vec![]
    }
}

/// The options of a module loading (the parameters of
/// `modules.loading.load_modules`), carried through the [`ModuleLoader`]
/// hook.
#[derive(Clone, Debug, Default)]
pub struct LoadModulesOptions {
    /// Whether to update the modules while loading the registry.
    pub update_module: bool,
    /// Names of modules to install.
    pub install_modules: Vec<String>,
    /// Names of modules to upgrade.
    pub upgrade_modules: Vec<String>,
    /// Names of modules to reinitialize.
    pub reinit_modules: Vec<String>,
    /// Whether to install demo data for a new database (`None` = take it
    /// from the configuration).
    pub new_db_demo: Option<bool>,
}

/// The module loader hook (contract §10): `Registry::new` must not depend on
/// `odoo-modules` (the module loader needs the `ir.module.module` model of
/// the `base` addon, which needs the registry — a cycle in Python,
/// impossible between crates). The cycle is cut with this hook, set once at
/// server start.
pub trait ModuleLoader: Send + Sync {
    /// Load the modules of the database into the registry (Python:
    /// `modules.loading.load_modules`).
    fn load_modules(
        &self,
        registry: &mut Registry,
        cr: &Cursor,
        options: &LoadModulesOptions,
    ) -> OdooResult<()>;
}

/// The installed module loader (`set_module_loader`).
static MODULE_LOADER: OnceLock<Arc<dyn ModuleLoader>> = OnceLock::new();

/// `set_module_loader(loader)`: install the module loader, once at server
/// start. Installing it twice is a programming error; the port panics, as
/// Python would on a broken server setup.
pub fn set_module_loader(loader: Arc<dyn ModuleLoader>) {
    if MODULE_LOADER.set(loader).is_err() {
        panic!("the module loader is already installed");
    }
}

/// `module_loader()`: the installed module loader; an error when the server
/// did not install one (Python would fail deeper in the loading machinery).
pub fn module_loader() -> OdooResult<Arc<dyn ModuleLoader>> {
    MODULE_LOADER
        .get()
        .cloned()
        .ok_or_else(|| OdooError::internal("no module loader installed (set_module_loader)"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identifiers::Id;

    /// A fake model, implementing `ModelDef` the way an addon does.
    struct Partner;

    impl ModelDef for Partner {
        fn module(&self) -> &'static str {
            "base"
        }

        fn meta(&self) -> ModelMeta {
            ModelMeta::new("res.partner")
                .description("Contact")
                .order("display_name, id")
                .sql_constraint(crate::model_class::SqlConstraint::new(
                    "partner_name_uniq",
                    "unique(name)",
                    "A partner with this name already exists",
                ))
        }

        fn fields(&self) -> Vec<FieldDef> {
            vec![
                FieldDef::char("name").string("Name").required(true),
                FieldDef::many2one("parent_id", "res.partner").string("Parent Company"),
                FieldDef::one2many("child_ids", "res.partner", "parent_id").copy(false),
            ]
        }

        fn methods(&self) -> Vec<Method> {
            vec![
                Method::new("_compute_display_name", |recs, args, kwargs, cx| {
                    Box::pin(async move {
                        let _ = (recs, args, kwargs, cx);
                        Ok(crate::method::Ret::None)
                    })
                })
                .depends(&["name"]),
            ]
        }
    }

    #[test]
    fn test_model_def_describes_a_model() {
        let partner = Partner;
        // module and meta: §4 rules are expressible
        assert_eq!(partner.module(), "base");
        let meta = partner.meta();
        assert_eq!(meta.name.as_deref(), Some("res.partner"));
        assert_eq!(meta.description.as_deref(), Some("Contact"));
        assert_eq!(meta.order.as_deref(), Some("display_name, id"));
        assert!(!meta.abstract_ && !meta.transient);
        assert_eq!(meta.sql_constraints.len(), 1);
        // the composed class keeps the declaration
        let class = crate::model_class::ModelClass::new(meta.name.clone().unwrap(), partner.meta());
        assert_eq!(class.description(), "Contact");
        assert_eq!(class.order(), "display_name, id");
        // fields
        let fields = partner.fields();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0].ty.python_name(), "char");
        assert_eq!(fields[1].comodel(), Some("res.partner"));
        assert_eq!(fields[2].args.comodel(), Some("res.partner"));
        // methods carry decorator metadata
        let methods = partner.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].flags.depends, vec!["name"]);
    }

    #[test]
    fn test_abstract_and_delegation_models() {
        // an abstract mixin (no table semantics on itself)
        struct MailThread;
        impl ModelDef for MailThread {
            fn module(&self) -> &'static str {
                "mail"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::new("mail.thread").abstract_()
            }
        }
        // a delegation model (_inherits)
        struct Delegated;
        impl ModelDef for Delegated {
            fn module(&self) -> &'static str {
                "base"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::new("res.users").inherits(&[("res.partner", "partner_id")])
            }
        }
        let class = crate::model_class::ModelClass::new("mail.thread", MailThread.meta());
        assert!(class.is_abstract());
        let class = crate::model_class::ModelClass::new("res.users", Delegated.meta());
        assert_eq!(class.inherits().get("res.partner").map(String::as_str), Some("partner_id"));
    }

    #[test]
    fn test_default_manifest() {
        let manifest = Manifest::default();
        assert_eq!(manifest.version, "1.0");
        assert!(manifest.installable);
        assert!(!manifest.application && !manifest.auto_install);
        assert_eq!(manifest.category.as_deref(), Some("Uncategorized"));
        // the Python default manifest keys
        let defaults = default_manifest();
        for key in ["application", "auto_install", "category", "data", "demo", "depends", "installable", "version", "website"] {
            assert!(defaults.contains_key(key), "{key}");
        }
        assert_eq!(defaults.get("sequence").and_then(Value::as_i64), Some(100));
    }

    #[test]
    fn test_manifest_normalization() {
        let mut content = Object::new();
        content.insert("name".into(), v!("sale"));
        content.insert("version".into(), v!("1.2"));
        content.insert("license".into(), v!("OEEL-1"));
        content.insert("application".into(), v!(true));
        content.insert("custom_key".into(), v!({"a": 1}));
        let manifest = Manifest::from_manifest_dict("sale", &content).unwrap();
        // missing license defaults to LGPL-3; here it is given
        assert_eq!(manifest.license.as_deref(), Some("OEEL-1"));
        // no depends: none; an empty depends list becomes ['base']
        // (module.py:471 — every module but `base` depends on base)
        assert_eq!(manifest.depends, vec!["base".to_string()]);
        let base_content = Object::new();
        let base_manifest = Manifest::from_manifest_dict("base", &base_content).unwrap();
        assert_eq!(base_manifest.depends, Vec::<String>::new());
        let mut empty = Object::new();
        empty.insert("depends".into(), v!([]));
        let manifest = Manifest::from_manifest_dict("sale", &empty).unwrap();
        assert_eq!(manifest.depends, vec!["base".to_string()]);
        // version adapted to the serie
        let manifest = Manifest::from_manifest_dict("sale", &content).unwrap();
        assert!(manifest.version.starts_with(&format!("{}.", odoo::release::major_version())), "{}", manifest.version);
        assert_eq!(adapt_version("20.0.1.0").unwrap(), "20.0.1.0");
        assert_eq!(adapt_version("1.2").unwrap(), format!("{}.1.2", odoo::release::major_version()));
        assert!(adapt_version("1").is_err()); // a single part is invalid
        // application and installable
        assert!(manifest.application);
        assert!(manifest.installable);
        // unmodeled keys are kept in extra
        assert_eq!(manifest.raw_value("custom_key").and_then(|v| v.get("a")).and_then(Value::as_i64), Some(1));
        assert!(manifest.extra.contains_key("custom_key"));
        assert!(!manifest.extra.contains_key("name"));
        // auto_install as a dependency set
        let mut content = Object::new();
        content.insert("auto_install".into(), v!(["sale", "account"]));
        let manifest = Manifest::from_manifest_dict("sale_account", &content).unwrap();
        assert!(manifest.auto_install);
        assert_eq!(manifest.auto_install_requires, vec!["sale".to_string(), "account".to_string()]);
        // auto_install as a boolean
        let mut content = Object::new();
        content.insert("auto_install".into(), v!(true));
        let manifest = Manifest::from_manifest_dict("x", &content).unwrap();
        assert!(manifest.auto_install && manifest.auto_install_requires.is_empty());
    }

    #[test]
    fn test_module_loader_hook() {
        // no loader installed initially (or from a previous test in the same
        // process: only assert the error shape when absent)
        if MODULE_LOADER.get().is_none() {
            assert!(module_loader().is_err());
        }
        struct Loader;
        impl ModuleLoader for Loader {
            fn load_modules(&self, _registry: &mut Registry, _cr: &Cursor, options: &LoadModulesOptions) -> OdooResult<()> {
                let _ = options;
                Ok(())
            }
        }
        // installing twice panics (the hook is set once at server start)
        let loader: Arc<dyn ModuleLoader> = Arc::new(Loader);
        let first = MODULE_LOADER.set(loader.clone()).is_ok();
        if first {
            assert!(module_loader().is_ok());
        }
        let result = std::panic::catch_unwind(|| set_module_loader(Arc::new(Loader)));
        assert!(result.is_err());
    }

    /// `ModelDef` implementations feed the `Records` machinery through the
    /// composed class; a smoke check that the pieces fit without a database.
    #[test]
    fn test_route_def_shape() {
        // a controller description, isomorphic to odoo_http::Route
        let handler: RouteHandler = Arc::new(|_request, args| {
            Box::pin(async move {
                Ok(v!({"path": args.path.get("model").and_then(Value::as_str).unwrap_or("")}))
            })
        });
        let route = RouteDef {
            path: "/web/database/list",
            methods: &["POST"],
            type_: RouteType::JsonRpc,
            auth: Auth::None,
            csrf: Csrf::False,
            multilang: false,
            website: false,
            sitemap: false,
            cors: None,
            save_session: None,
            readonly: false,
            routing: IndexMap::new(),
            handler,
        };
        assert_eq!(route.methods, &["POST"]);
        assert_eq!(route.type_, RouteType::JsonRpc);
        // the handler runs with the dynamic values of this crate
        let mut request = Value::object();
        let mut args = RouteArgs::default();
        args.path.insert("model".into(), v!("res.partner"));
        let future = (route.handler)(&mut request, &args);
        let result = futures::executor::block_on(future).unwrap();
        assert_eq!(result.get("path").and_then(Value::as_str), Some("res.partner"));
    }

    /// `ModelDef` implementations feed the `Records` machinery through the
    /// composed class; a smoke check that the pieces fit without a database.
    #[test]
    fn test_model_def_feeds_records() {
        let partner = Partner;
        let mut class = crate::model_class::ModelClass::new("res.partner", partner.meta());
        for field in partner.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("res.partner", Arc::new(class));
        let env = crate::environments::Environment::detached(Arc::new(registry));
        let recs = env.model("res.partner").browse(vec![Id::Db(1)]);
        assert_eq!(recs.class().description(), "Contact");
        assert_eq!(recs.len(), 1);
    }
}
