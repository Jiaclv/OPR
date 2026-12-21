//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod account_analytic_applicability;
pub mod product_product;
pub mod sale_order;
pub mod sale_order_2;
pub mod sale_order_3;
pub mod sale_order_line;
pub mod sale_order_line_2;
pub mod utm_campaign;
#[path = "wizard/accrued_orders.rs"]
pub mod accrued_orders;
#[path = "report/account_invoice_report.rs"]
pub mod account_invoice_report;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(account_analytic_applicability::defs());
    all.extend(product_product::defs());
    all.extend(sale_order::defs());
    all.extend(sale_order_2::defs());
    all.extend(sale_order_3::defs());
    all.extend(sale_order_line::defs());
    all.extend(sale_order_line_2::defs());
    all.extend(utm_campaign::defs());
    all.extend(accrued_orders::defs());
    all.extend(account_invoice_report::defs());
    all
}
