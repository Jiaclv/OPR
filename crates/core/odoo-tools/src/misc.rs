//! Port of `odoo/tools/misc.py` (unit: tools-a).
//!
//! `misc.py` is a large grab-bag; here it is split into topic submodules that
//! are all re-exported at this level, so callers keep writing
//! `odoo_tools::misc::xxx` exactly like Python's `odoo.tools.misc.xxx`:
//!
//! | Python symbols                          | Here                       |
//! |-----------------------------------------|----------------------------|
//! | file paths, subprocesses, `Sentinel`    | [`paths`]                  |
//! | iterables, sorting, `partition`, ...    | [`iter`]                   |
//! | `OrderedSet`, `Collector`, dict types   | [`collections`]            |
//! | lang/number/date formatting             | [`lang`]                   |
//! | logging helpers (`mute_logger`, ...)    | [`logging_helpers`]        |
//! | hashing / signing (`hmac`, `hash_sign`) | [`hash`]                   |
//! | `get_diff`, `diff_zip`                  | [`diff`]                   |
//!
//! Symbols implemented in other units and referenced by `misc.py` are `todo!()`
//! at their call site (see `porting/status/tools-a.md`).

// Explicit `#[path]` so the submodules resolve the same way both in the real
// crate (lib.rs → src/misc.rs) and in the unit scratch crates, which load
// misc.rs through `#[path = ".../src/misc.rs"]`.
#[path = "misc/collections.rs"]
pub mod collections;
#[path = "misc/diff.rs"]
pub mod diff;
#[path = "misc/hash.rs"]
pub mod hash;
#[path = "misc/iter.rs"]
pub mod iter;
#[path = "misc/lang.rs"]
pub mod lang;
#[path = "misc/logging_helpers.rs"]
pub mod logging_helpers;
#[path = "misc/paths.rs"]
pub mod paths;

pub use collections::*;
pub use diff::*;
pub use hash::*;
pub use iter::*;
pub use lang::*;
pub use logging_helpers::*;
pub use paths::*;
