//! Port of `odoo/addons/mail/models: models.py (888), res_company.py (63),
//! res_config_settings.py (192), res_groups.py (13), res_partner.py (306)`
//! (unit mail-mdl-models): the `Base` abstract extension of every model, and
//! the `res.company`, `res.config.settings`, `res.groups` and `res.partner`
//! extensions of the mail addon.
//!
//! The method bodies live in the submodules next to this file: `base` (the
//! `Base` description, its ORM overrides and its fields helpers),
//! `base_messaging` (the default/suggested recipients machinery),
//! `base_gateway` (the reply-to computation and the alias check), `base_tools`
//! (the HTML link and field-path helpers) and one module per remaining Python
//! file.

#[path = "models/base.rs"]
pub mod base;
#[path = "models/base_messaging.rs"]
pub mod base_messaging;
#[path = "models/base_gateway.rs"]
pub mod base_gateway;
#[path = "models/base_tools.rs"]
pub mod base_tools;
#[path = "models/res_company.rs"]
pub mod res_company;
#[path = "models/res_config_settings.rs"]
pub mod res_config_settings;
#[path = "models/res_groups.rs"]
pub mod res_groups;
#[path = "models/res_partner.rs"]
pub mod res_partner;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as its ids, contract §13; the receiver browses them on the
// model it knows).
// ---------------------------------------------------------------------------

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a dynamic call returned, when it must carry one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The classes of this unit, in the order of the Python files (`models.py`
/// first, then `res_company.py`, `res_config_settings.py`, `res_groups.py` and
/// `res_partner.py`), for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(base::Base),
        Arc::new(res_company::ResCompany),
        Arc::new(res_config_settings::ResConfigSettings),
        Arc::new(res_groups::ResGroups),
        Arc::new(res_partner::ResPartner),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        // `Base`, `ResCompany` and `ResGroups` are pure `_inherit` extensions
        // (no `_name`); `ResConfigSettings` extends `res.config.settings`
        // (no `_name` either); `ResPartner` keeps `res.partner` (the
        // redefinition case)
        assert_eq!(
            names,
            vec![
                None,
                None,
                None,
                None,
                Some("res.partner".to_string()),
            ]
        );
    }
}
