//! Port of `odoo/addons/base/models/res_partner.py` lines 1400-2492 -- the
//! second part of `ResPartner` (the partner-identifier machinery and the
//! per-country VAT check/format helpers) and `ResPartnerIndustry` -- plus
//! `odoo/addons/base/models/res_partner_bank.py` (`ResPartnerBank` and the
//! account-number sanitization).
//! (unit base-res-partner-2)
//!
//! The definition of `res.partner` (its fields and the methods whose `def`
//! is before line 1400) is ported by unit base-res-partner in
//! `models/res_partner.rs`; this unit contributes a pure `_inherit`
//! extension (`ResPartner2`) that only registers its own methods.

// The submodules live in the `res_partner_2/` directory; explicit `#[path]`
// entries keep the resolution identical whether this file is declared from
// `src/models.rs` or loaded by a porting-unit scratch crate.
#[path = "res_partner_2/res_partner.rs"]
pub mod res_partner;
#[path = "res_partner_2/res_partner_bank.rs"]
pub mod res_partner_bank;
#[path = "res_partner_2/res_partner_vat.rs"]
pub mod res_partner_vat;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The model classes of this unit, in the order of the Python files
/// (`res_partner.py` first, then `res_partner_bank.py`).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(res_partner::ResPartner2),
        Arc::new(res_partner::ResPartnerIndustry),
        Arc::new(res_partner_bank::ResPartnerBank),
    ]
}
