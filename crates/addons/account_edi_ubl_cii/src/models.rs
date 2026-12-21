//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod account_edi_cii;
pub mod account_edi_cii_2;
pub mod account_edi_common;
pub mod account_edi_common_2;
pub mod account_edi_common_3;
pub mod account_edi_ubl;
pub mod account_edi_ubl_2;
pub mod account_edi_ubl_3;
pub mod account_edi_ubl_4;
pub mod account_edi_ubl_cen_en16931;
pub mod account_edi_xml_cii_facturx;
pub mod account_edi_xml_ubl_20;
pub mod account_edi_xml_ubl_bis3;
pub mod account_move_send;
#[path = "wizard/account_move_send_wizard.rs"]
pub mod account_move_send_wizard;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(account_edi_cii::defs());
    all.extend(account_edi_cii_2::defs());
    all.extend(account_edi_common::defs());
    all.extend(account_edi_common_2::defs());
    all.extend(account_edi_common_3::defs());
    all.extend(account_edi_ubl::defs());
    all.extend(account_edi_ubl_2::defs());
    all.extend(account_edi_ubl_3::defs());
    all.extend(account_edi_ubl_4::defs());
    all.extend(account_edi_ubl_cen_en16931::defs());
    all.extend(account_edi_xml_cii_facturx::defs());
    all.extend(account_edi_xml_ubl_20::defs());
    all.extend(account_edi_xml_ubl_bis3::defs());
    all.extend(account_move_send::defs());
    all.extend(account_move_send_wizard::defs());
    all
}
