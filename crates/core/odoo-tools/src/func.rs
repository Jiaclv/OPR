//! Port of `odoo/tools/func.py` (unit: tools-a).
//!
//! Python's decorator / descriptor / metaclass helpers map onto Rust as
//! follows:
//!
//! | Python                     | Here                                            |
//! |----------------------------|-------------------------------------------------|
//! | `conditional(cond, deco)`  | [`conditional`]                                 |
//! | `filter_kwargs(func, kw)`  | [`filter_kwargs`] (the signature is a list of accepted parameter names — Rust cannot introspect one) |
//! | `synchronized` / `locked`  | [`Synchronized`] / [`locked`]                    |
//! | `frame_codeinfo(frame)`    | [`frame_codeinfo`] (`std::panic::Location`, no back-navigation) |
//! | `classproperty`            | Dropped — use associated functions or `static X: LazyLock<T>` |
//! | `lazy_classproperty`       | Dropped — `static X: LazyLock<T> = LazyLock::new(|| ...)` |
//! | `reset_lazy_classproperties` | Dropped — no class-level caches; reset your own `OnceLock` caches explicitly (`OnceLock::take`) |
//! | `lazy`                     | Dropped — `std::sync::LazyLock` / `OnceLock`     |
//! | `deprecated`               | Dropped — the `#[deprecated]` attribute          |
//! | `reset_cached_properties`  | Dropped — Rust structs have no attribute dict; cached values are explicit fields reset explicitly |

use std::sync::{Mutex, MutexGuard};

use odoo::prelude::*;

/// Decorator for a conditionally applied decorator.
///
/// Example (Python)::
///
/// ```text
/// @conditional(get_config('use_cache'), ormcache)
/// def fn():
///     pass
/// ```
///
/// In Rust the call sites pass the decorator they built (or a no-op builder):
///
/// ```text
/// let builder = conditional(use_cache, |f| cache_wrapper(f));
/// let function = builder(function);
/// ```
pub fn conditional<T>(condition: bool, decorator: impl Fn(T) -> T) -> impl Fn(T) -> T {
    move |input: T| {
        if condition {
            decorator(input)
        } else {
            input
        }
    }
}

/// Filter the given keyword arguments to only return the kwargs that bind to
/// the function's signature.
///
/// Rust cannot introspect a function signature, so the accepted parameter
/// names are given explicitly (`params`), and `has_var_keyword` stands for
/// the Python `**kwargs` parameter (which accepts everything).
pub fn filter_kwargs(params: &[&str], has_var_keyword: bool, kwargs: &Object) -> Object {
    if has_var_keyword {
        return kwargs.clone();
    }
    kwargs
        .iter()
        .filter(|(key, _)| params.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The `@synchronized(lock_attr='_lock')` decorator as a type: wraps a value
/// and runs every access under the lock (the Python version locks
/// `inst._lock` around each decorated method call).
pub struct Synchronized<T> {
    lock: Mutex<T>,
}

impl<T> Synchronized<T> {
    /// `Synchronized(value)`: the locked instance.
    pub fn new(value: T) -> Self {
        Synchronized { lock: Mutex::new(value) }
    }

    /// Run `f` on the wrapped value under the lock.
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut guard = self.lock();
        f(&mut guard)
    }

    /// `getattr(inst, lock_attr)`: the lock itself.
    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Consume the wrapper, returning the wrapped value.
    pub fn into_inner(self) -> T {
        self.lock.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// `locked = synchronized()`: run `f` under the given lock. This is the
/// per-call equivalent of the Python `@locked` method decorator; the lock is
/// the instance's `_lock` attribute in Python, an explicit `Mutex` here.
pub fn locked<T, R>(lock: &Mutex<T>, f: impl FnOnce(&mut T) -> R) -> R {
    let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut guard)
}

/// `frame_codeinfo(fframe, back=0)`: return a `(filename, line)` pair for a
/// previous frame — Rust has no interpreter frames to walk, so this reports
/// the call site of the function itself (`#[track_caller]`); the `back`
/// parameter has no equivalent.
#[track_caller]
pub fn frame_codeinfo() -> (&'static str, u32) {
    let location = std::panic::Location::caller();
    (location.file(), location.line())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn test_conditional() {
        // the decorator is applied only when the condition holds
        let with = conditional(true, |x: i64| x * 2);
        assert_eq!(with(21), 42);
        let without = conditional(false, |x: i64| x * 2);
        assert_eq!(without(21), 21);
    }

    #[test]
    fn test_filter_kwargs() {
        let kwargs = vals! {"name": "desk", "qty": 2, "unknown": true};
        // only the parameters of the function are kept
        let filtered = filter_kwargs(&["name", "qty"], false, &kwargs);
        assert_eq!(filtered.len(), 2);
        assert!(filtered.contains_key("name"));
        assert!(!filtered.contains_key("unknown"));
        // **kwargs accepts everything
        let filtered = filter_kwargs(&[], true, &kwargs);
        assert_eq!(filtered.len(), 3);
    }

    #[test]
    fn test_synchronized() {
        let sync = Arc::new(Synchronized::new(0i64));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let sync = Arc::clone(&sync);
                std::thread::spawn(move || sync.with(|value| *value += 1))
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(sync.with(|value| *value), 4);
    }

    #[test]
    fn test_locked() {
        let lock = Mutex::new(vec!["a"]);
        locked(&lock, |value| value.push("b"));
        locked(&lock, |value| value.push("c"));
        assert_eq!(*lock.lock().unwrap(), vec!["a", "b", "c"]);
    }

    #[test]
    fn test_frame_codeinfo() {
        let (file, line) = frame_codeinfo();
        assert!(file.ends_with("func.rs"));
        let (_, line2) = frame_codeinfo();
        assert!(line2 >= line);
    }
}
