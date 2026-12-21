//! Port of `odoo/orm/decorators.py` (unit: orm-core).
//!
//! The Python decorators carry their metadata as attributes set on the wrapped
//! method (`method._depends`, `method._constrains`, `method._onchange`,
//! `method._ondelete`, `method._api_*`, ...). The Rust port has no function
//! attributes, so the metadata lives in a [`MethodFlags`] value stored on each
//! [`crate::method::Method`]; the builder methods of `MethodFlags` (and of
//! `Method`, which delegates to them) play the role of the decorators.
//!
//! The module also ports the parameter validation the Python ecosystem does
//! around those decorators: `depends` refusing a dependency on `id`
//! (decorators.py:230), the allowed `ondelete` policies, and the warnings the
//! method-collection code of `models.py` logs for `@constrains` / `@api.onchange`
//! parameters that are not valid field names (models.py:569-612).

use odoo::prelude::*;

use crate::model_class::ModelClass;

/// The metadata the Python decorators set on a method (`decorators.py`).
///
/// Every attribute of a wrapped Python method has a field here; the default is
/// "the decorator was not applied".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MethodFlags {
    /// `method._depends`: set by `@api.depends`, compute dependencies.
    pub depends: Vec<String>,
    /// `method._depends_context`: set by `@api.depends_context`, context key
    /// dependencies of a non-stored compute method.
    pub depends_context: Vec<String>,
    /// `method._onchange`: set by `@api.onchange`, the onchange fields.
    pub onchange: Vec<String>,
    /// `method._constrains`: set by `@api.constrains`, the constraint fields.
    pub constrains: Vec<String>,
    /// `method._ondelete`: set by `@api.ondelete(at_uninstall=...)`, used to
    /// raise errors for unlink operations.
    pub ondelete: Option<OndeleteFlag>,
    /// `method._autovacuum`: set by `@api.autovacuum`, run by the daily vacuum
    /// cron job (model `ir.autovacuum`).
    pub autovacuum: bool,
    /// `method._api_model`: set by `@api.model` — callable on an empty
    /// recordset (`self.id` is `None`). `@api.model` on `create` is forwarded
    /// to `create_multi` (decorators.py:283), as in Python.
    pub model: bool,
    /// `method._api_model` set by `@api.model_create_multi`: `create()` accepts
    /// a list of dicts.
    pub create_multi: bool,
    /// `method._api_private`: set by `@api.private` — not callable through RPC.
    pub private_: bool,
    /// `method._readonly`: set by `@api.readonly` — `self.env.cr` may be a
    /// readonly cursor when called through RPC.
    pub readonly: bool,
    /// `method.__cache__`: set by `ormcache(*keys, cache='default')`
    /// (`orm/cache.py`, re-exported by `decorators.py`): the result is cached
    /// in the registry across requests, keyed by the given expressions.
    pub ormcache: Option<OrmcacheSpec>,
    /// `@api.returns`: the return type advertised to RPC.
    ///
    /// Kept from the contract (docs/ORM_DESIGN.md §5) although Odoo 20 removed
    /// the decorator: the RPC layer of a future unit may still need the
    /// declaration (see the status file, Deviations).
    pub returns: Option<ReturnsSpec>,
}

/// The value `attrsetter` may assign to one of the flags (the `value` of
/// Python's `setattr(method, attr, value)`).
#[derive(Clone, Debug, PartialEq)]
pub enum FlagValue {
    /// A collection of field names (`_depends`, `_onchange`, `_constrains`,
    /// `_depends_context`).
    Names(Vec<String>),
    /// A boolean flag (`_autovacuum`, `_api_model`, `_api_create_multi`,
    /// `_api_private`, `_readonly`).
    Bool(bool),
    /// The `_ondelete` payload.
    Ondelete(OndeleteFlag),
    /// The `ormcache` payload.
    Ormcache(OrmcacheSpec),
    /// The `@api.returns` payload.
    Returns(ReturnsSpec),
}

/// The attributes `attrsetter` knows about (the `attr` of Python's
/// `setattr(method, attr, value)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodAttr {
    Depends,
    DependsContext,
    Onchange,
    Constrains,
    Ondelete,
    Autovacuum,
    Model,
    CreateMulti,
    Private,
    Readonly,
    Ormcache,
    Returns,
}

