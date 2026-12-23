//! Port of `odoo/addons/mail/tools/store_handler.py` (unit
//! mail-tls-store_handler).
//!
//! The registry of the `/mail/store` fetch handlers: which fetch name runs
//! which controller method (`func_name`), for which audience, and whether it
//! only reads. Python registers the handlers through the `@store_handler`
//! class-body descriptor; the port keeps the same registry data and exposes
//! the same operations, with the two seams that need other units left as
//! `todo!()`:
//!
//! - `execute_for_user` needs the `Store` type (unit mail-tls-discuss) and the
//!   `StoreController` the handlers are methods of (mail controllers unit);
//! - `StoreHandlerMethod::set_name` (Python `__set_name__`) needs the
//!   `StoreController` to validate the owner class.
//!
//! `Store` crosses the dynamic dispatch as its token value
//! (`Store::to_value` / `Store::from_value`, `odoo::tokens`), per the porting
//! convention for objects crossing dynamic calls.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use odoo::prelude::*;
use odoo_http::routing_map::Controller;

/// `_logger = logging.getLogger(__name__)`
const _LOGGER_NAME: &str = "odoo.addons.mail.tools.store_handler";

/// `AUDIENCE = Literal["everyone", "logged_in", "internal"]`:
/// `ALLOWED_AUDIENCE = get_args(AUDIENCE)`.
pub const ALLOWED_AUDIENCE: [&str; 3] = ["everyone", "logged_in", "internal"];

/// The `AUDIENCE` literal: who may trigger a store handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// `"everyone"`: also public (not logged in) users.
    Everyone,
    /// `"logged_in"`: any logged in user, portal included.
    LoggedIn,
    /// `"internal"`: internal users only (the Python default).
    Internal,
}

impl Audience {
    /// The literal string (`AUDIENCE` value).
    pub fn as_str(self) -> &'static str {
        match self {
            Audience::Everyone => "everyone",
            Audience::LoggedIn => "logged_in",
            Audience::Internal => "internal",
        }
    }

    /// The literal string → `Audience`, `None` outside `ALLOWED_AUDIENCE`
    /// (the `assert audience in ALLOWED_AUDIENCE` of `add`).
    pub fn parse(value: &str) -> Option<Audience> {
        match value {
            "everyone" => Some(Audience::Everyone),
            "logged_in" => Some(Audience::LoggedIn),
            "internal" => Some(Audience::Internal),
            _ => None,
        }
    }
}

impl std::fmt::Display for Audience {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `StoreHandler(NamedTuple)`: one entry of the registry.
#[derive(Debug, Clone)]
pub struct StoreHandler {
    /// `audience: AUDIENCE`
    pub audience: Audience,
    /// `func_name: str` — the name of the controller method.
    pub func_name: String,
    /// `readonly: bool` — whether handling the fetch does not write.
    pub readonly: bool,
}

/// `StoreHandlerRegistry`: the handlers by fetch name.
///
/// The Python `_items` dict is never iterated in order, so the port keeps a
/// `HashMap`.
pub struct StoreHandlerRegistry {
    /// `_items: dict[str, StoreHandler]`
    items: HashMap<String, StoreHandler>,
}

impl Default for StoreHandlerRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl StoreHandlerRegistry {
    /// `__init__`.
    pub fn new() -> Self {
        StoreHandlerRegistry { items: HashMap::new() }
    }

    /// `add(name, func_name, *, audience="internal", readonly=False)`:
    /// register a handler. The Python `assert`s become internal errors with
    /// the same messages (the audience assert is enforced by the `Audience`
    /// type itself).
    pub fn add(&mut self, name: &str, func_name: &str, audience: Audience, readonly: bool) -> OdooResult<()> {
        if let Some(existing) = self.items.get(name) {
            return Err(OdooError::internal(format!(
                "Store handler \"{name}\" already registered with a different function: \
                 existing \"{}\", received \"{func_name}\"",
                existing.func_name,
            )));
        }
        Self::_validate_func_name(func_name)?;
        self.items.insert(
            name.to_string(),
            StoreHandler { audience, func_name: func_name.to_string(), readonly },
        );
        Ok(())
    }

    /// `execute_for_user(controller, store, fetch_params)`: run the handlers
    /// the user has access to for every fetch param, keeping `store.data_id`
    /// set to the fetched record id while its handler runs.
    pub async fn execute_for_user(
        &self,
        _controller: &Controller,
        _store: Value,
        _fetch_params: &Value,
    ) -> OdooResult<()> {
        todo!(
            "TODO(port): mail/tools/store_handler.py:45 uses mail.tools.discuss.Store \
             (unit mail-tls-discuss) and dispatches to \
             mail.controllers.store.StoreController methods (mail controllers unit)"
        )
    }

