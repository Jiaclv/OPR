//! Port of `odoo/addons/base/models/ir_actions_report.py`,
//! `report_paperformat.py` and `report_layout.py` (unit base-ir-actions-report).
//!
//! One submodule per Python file (the files are split because the port of
//! `ir_actions_report.py` alone is long):
//! - [`ir_actions_report`] -- `IrActionsReport` (`ir.actions.report`);
//! - [`report_paperformat`] -- `ReportPaperformat` (`report.paperformat`) and
//!   the `PAPER_SIZES` table;
//! - [`report_layout`] -- `ReportLayout` (`report.layout`).

// Explicit `#[path]`s: in the porting scratch crates this file is loaded
// through a `#[path]` attribute, and the default `mod x;` lookup does not
// find the sibling directory there (same layout as the other base units).
#[path = "ir_actions_report/ir_actions_report.rs"]
pub mod ir_actions_report;
#[path = "ir_actions_report/report_paperformat.rs"]
pub mod report_paperformat;
#[path = "ir_actions_report/report_layout.rs"]
pub mod report_layout;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The model classes of this unit, in the order of the Python files.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(ir_actions_report::IrActionsReport),
        Arc::new(report_paperformat::ReportPaperformat),
        Arc::new(report_layout::ReportLayout),
    ]
}
