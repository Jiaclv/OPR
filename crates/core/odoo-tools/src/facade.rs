//! Port of `odoo/tools/facade.py` (unit: tools-a).
//!
//! The Python `Proxy` is a metaclass-based facade: `ProxyAttr` / `ProxyFunc`
//! descriptors forward a *curated subset* of the wrapped object's attributes
//! and methods (with optional casting), `ProxyMeta` rewrites the class at
//! creation, and the proxy even fakes `__class__`. Rust has no descriptors,
//! no metaclasses and no runtime attribute machinery, so the only portable
//! part is the delegation itself: [`Proxy<T>`] forwards *everything* to the
//! wrapped instance through `Deref`/`DerefMut`.
//!
//! Dropped (no Rust equivalent — the porting code must replace them):
//! - `ProxyAttr`, `ProxyFunc`: curated exposure with type casting — define an
//!   explicit trait or wrapper struct exposing exactly the intended surface
//!   (the ORM unit builds such wrappers itself, e.g. around cursors).
//! - `ProxyMeta`, the `__class__` faking and `functools.update_wrapper`
//!   metadata copying: Python introspection tricks with no effect in Rust.
//!
//! Usage: `Proxy::new(instance)` then call the wrapped object's methods
//! through the proxy (deref coercion), exactly like the Python proxy whose
//! `__repr__`/`__str__`/methods forward to the wrapped instance.

use std::ops::{Deref, DerefMut};

/// A proxy class implementing the Facade pattern: delegates to an underlying
/// instance while exposing its interface (`Deref` forwards the whole surface;
/// to expose a curated subset like the Python descriptors do, wrap this in a
/// type implementing the intended interface).
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
pub struct Proxy<T> {
    wrapped: T,
}

impl<T> Proxy<T> {
    /// Initializes the proxy by setting the wrapped instance.
    ///
    /// * `instance`: the instance of the class to be wrapped.
    pub fn new(instance: T) -> Self {
        Proxy { wrapped: instance }
    }

    /// The wrapped instance (`_wrapped__`).
    pub fn wrapped(&self) -> &T {
        &self.wrapped
    }

    /// The wrapped instance, mutably.
    pub fn wrapped_mut(&mut self) -> &mut T {
        &mut self.wrapped
    }

    /// Unwrap the proxy.
    pub fn into_inner(self) -> T {
        self.wrapped
    }
}

impl<T> Deref for Proxy<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.wrapped
    }
}

impl<T> DerefMut for Proxy<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.wrapped
    }
}

impl<T: std::fmt::Display> std::fmt::Display for Proxy<T> {
    /// `__repr__` / `__str__` forwarding (`ProxyMeta` installs them).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.wrapped.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_proxy_delegates() {
        let proxy = Proxy::new(vec![1, 2, 3]);
        // method calls forward to the wrapped instance
        assert_eq!(proxy.len(), 3);
        assert_eq!(proxy.get(1), Some(&2));
        assert_eq!(proxy.wrapped(), &vec![1, 2, 3]);
        assert_eq!(proxy.into_inner(), vec![1, 2, 3]);
    }

    #[test]
    fn test_proxy_mutates_wrapped() {
        let mut proxy = Proxy::new(String::from("hello"));
        proxy.push_str(" world");
        assert_eq!(proxy.as_str(), "hello world");
        assert_eq!(proxy.to_string(), "hello world"); // Display forwarded
    }

    #[test]
    fn test_proxy_display() {
        let proxy = Proxy::new(42i64);
        assert_eq!(proxy.to_string(), "42");
    }
}