    /// `is_fetch_readonly(fetch_params)`: whether every requested handler is
    /// registered as readonly (unknown names are readonly, like the Python
    /// that skips them).
    pub fn is_fetch_readonly(&self, fetch_params: &Value) -> bool {
        for fetch_param in fetch_params_elements(fetch_params) {
            let (name, _, _) = Self::_parse_fetch_param(&fetch_param);
            if let Some(entry) = self.items.get(&name) {
                if !entry.readonly {
                    return false;
                }
            }
        }
        true
    }

    /// `_parse_fetch_param(param)`: a fetch param is either a plain name or a
    /// `(name, params, data_id)` tuple — `(param, None, None)` for a string,
    /// else the first three of `[*param, None, None]`.
    pub fn _parse_fetch_param(param: &Value) -> (String, Option<Value>, Option<i64>) {
        if let Some(name) = param.as_str() {
            return (name.to_string(), None, None);
        }
        let name = param.idx(0).and_then(Value::as_str).unwrap_or_default().to_string();
        let params = param.idx(1).filter(|value| !value.is_null()).cloned();
        let data_id = param.idx(2).and_then(Value::as_i64);
        (name, params, data_id)
    }

    /// `_validate_func_name(func_name)`: the handler functions are looked up
    /// with `getattr(controller, func_name)`, so their name must start with
    /// `"store_"` (the `assert` of the Python, as an internal error).
    pub fn _validate_func_name(func_name: &str) -> OdooResult<()> {
        if !func_name.starts_with("store_") {
            return Err(OdooError::internal(format!(
                "Store handler function name must start with \"store_\", received \"{func_name}\""
            )));
        }
        Ok(())
    }
}

/// The elements Python's `for fetch_param in fetch_params` would visit —
/// `Iterable | str`: a string iterates its characters. (The route always posts
/// a JSON array; other types are treated as empty, where Python would raise a
/// `TypeError`.)
fn fetch_params_elements(fetch_params: &Value) -> Vec<Value> {
    match fetch_params {
        Value::Array(items) | Value::Tuple(items) => items.clone(),
        Value::Str(s) => s.chars().map(|c| Value::from(c.to_string())).collect(),
        _ => {
            log::warn!(target: _LOGGER_NAME, "fetch_params is not an array or a string: {}", fetch_params.py_repr());
            Vec::new()
        }
    }
}

/// `store_handler_registry = StoreHandlerRegistry()`: the module-level
/// singleton. Python touches the object directly; the port hands out the mutex
/// guard of the one instance.
static STORE_HANDLER_REGISTRY: LazyLock<Mutex<StoreHandlerRegistry>> =
    LazyLock::new(|| Mutex::new(StoreHandlerRegistry::new()));

pub fn store_handler_registry() -> MutexGuard<'static, StoreHandlerRegistry> {
    STORE_HANDLER_REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

/// `StoreHandlerMethod`: the descriptor returned by ``@store_handler``.
///
/// Registration is deferred to `__set_name__` so the owning class is known when
/// the handler registers, and can be validated to be a `StoreController`
/// subclass. Rust has no descriptors and no class-body hook: the controllers
/// unit calls [`StoreHandlerMethod::set_name`] where the Python class body
/// would trigger `__set_name__`. Python stores the function and dispatches by
/// its `__name__` at runtime (`getattr(controller, entry.func_name)`), so only
/// the names are carried here.
#[derive(Debug, Clone)]
pub struct StoreHandlerMethod {
    /// `name`: the fetch name registered in [`store_handler_registry`].
    pub name: &'static str,
    /// `func.__name__` — explicit in Rust, functions have no runtime name.
    pub func_name: &'static str,
    /// `audience: AUDIENCE`
    pub audience: Audience,
    /// `readonly: bool`
    pub readonly: bool,
}

impl StoreHandlerMethod {
    /// `__set_name__(owner, attr_name)`: validate that the owner is a
    /// `StoreController` subclass and register the handler in
    /// [`store_handler_registry`] (`store_handler_registry().add(self.name,
    /// self.func_name, self.audience, self.readonly)`).
    pub fn set_name(&self, _owner: &str) -> OdooResult<()> {
        todo!(
            "TODO(port): mail/tools/store_handler.py:124 checks \
             issubclass(owner, StoreController) (mail controllers unit)"
        )
    }
}

/// `@store_handler(name, *, audience="internal", readonly=True)`: mark a
/// controller method as a store handler. The Python decorator wraps the
/// function in a [`StoreHandlerMethod`]; Rust functions have no runtime name,
/// so `func_name` (its `__name__`) is passed explicitly.
pub fn store_handler(name: &'static str, func_name: &'static str, audience: Audience, readonly: bool) -> StoreHandlerMethod {
    StoreHandlerMethod { name, func_name, audience, readonly }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `add` then `is_fetch_readonly` follows the `readonly` flags: one
    /// writable handler makes the whole fetch writable, unknown names count as
    /// readonly.
    #[test]
    fn is_fetch_readonly_flags() {
        let mut registry = StoreHandlerRegistry::new();
        registry.add("store_writable", "store_writable", Audience::Internal, false).unwrap();
        registry.add("store_readable", "store_readable", Audience::Everyone, true).unwrap();

        assert!(!registry.is_fetch_readonly(&v!(["store_writable"])));
        assert!(registry.is_fetch_readonly(&v!(["store_readable"])));
        // one writable handler among the fetch params is enough
        assert!(!registry.is_fetch_readonly(&v!(["store_readable", "store_writable"])));
        // unknown names are skipped (readonly)
        assert!(registry.is_fetch_readonly(&v!(["store_unknown"])));
        assert!(registry.is_fetch_readonly(&v!([])));
        // the params and data_id of a fetch param do not change the answer
        assert!(registry.is_fetch_readonly(&v!([v!(["store_readable", v!({}), 7])])));
        // a writable handler inside its params is still seen (the name is the
        // first element)
        assert!(!registry.is_fetch_readonly(&v!([v!(["store_writable", v!({"id": 1})])])));
    }

    /// A string `fetch_params` iterates character by character in Python, so
    /// no handler matches and the fetch is readonly.
    #[test]
    fn is_fetch_readonly_of_a_string() {
        let mut registry = StoreHandlerRegistry::new();
        registry.add("store_writable", "store_writable", Audience::Internal, false).unwrap();
        assert!(registry.is_fetch_readonly(&Value::from("store_writable")));
    }

    /// `_parse_fetch_param`: a plain string is `(name, None, None)`, a
    /// sequence is its first three elements padded with `None`.
    #[test]
    fn parse_fetch_param() {
        assert_eq!(StoreHandlerRegistry::_parse_fetch_param(&Value::from("store_x")).0, "store_x");
        let (name, params, data_id) = StoreHandlerRegistry::_parse_fetch_param(&Value::from("store_x"));
        assert_eq!(name, "store_x");
        assert!(params.is_none() && data_id.is_none());

        let (name, params, data_id) = StoreHandlerRegistry::_parse_fetch_param(&v!(["store_x"]));
        assert_eq!(name, "store_x");
        assert!(params.is_none() && data_id.is_none());

        let (name, params, data_id) = StoreHandlerRegistry::_parse_fetch_param(&v!(["store_x", v!({"id": 3})]));
        assert_eq!(name, "store_x");
        assert_eq!(params.unwrap().get("id").and_then(Value::as_i64), Some(3));
        assert!(data_id.is_none());

        let (name, params, data_id) =
            StoreHandlerRegistry::_parse_fetch_param(&v!(["store_x", v!({}), 7, "extra"]));
        assert_eq!(name, "store_x");
        assert!(params.as_ref().map(Value::is_empty).unwrap_or(false));
        assert_eq!(data_id, Some(7));
    }

    /// `add` keeps the Python `assert`s: no duplicate names and a `store_`
    /// function name prefix.
    #[test]
    fn add_validations() {
        let mut registry = StoreHandlerRegistry::new();
        registry.add("store_x", "store_x", Audience::Internal, false).unwrap();

        let error = registry.add("store_x", "store_y", Audience::Internal, false).unwrap_err();
        assert!(error.to_string().contains("already registered"), "{error}");
        assert!(error.to_string().contains("existing \"store_x\""), "{error}");

        let error = registry.add("store_z", "not_store_prefixed", Audience::Internal, false).unwrap_err();
        assert!(error.to_string().contains("must start with"), "{error}");

        // the audience literal is validated by the type
        assert!(Audience::parse("everyone").is_some());
        assert_eq!(Audience::parse("logged_in"), Some(Audience::LoggedIn));
        assert_eq!(Audience::parse("superuser"), None);
        assert_eq!(ALLOWED_AUDIENCE, ["everyone", "logged_in", "internal"]);
        assert_eq!(Audience::Internal.to_string(), "internal");
    }

    /// The singleton `store_handler_registry` is the one instance all callers
    /// share.
    #[test]
    fn registry_singleton() {
        store_handler_registry().add("store_singleton_test", "store_singleton_test", Audience::Everyone, true).unwrap();
        assert!(store_handler_registry().is_fetch_readonly(&v!(["store_singleton_test"])));
        // the entry survives the guard being dropped
        assert!(store_handler_registry().is_fetch_readonly(&v!(["store_singleton_test"])));
        store_handler_registry().add("store_singleton_test", "store_singleton_test", Audience::Everyone, true).unwrap_err();
    }
}
