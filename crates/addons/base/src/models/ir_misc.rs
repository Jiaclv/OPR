//! Port of `odoo/addons/base/models`: `ir_sequence.py`, `ir_exports.py`,
//! `ir_filters.py`, `ir_ui_menu.py`, `ir_demo.py`, `ir_demo_failure.py`,
//! `ir_logging.py`, `ir_autovacuum.py` (unit base-ir-misc).
//!
//! One Rust submodule per Python file, all re-declared here so callers keep
//! `ir_misc::ir_sequence` etc.; the entry keeps only the submodule
//! declarations and the aggregated `defs()` (same split as
//! `odoo_tools::misc`, which ports `odoo/tools/misc.py` the same way).

// Explicit `#[path]` so the submodules resolve the same way both in the real
// crate (models.rs → src/models/ir_misc.rs) and in the unit scratch crates,
// which load ir_misc.rs through `#[path = ".../src/models/ir_misc.rs"]`.
#[path = "ir_misc/ir_sequence.rs"]
pub mod ir_sequence;
#[path = "ir_misc/ir_exports.rs"]
pub mod ir_exports;
#[path = "ir_misc/ir_filters.rs"]
pub mod ir_filters;
#[path = "ir_misc/ir_ui_menu.rs"]
pub mod ir_ui_menu;
#[path = "ir_misc/ir_demo.rs"]
pub mod ir_demo;
#[path = "ir_misc/ir_demo_failure.rs"]
pub mod ir_demo_failure;
#[path = "ir_misc/ir_logging.rs"]
pub mod ir_logging;
#[path = "ir_misc/ir_autovacuum.rs"]
pub mod ir_autovacuum;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The model classes of this unit, in the order of the Python files.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(ir_sequence::IrSequence),
        Arc::new(ir_sequence::IrSequenceDate_Range),
        Arc::new(ir_exports::IrExports),
        Arc::new(ir_exports::IrExportsLine),
        Arc::new(ir_filters::IrFilters),
        Arc::new(ir_ui_menu::IrUiMenu),
        Arc::new(ir_demo::IrDemo),
        Arc::new(ir_demo_failure::IrDemo_Failure),
        Arc::new(ir_demo_failure::IrDemo_FailureWizard),
        Arc::new(ir_logging::IrLogging),
        Arc::new(ir_autovacuum::IrAutovacuum),
    ]
}
