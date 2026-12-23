//! Port of the `odoo/addons/analytic/models/` package (unit
//! analytic-mdl-analytic_account): `analytic_account.py` (235),
//! `analytic_distribution_model.py` (98), `analytic_line.py` (288),
//! `analytic_mixin.py` (323), `analytic_plan.py` (495), `ir_config_parameter.py`
//! (29), `res_config_settings.py` (10) and `res_groups.py` (13).
//!
//! One submodule per Python file under `analytic_account/`, and one zero-sized
//! struct + `ModelDef` per Python class. `defs()` lists the classes in the
//! order of the Python files (the order the registry loads them in).

#[path = "analytic_account/shared.rs"]
pub mod shared;
#[path = "analytic_account/analytic_account_model.rs"]
pub mod analytic_account_model;
#[path = "analytic_account/analytic_distribution_model.rs"]
pub mod analytic_distribution_model;
#[path = "analytic_account/analytic_line.rs"]
pub mod analytic_line;
#[path = "analytic_account/analytic_mixin.rs"]
pub mod analytic_mixin;
#[path = "analytic_account/analytic_plan.rs"]
pub mod analytic_plan;
#[path = "analytic_account/ir_config_parameter.rs"]
pub mod ir_config_parameter;
#[path = "analytic_account/res_config_settings.rs"]
pub mod res_config_settings;
#[path = "analytic_account/res_groups.rs"]
pub mod res_groups;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The model classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(analytic_account_model::AccountAnalyticAccount),
        Arc::new(analytic_distribution_model::AccountAnalyticDistributionModel),
        Arc::new(analytic_line::AnalyticPlanFieldsMixin),
        Arc::new(analytic_line::AccountAnalyticLine),
        Arc::new(analytic_mixin::AnalyticMixin),
        Arc::new(analytic_plan::AccountAnalyticPlan),
        Arc::new(analytic_plan::AccountAnalyticApplicability),
        Arc::new(ir_config_parameter::IrConfigParameter),
        Arc::new(res_config_settings::ResConfigSettings),
        Arc::new(res_groups::ResGroups),
    ]
}
