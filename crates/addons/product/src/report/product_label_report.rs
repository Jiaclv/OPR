//! Port of `odoo/addons/product/report: product_label_report.py (114) and
//! product_pricelist_report.py (96)` (unit product-rep-product_label_report):
//! the abstract models behind the label reports (`report.product.label.base`
//! and the pdf / dymo / zpl `_get_report_values` entry points) and the
//! pricelist report (`report.product.report_pricelist`). One submodule per
//! Python file next to this entry file, each holding the `ModelDef` of its
//! classes and the bodies of their methods: `label_report` (the four label
//! report classes) and `pricelist_report` (`ProductPricelistReport`).

#[path = "product_label_report/shared.rs"]
pub mod shared;
#[path = "product_label_report/label_report.rs"]
pub mod label_report;
#[path = "product_label_report/pricelist_report.rs"]
pub mod pricelist_report;

use std::sync::Arc;

// The unit convention: every file starts with the prelude import. This file
// only describes metadata, so nothing of the prelude is used yet (the
// submodules carry the bodies).
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(label_report::ReportLabelBase),
        Arc::new(label_report::ReportLabelPdf),
        Arc::new(label_report::ReportLabelDymo),
        Arc::new(label_report::ReportLabelZpl),
        Arc::new(pricelist_report::ProductPricelistReport),
    ]
}

#[cfg(test)]
#[path = "product_label_report/tests.rs"]
mod tests;
