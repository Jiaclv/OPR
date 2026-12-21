//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod fetchmail;
pub mod ir_ui_menu;
pub mod mail_activity_mixin;
pub mod mail_alias_domain;
pub mod mail_followers;
pub mod mail_mail;
pub mod mail_message;
pub mod mail_message_2;
pub mod mail_message_3;
pub mod mail_message_link_preview;
pub mod mail_render_mixin;
pub mod mail_template;
pub mod mail_thread;
pub mod mail_thread_2;
pub mod mail_thread_3;
pub mod mail_thread_4;
pub mod mail_thread_5;
pub mod mail_thread_blacklist;
pub mod models;
pub mod res_role;
pub mod discuss_discuss_channel;
pub mod discuss_discuss_channel_2;
pub mod discuss_discuss_channel_3;
pub mod discuss_discuss_channel_last_interest_update;
pub mod discuss_res_partner;
#[path = "wizard/base_module_uninstall.rs"]
pub mod base_module_uninstall;
#[path = "wizard/mail_compose_message.rs"]
pub mod mail_compose_message;
#[path = "wizard/mail_compose_message_2.rs"]
pub mod mail_compose_message_2;
#[path = "wizard/mail_followers_edit.rs"]
pub mod mail_followers_edit;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(fetchmail::defs());
    all.extend(ir_ui_menu::defs());
    all.extend(mail_activity_mixin::defs());
    all.extend(mail_alias_domain::defs());
    all.extend(mail_followers::defs());
    all.extend(mail_mail::defs());
    all.extend(mail_message::defs());
    all.extend(mail_message_2::defs());
    all.extend(mail_message_3::defs());
    all.extend(mail_message_link_preview::defs());
    all.extend(mail_render_mixin::defs());
    all.extend(mail_template::defs());
    all.extend(mail_thread::defs());
    all.extend(mail_thread_2::defs());
    all.extend(mail_thread_3::defs());
    all.extend(mail_thread_4::defs());
    all.extend(mail_thread_5::defs());
    all.extend(mail_thread_blacklist::defs());
    all.extend(models::defs());
    all.extend(res_role::defs());
    all.extend(discuss_discuss_channel::defs());
    all.extend(discuss_discuss_channel_2::defs());
    all.extend(discuss_discuss_channel_3::defs());
    all.extend(discuss_discuss_channel_last_interest_update::defs());
    all.extend(discuss_res_partner::defs());
    all.extend(base_module_uninstall::defs());
    all.extend(mail_compose_message::defs());
    all.extend(mail_compose_message_2::defs());
    all.extend(mail_followers_edit::defs());
    all
}
