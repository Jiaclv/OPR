//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod ir_model;
pub mod ir_model_fields;
pub mod ir_model_data;
pub mod ir_fields;
pub mod ir_misc;
pub mod ir_ui_view;
pub mod ir_ui_view_2;
pub mod ir_ui_view_base;
pub mod ir_qweb;
pub mod ir_qweb_2;
pub mod ir_qweb_render;
pub mod ir_actions;
pub mod ir_actions_server;
pub mod ir_actions_report;
pub mod ir_attachment;
pub mod mixins;
pub mod ir_module;
pub mod ir_http;
pub mod res_partner;
pub mod res_partner_2;
pub mod res_users;
pub mod res_users_2;
pub mod ir_cron;
pub mod ir_mail_server;
pub mod assetsbundle;
pub mod ir_access;
pub mod res_groups;
pub mod res_company;
pub mod res_currency;
pub mod res_config;
#[path = "wizard/partner_merge.rs"]
pub mod partner_merge;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(ir_model::defs());
    all.extend(ir_model_fields::defs());
    all.extend(ir_model_data::defs());
    all.extend(ir_fields::defs());
    all.extend(ir_misc::defs());
    all.extend(ir_ui_view::defs());
    all.extend(ir_ui_view_2::defs());
    all.extend(ir_ui_view_base::defs());
    all.extend(ir_qweb::defs());
    all.extend(ir_qweb_2::defs());
    all.extend(ir_qweb_render::defs());
    all.extend(ir_actions::defs());
    all.extend(ir_actions_server::defs());
    all.extend(ir_actions_report::defs());
    all.extend(ir_attachment::defs());
    all.extend(mixins::defs());
    all.extend(ir_module::defs());
    all.extend(ir_http::defs());
    all.extend(res_partner::defs());
    all.extend(res_partner_2::defs());
    all.extend(res_users::defs());
    all.extend(res_users_2::defs());
    all.extend(ir_cron::defs());
    all.extend(ir_mail_server::defs());
    all.extend(assetsbundle::defs());
    all.extend(ir_access::defs());
    all.extend(res_groups::defs());
    all.extend(res_company::defs());
    all.extend(res_currency::defs());
    all.extend(res_config::defs());
    all.extend(partner_merge::defs());
    all
}
