//! Port of `odoo/addons/account/models: decimal_precision.py (15), digest.py
//! (38), ir_actions_report.py (99), ir_attachment.py (89), ir_http.py (11),
//! ir_module.py (140), kpi_provider.py (81), mail_message.py (161),
//! mail_template.py (16), merge_partner_automatic.py (9),
//! onboarding_onboarding.py (29), onboarding_onboarding_step.py (119)` (unit
//! account-mdl-decimal_precision).
//!
//! The twelve Python files are `_inherit` extensions of models the `base`,
//! `digest`, `mail`, `onboarding` and `base_setup` addons define; this unit
//! registers their fields and methods on those models
//! (`ModelMeta::extending(..)`). One submodule per Python file, each listing
//! its classes with `defs()` in the order of the Python source.

// Explicit `#[path]`s: in the porting scratch crates this file is loaded
// through a `#[path]` attribute, and the default `mod x;` lookup does not
// find the sibling directory there (same layout as the other account units).
#[path = "decimal_precision/decimal_precision.rs"]
pub mod decimal_precision;
#[path = "decimal_precision/digest.rs"]
pub mod digest;
#[path = "decimal_precision/ir_actions_report.rs"]
pub mod ir_actions_report;
#[path = "decimal_precision/ir_attachment.rs"]
pub mod ir_attachment;
#[path = "decimal_precision/ir_http.rs"]
pub mod ir_http;
#[path = "decimal_precision/ir_module.rs"]
pub mod ir_module;
#[path = "decimal_precision/kpi_provider.rs"]
pub mod kpi_provider;
#[path = "decimal_precision/mail_message.rs"]
pub mod mail_message;
#[path = "decimal_precision/mail_template.rs"]
pub mod mail_template;
#[path = "decimal_precision/merge_partner_automatic.rs"]
pub mod merge_partner_automatic;
#[path = "decimal_precision/onboarding_onboarding.rs"]
pub mod onboarding_onboarding;
#[path = "decimal_precision/onboarding_onboarding_step.rs"]
pub mod onboarding_onboarding_step;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(decimal_precision::defs());
    all.extend(digest::defs());
    all.extend(ir_actions_report::defs());
    all.extend(ir_attachment::defs());
    all.extend(ir_http::defs());
    all.extend(ir_module::defs());
    all.extend(kpi_provider::defs());
    all.extend(mail_message::defs());
    all.extend(mail_template::defs());
    all.extend(merge_partner_automatic::defs());
    all.extend(onboarding_onboarding::defs());
    all.extend(onboarding_onboarding_step::defs());
    all
}
