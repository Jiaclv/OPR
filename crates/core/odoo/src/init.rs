//! Port of `odoo/init.py`: Odoo initialization.
//!
//! The Python file checks the interpreter (optimization flag, Python
//! version), tunes the garbage collector, applies the library monkeypatches
//! and exposes the `odoo` namespace shortcuts:
//!
//! ```python
//! odoo.SUPERUSER_ID = SUPERUSER_ID
//! odoo._ = _
//! odoo._lt = _lt
//! odoo.Command = Command
//! ```
//!
//! Rust has no interpreter to check, no garbage collector to tune and no
//! monkeypatching; only the namespace shortcuts exist here.

/// `odoo.Command` (the shortcut to `odoo.orm.commands.Command`, defined in
/// this crate as the port of the Command enum).
pub use crate::value::Command;

/// `odoo.SUPERUSER_ID` (`orm/utils.py`: `SUPERUSER_ID = 1`).
pub const SUPERUSER_ID: i64 = 1;

// `odoo._` and `odoo._lt` (tools/translate) live in the odoo-tools crate;
// they are exposed from there once that unit is ported.
//
// Dropped (Python-specific machinery, see porting/status/base-config.md):
// - the RuntimeError for `sys.flags.optimize` (no interpreter optimization);
// - the Python version assert (`release.MIN_PY_VERSION`);
// - the `gc.set_threshold` / `tools.gc.gc_set_timing` tuning (no GC);
// - `_monkeypatches.patch_init()` (library monkeypatches).