/// `@api.ondelete(at_uninstall=at_uninstall)` (decorators.py:91): mark a
/// method to be executed during `unlink` to raise client-side errors when
/// unlinking records that should not be deleted.
///
/// `at_uninstall` should almost always be `False`, so that module
/// uninstallation does not trigger those errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OndeleteFlag {
    /// Whether the method should be called if the module that implements it is
    /// being uninstalled.
    pub at_uninstall: bool,
}

/// `ormcache(*keys, cache='default')` (`orm/cache.py:74`): LRU cache decorator
/// for model methods. The parameters are expressions referring to the signature
/// of the decorated method, used to compute the cache key:
///
/// ```text
/// @ormcache('model_name', 'mode')
/// def _compute_domain(self, model_name, mode="read"): ...
/// ```
/// Methods implementing this decorator should never return a recordset,
/// because the underlying cursor will eventually be closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrmcacheSpec {
    /// The name of the registry cache the results go into
    /// (`ormcache(cache=...)`, one of `registry._REGISTRY_CACHES`).
    pub cache_name: String,
    /// The key expressions (`ormcache(*args)`).
    pub keys: Vec<String>,
}

/// `@api.returns`: the return type advertised to RPC (`contract §5`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReturnsSpec {
    /// `'model'` for a method returning a recordset of `self`'s model, `None`
    /// otherwise.
    pub model: Option<&'static str>,
}

/// The allowed `ondelete` policies (`fields_relational.OnDelete`,
/// `fields_selection.OnDeletePolicy`).
pub const ONDELETE_POLICIES: &[&str] = &["set null", "restrict", "cascade"];

impl MethodFlags {
    /// `attrsetter(attr, value)` (decorators.py:34): set ``attr`` on the flags
    /// and return them — the Rust stand-in for Python's setattr on the method
    /// object; the builder methods below are written in terms of it.
    pub fn attrsetter(&mut self, attr: MethodAttr, value: FlagValue) {
        match (attr, value) {
            (MethodAttr::Depends, FlagValue::Names(v)) => self.depends = v,
            (MethodAttr::DependsContext, FlagValue::Names(v)) => self.depends_context = v,
            (MethodAttr::Onchange, FlagValue::Names(v)) => self.onchange = v,
            (MethodAttr::Constrains, FlagValue::Names(v)) => self.constrains = v,
            (MethodAttr::Ondelete, FlagValue::Ondelete(v)) => self.ondelete = Some(v),
            (MethodAttr::Autovacuum, FlagValue::Bool(v)) => self.autovacuum = v,
            (MethodAttr::Model, FlagValue::Bool(v)) => self.model = v,
            (MethodAttr::CreateMulti, FlagValue::Bool(v)) => self.create_multi = v,
            (MethodAttr::Private, FlagValue::Bool(v)) => self.private_ = v,
            (MethodAttr::Readonly, FlagValue::Bool(v)) => self.readonly = v,
            (MethodAttr::Ormcache, FlagValue::Ormcache(v)) => self.ormcache = Some(v),
            (MethodAttr::Returns, FlagValue::Returns(v)) => self.returns = Some(v),
            (attr, value) => panic!("attrsetter: invalid value {value:?} for attribute {attr:?}"),
        }
    }

