//! Port of the model files of the `account` addon (unit
//! account-mdl-res_currency): `res_currency.py`, `res_currency_rate_consolidation_mixin.py`,
//! `res_groups.py`, `res_partner_bank.py`, `res_users.py`, `sequence_mixin.py`,
//! `template_generic_coa.py` and `uom_uom.py`.
//!
//! The nine Python classes of these files live in the submodules next to this
//! file, by theme:
//! - [`currency`]: `ResCurrency` (`res.currency`) and `ResCurrencyRate`
//!   (`res.currency.rate`);
//! - [`consolidation_mixin`]: `ConsolidationRateMixin`
//!   (`res.currency.rate.consolidation.mixin`);
//! - [`res_groups`]: the `ResGroups` extension of `res.groups`;
//! - [`partner_bank`]: `ResPartnerBank` (`res.partner.bank`), with its
//!   `partner_bank_methods` / `partner_bank_qr` submodules;
//! - [`res_users`]: the `ResGroups` class of `res_users.py` (a `res.users`
//!   extension, despite the Python class name);
//! - [`sequence_mixin`] + [`sequence_methods`] + [`sequence_regex`]:
//!   `SequenceMixin` (`sequence.mixin`);
//! - [`template_generic_coa`]: the `AccountChartTemplate` extension of the
//!   generic chart of accounts;
//! - [`uom_uom`]: `UomUom` (`uom.uom`).
//!
//! [`sequence_mixin`]: self::sequence_mixin
//! [`sequence_methods`]: self::sequence_methods
//! [`sequence_regex`]: self::sequence_regex

#[path = "res_currency/currency.rs"]
pub mod currency;
#[path = "res_currency/consolidation_mixin.rs"]
pub mod consolidation_mixin;
#[path = "res_currency/res_groups.rs"]
pub mod res_groups;
#[path = "res_currency/partner_bank.rs"]
pub mod partner_bank;
#[path = "res_currency/res_users.rs"]
pub mod res_users;
#[path = "res_currency/sequence_mixin.rs"]
pub mod sequence_mixin;
#[path = "res_currency/sequence_methods.rs"]
pub mod sequence_methods;
#[path = "res_currency/sequence_regex.rs"]
pub mod sequence_regex;
#[path = "res_currency/template_generic_coa.rs"]
pub mod template_generic_coa;
#[path = "res_currency/uom_uom.rs"]
pub mod uom_uom;
#[path = "res_currency/shared.rs"]
pub mod shared;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;

/// The model classes of the eight Python files, in the order Python would
/// register them (the file order, then the class order of each file):
/// `ResCurrency`, `ResCurrencyRate` (res_currency.py), `ConsolidationRateMixin`
/// (res_currency_rate_consolidation_mixin.py), `ResGroups` (res_groups.py),
/// `ResPartnerBank` (res_partner_bank.py), `ResGroups` (res_users.py),
/// `SequenceMixin` (sequence_mixin.py), `AccountChartTemplate`
/// (template_generic_coa.py) and `UomUom` (uom_uom.py).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(currency::ResCurrency),
        Arc::new(currency::ResCurrencyRate),
        Arc::new(consolidation_mixin::ConsolidationRateMixin),
        Arc::new(res_groups::ResGroups),
        Arc::new(partner_bank::ResPartnerBank),
        Arc::new(res_users::ResGroups),
        Arc::new(sequence_mixin::SequenceMixin),
        Arc::new(template_generic_coa::AccountChartTemplate),
        Arc::new(uom_uom::UomUom),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_nine_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                None, // ResCurrency: a pure extension of res.currency
                None, // ResCurrencyRate: a pure extension of res.currency.rate
                Some("res.currency.rate.consolidation.mixin".to_string()),
                None, // ResGroups (res_groups.py): a pure extension of res.groups
                Some("res.partner.bank".to_string()),
                None, // ResGroups (res_users.py): a pure extension of res.users
                Some("sequence.mixin".to_string()),
                None, // AccountChartTemplate: a pure extension of account.chart.template
                None, // UomUom: a pure extension of uom.uom
            ]
        );
        // the inherit declarations, in the same order
        let inherits: Vec<Vec<String>> = defs.iter().map(|def| def.meta().inherit.clone()).collect();
        assert_eq!(inherits[0], vec!["res.currency".to_string()]);
        assert_eq!(inherits[1], vec!["res.currency.rate".to_string()]);
        assert!(inherits[2].is_empty());
        assert_eq!(inherits[3], vec!["res.groups".to_string()]);
        assert_eq!(
            inherits[4],
            vec![
                "res.partner.bank".to_string(),
                "mail.thread".to_string(),
                "mail.activity.mixin".to_string(),
            ]
        );
        assert_eq!(inherits[5], vec!["res.users".to_string()]);
        assert!(inherits[6].is_empty());
        assert_eq!(inherits[7], vec!["account.chart.template".to_string()]);
        assert_eq!(inherits[8], vec!["uom.uom".to_string()]);
    }
}