    /// `@api.depends(*args)`: field dependencies of a compute method. Each
    /// argument is a dot-separated sequence of field names.
    ///
    /// Python raises `NotImplementedError` when a dependency is the field
    /// `id`; the port validates with [`validate_depends`] (see it).
    pub fn depends(mut self, args: &[&'static str]) -> Self {
        self.attrsetter(MethodAttr::Depends, FlagValue::Names(args.iter().map(|s| s.to_string()).collect()));
        self
    }

    /// `@api.depends_context(*args)`: context key dependencies of a non-stored
    /// compute method. All dependencies must be hashable.
    pub fn depends_context(mut self, args: &[&'static str]) -> Self {
        self.attrsetter(MethodAttr::DependsContext, FlagValue::Names(args.iter().map(|s| s.to_string()).collect()));
        self
    }

    /// `@api.onchange(*args)`: decorate an onchange method for given fields.
    pub fn onchange(mut self, args: &[&'static str]) -> Self {
        self.attrsetter(MethodAttr::Onchange, FlagValue::Names(args.iter().map(|s| s.to_string()).collect()));
        self
    }

    /// `@api.constrains(*args)`: decorate a constraint checker; invoked on the
    /// records on which one of the named fields has been modified.
    pub fn constrains(mut self, args: &[&'static str]) -> Self {
        self.attrsetter(MethodAttr::Constrains, FlagValue::Names(args.iter().map(|s| s.to_string()).collect()));
        self
    }

    /// `@api.ondelete(at_uninstall=at_uninstall)`.
    pub fn ondelete(mut self, at_uninstall: bool) -> Self {
        self.attrsetter(MethodAttr::Ondelete, FlagValue::Ondelete(OndeleteFlag { at_uninstall }));
        self
    }

    /// `@api.autovacuum`: called by the daily vacuum cron job. Python asserts
    /// that the method is private (decorators.py:269); the port takes the
    /// privacy as an argument and warns on violation, so that a wrong
    /// registration is visible without panicking on otherwise good code.
    pub fn autovacuum(mut self, is_private: bool) -> Self {
        self.attrsetter(MethodAttr::Autovacuum, FlagValue::Bool(true));
        if !is_private {
            log::warn!("autovacuum methods must be private (name must start with '_')");
        }
        self
    }

    /// `@api.model`: a record-style method where `self` is a recordset, but its
    /// contents is not relevant, only the model is.
    pub fn model(mut self) -> Self {
        self.attrsetter(MethodAttr::Model, FlagValue::Bool(true));
        self
    }

    /// `@api.model_create_multi`: the method takes a list of dicts and creates
    /// multiple records; it may be called with either a single dict or a list
    /// of dicts.
    pub fn create_multi(mut self) -> Self {
        self.attrsetter(MethodAttr::CreateMulti, FlagValue::Bool(true));
        // Python's `model_create_multi` sets `_api_model` too (decorators.py:332),
        // and `@api.model` on `create` forwards to `model_create_multi`
        // (decorators.py:283).
        self.attrsetter(MethodAttr::Model, FlagValue::Bool(true));
        self
    }

    /// `@api.private`: the method cannot be called using RPC.
    pub fn private(mut self) -> Self {
        self.attrsetter(MethodAttr::Private, FlagValue::Bool(true));
        self
    }

    /// `@api.readonly`: `self.env.cr` can be a readonly cursor when called
    /// through a RPC call.
    pub fn readonly(mut self) -> Self {
        self.attrsetter(MethodAttr::Readonly, FlagValue::Bool(true));
        self
    }

    /// `ormcache(*keys, cache='default')`: cache the result in the registry
    /// across requests, keyed by the given key expressions.
    pub fn ormcache(mut self, cache_name: &str, keys: &[&'static str]) -> Self {
        self.attrsetter(
            MethodAttr::Ormcache,
            FlagValue::Ormcache(OrmcacheSpec {
                cache_name: cache_name.to_string(),
                keys: keys.iter().map(|s| s.to_string()).collect(),
            }),
        );
        self
    }

    /// `@api.returns('model')` / `@api.returns(None)`: the return type
    /// advertised to RPC.
    pub fn returns(mut self, model: Option<&'static str>) -> Self {
        self.attrsetter(MethodAttr::Returns, FlagValue::Returns(ReturnsSpec { model }));
        self
    }
}

/// The validation of `@api.depends` (decorators.py:229): a compute method
/// cannot depend on the field `id`:
///
/// ```text
/// validate_depends(&["partner_id.name", "partner_id.vat"])  // Ok
/// validate_depends(&["id"])                                 // Err
/// validate_depends(&["move_id.id"])                         // Err
/// ```
/// (exercised by the unit tests below)
pub fn validate_depends(args: &[&str]) -> OdooResult<()> {
    if args.iter().any(|arg| arg.split('.').any(|part| part == "id")) {
        return Err(OdooError::internal("Compute method cannot depend on field 'id'."));
    }
    Ok(())
}

/// The allowed values of the `ondelete` policies (`OnDelete` of
/// `fields_relational.py` / `fields_selection.py`).
pub fn validate_ondelete(policy: &str) -> OdooResult<()> {
    if !ONDELETE_POLICIES.contains(&policy) {
        return Err(OdooError::internal(format!(
            "Invalid ondelete policy {policy:?}; must be one of {}",
            ONDELETE_POLICIES.join(", ")
        )));
    }
    Ok(())
}

/// The checks `BaseModel._constraint_methods` runs on `@constrains` parameters
/// (models.py:569-574): every parameter must be a field name, and a writeable
/// one (stored, with an inverse, or inherited). Returns the warning messages
/// (Python logs them; the caller decides whether to log or raise).
pub fn check_constrains(class: &ModelClass, names: &[&str]) -> Vec<String> {
    let mut warnings = Vec::new();
    for name in names {
        match class.field(name) {
            None => warnings.push(format!(
                "method {}.?: @constrains parameter {name:?} is not a field name",
                class.name,
            )),
            // Python: not (field.store or field.inverse or field.inherited)
            Some(field) if !field.is_writeable_for_constrains() => warnings.push(format!(
                "method {}.?: @constrains parameter {name:?} is not writeable",
                class.name,
            )),
            Some(_) => {}
        }
    }
    warnings
}

/// The checks `BaseModel._onchange_methods` runs on `@api.onchange` parameters
/// (models.py:603-612): every parameter must be a field name. Duplicated
/// parameters are reported too (Python registers the method once per
/// occurrence; the port warns so that duplicates are visible).
pub fn check_onchange(class: &ModelClass, names: &[&str]) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for name in names {
        if !seen.insert(name.to_string()) {
            warnings.push(format!(
                "@api.onchange has a duplicated parameter {name:?} (must be field names)"
            ));
        }
        if class.field(name).is_none() {
            warnings.push(format!(
                "@api.onchange parameters must be field names -> not valid: {name:?}"
            ));
        }
    }
    warnings
}

/// The duplicate check for `@constrains` parameters (see [`check_onchange`]).
pub fn check_constrains_duplicates(names: &[&str]) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for name in names {
        if !seen.insert(name.to_string()) {
            warnings.push(format!(
                "@constrains has a duplicated parameter {name:?} (must be field names)"
            ));
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_depends() {
        assert!(validate_depends(&["partner_id.name", "partner_id.vat"]).is_ok());
        assert!(validate_depends(&["name", "company_id"]).is_ok());
        let err = validate_depends(&["id"]).unwrap_err();
        assert_eq!(err.to_string(), "Compute method cannot depend on field 'id'.");
        assert!(validate_depends(&["move_id.id"]).is_err());
        // a field merely *named* like the prefix of another is fine
        assert!(validate_depends(&["idea"]).is_ok());
    }

    #[test]
    fn test_validate_ondelete() {
        for policy in ["set null", "restrict", "cascade"] {
            assert!(validate_ondelete(policy).is_ok(), "{policy}");
        }
        assert!(validate_ondelete("no action").is_err());
    }

    #[test]
    fn test_flags_builders() {
        let flags = MethodFlags::default()
            .model()
            .readonly()
            .depends(&["a", "b.c"])
            .depends_context(&["company", "uid"])
            .ondelete(false)
            .ormcache("default", &["model_name", "mode"]);
        assert!(flags.model);
        assert!(flags.readonly);
        assert!(!flags.private_);
        assert_eq!(flags.depends, vec!["a", "b.c"]);
        assert_eq!(flags.depends_context, vec!["company", "uid"]);
        assert_eq!(flags.ondelete, Some(OndeleteFlag { at_uninstall: false }));
        assert_eq!(
            flags.ormcache,
            Some(OrmcacheSpec { cache_name: "default".into(), keys: vec!["model_name".into(), "mode".into()] })
        );
        // create_multi implies _api_model like Python
        let flags = MethodFlags::default().create_multi();
        assert!(flags.create_multi && flags.model);
        // returns
        let flags = MethodFlags::default().returns(Some("model"));
        assert_eq!(flags.returns, Some(ReturnsSpec { model: Some("model") }));
    }

    #[test]
    fn test_attrsetter_roundtrip() {
        let mut flags = MethodFlags::default();
        flags.attrsetter(MethodAttr::Constrains, FlagValue::Names(vec!["name".into()]));
        assert_eq!(flags.constrains, vec!["name"]);
        // a bool value on a names attribute is a programming error (Python
        // would silently set a foreign attribute; the port refuses)
        let result = std::panic::catch_unwind(move || {
            let mut flags = MethodFlags::default();
            flags.attrsetter(MethodAttr::Depends, FlagValue::Bool(true));
        });
        assert!(result.is_err());
    }
}
